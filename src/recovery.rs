//! Getting back in step after the computer sleeps, the network drops or a server stops answering.
//!
//! [`Instant`] stands still while a Mac sleeps, so a feed that trusts it alone wakes believing no
//! time has passed. Setting a clock that stands still against the wall clock shows the gap, even if no
//! wake event arrives.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use rune::{NetworkKind, NetworkStatus, PowerEvent, Tx};

use crate::feed::Want;
use crate::layers::Layer;
use crate::net::Client;
use crate::palette::Moment;
use crate::polling::Show;
use crate::sweep::{Format, Scan, Sweep};
use crate::{Link, State, alerts, limits, platform, rainfall};

/// The longest wait between tries: someone may be watching for a tornado.
const SLOWEST_RETRY: Duration = Duration::from_secs(30);
/// The clocks part by this much only when the computer slept or its clock was set.
const SLEPT_MS: i64 = 10_000;
/// How long the window must be out of sight before the radar feeds rest.
const REST_AFTER_MS: i64 = 5 * 60_000;

pub fn now_ms() -> i64 {
    jiff::Timestamp::now().as_millisecond()
}

/// Whether the computer slept while the wall clock and [`platform::awake`] moved on by these.
fn slept(wall_ms: i64, awake: Duration) -> bool {
    wall_ms - awake.as_millis() as i64 > SLEPT_MS
}

/// How long to wait after a number of failures in a row.
pub fn retry_after(failures: u32) -> Duration {
    Duration::from_secs(2 << failures.saturating_sub(1).min(4)).min(SLOWEST_RETRY)
}

/// Notices sleep by comparing the clocks each time it's asked.
struct Watch {
    wall_ms: i64,
    awake: Duration,
}

impl Watch {
    fn new() -> Self {
        Self { wall_ms: now_ms(), awake: platform::awake() }
    }

    /// The computer has slept since this was last called.
    fn slept(&mut self) -> bool {
        let before = std::mem::replace(self, Self::new());
        slept(self.wall_ms - before.wall_ms, self.awake - before.awake)
    }
}

/// Why a wait ended.
#[derive(Debug, PartialEq)]
pub enum Woke<T> {
    Due,
    Asked(T),
    Slept,
    Quit,
}

/// Waits, ending early for an ask or when the computer turns out to have slept.
fn wait<T>(asks: &Receiver<T>, watch: &mut Watch, time: Duration) -> Woke<T> {
    const LOOK: Duration = Duration::from_secs(2);
    let due = Instant::now() + time;
    loop {
        if watch.slept() {
            return Woke::Slept;
        }
        let left = due.saturating_duration_since(Instant::now());
        match asks.recv_timeout(left.min(LOOK)) {
            Ok(ask) => return Woke::Asked(ask),
            Err(RecvTimeoutError::Disconnected) => return Woke::Quit,
            Err(RecvTimeoutError::Timeout) if left <= LOOK => return if watch.slept() { Woke::Slept } else { Woke::Due },
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
}

/// A feed's connections to its server, and how many tries in a row have failed.
pub struct Connection {
    pub client: Client,
    watch: Watch,
    pub failures: u32,
}

impl Connection {
    pub fn new() -> Self {
        Self::over(Client::new())
    }

    /// One that lets every other feed's requests go first.
    pub fn patient() -> Self {
        Self::over(Client::patient())
    }

    /// One that doesn't tell the service which app it is.
    pub fn unnamed() -> Self {
        Self::over(Client::unnamed())
    }

    pub fn patient_unnamed() -> Self {
        Self::over(Client::patient_unnamed())
    }

    fn over(client: Client) -> Self {
        Self { client, watch: Watch::new(), failures: 0 }
    }

    pub fn worked(&mut self) {
        self.failures = 0;
    }

    /// Says how long to wait before trying again: longer as failures follow each other.
    pub fn failed(&mut self) -> Duration {
        self.failures += 1;
        retry_after(self.failures)
    }

    /// Connections opened before a sleep are dead, but would look young.
    pub fn reconnect(&mut self) {
        (self.client, self.failures) = (self.client.renewed(), 0);
    }

    /// Waits as [`wait`] does, or with no time until there's an ask, then takes every ask at hand. It has already
    /// reconnected if the computer slept.
    pub fn wait<T>(&mut self, asks: &Receiver<T>, time: impl Into<Option<Duration>>) -> Woke<Vec<T>> {
        let woke = match time.into() {
            Some(time) => wait(asks, &mut self.watch, time),
            None => asks.recv().map_or(Woke::Quit, Woke::Asked),
        };
        match woke {
            Woke::Asked(ask) => {
                self.failures = 0;
                Woke::Asked(std::iter::once(ask).chain(asks.try_iter()).collect())
            }
            Woke::Slept => {
                self.reconnect();
                Woke::Slept
            }
            Woke::Due => Woke::Due,
            Woke::Quit => Woke::Quit,
        }
    }
}

/// Whether a change of network is worth trying every feed again for. The system also reports small
/// changes to a connection that works.
fn reconnected(was: NetworkStatus, is: NetworkStatus, failing: bool) -> bool {
    let moved = was.kind != is.kind && was.kind != NetworkKind::Unknown;
    is.online && (!was.online || moved || failing)
}

/// What the app knows of the machine it's on.
pub struct Machine {
    watch: Watch,
    network: NetworkStatus,
    visible: bool,
    /// When the window went out of sight.
    hidden_ms: Option<i64>,
    /// The radar feeds are resting because no one can see them.
    resting: bool,
}

impl Machine {
    pub fn new() -> Self {
        Self { watch: Watch::new(), network: NetworkStatus::UNKNOWN, visible: true, hidden_ms: None, resting: false }
    }

    /// The network is paid for by how much it's used, as a phone's mobile data is.
    pub fn pays_by_use(&self) -> bool {
        self.network.expensive
    }

    /// The system says there is a network.
    pub fn is_online(&self) -> bool {
        self.network.online
    }

    /// The window has been out of sight long enough for the feeds to rest.
    pub fn is_resting(&self) -> bool {
        self.resting
    }
}

impl State {
    pub fn is_online(&self) -> bool {
        self.machine.is_online()
    }

    pub fn is_resting(&self) -> bool {
        self.machine.is_resting()
    }

    /// Someone may be looking at the window.
    pub fn is_in_sight(&self) -> bool {
        self.machine.visible && !self.machine.resting
    }

    pub fn on_power(&mut self, event: PowerEvent, _: &mut Tx) {
        if let PowerEvent::DidWake { .. } = event {
            self.wake();
        }
    }

    pub fn on_network(&mut self, status: NetworkStatus, _: &mut Tx) {
        let failing = self.links().any(|l| *l == Link::Offline);
        let was = std::mem::replace(&mut self.machine.network, status);
        if !status.online {
            self.set_links(Link::Offline);
        } else if reconnected(was, status, failing) {
            self.links().filter(|l| **l == Link::Offline).for_each(|l| *l = Link::Connecting);
            self.reconnect();
        }
        self.tell_watch();
    }

    /// Runs with every poll, so that nothing here depends on an event arriving.
    pub fn keep_up(&mut self, visible: bool) {
        if self.machine.watch.slept() {
            self.wake();
        }
        self.warnings.doubt(now_ms());
        self.machine.visible = visible;
        self.rest(visible, now_ms());
        self.tell_watch();
    }

    /// A hidden window may not be polled again until it shows, so the warnings, which keep coming,
    /// count its time out of sight too.
    pub fn count_hidden(&mut self, now_ms: i64) {
        self.rest(self.machine.visible, now_ms);
        self.steer_satellite();
        self.steer_forecast();
    }

    fn links(&mut self) -> impl Iterator<Item = &mut Link> {
        [&mut self.radar.link, &mut self.mosaics.link, &mut self.rainfall.link].into_iter().chain(self.warnings.links()).chain(&mut self.forecast.links)
    }

    fn set_links(&mut self, to: Link) {
        self.links().for_each(|l| *l = to);
    }

    /// Nothing on show counts as live until its feed has answered again.
    fn wake(&mut self) {
        self.set_links(Link::Connecting);
        self.doubt_here(now_ms());
        self.reconnect();
    }

    /// Has every feed try now, whatever it was waiting for.
    fn reconnect(&mut self) {
        self.hold_frame();
        if !self.machine.resting {
            self.retry_feeds();
        }
        if !(self.machine.resting && limits::HERE.rests_warnings) {
            self.warnings.ask_again();
        }
    }

    /// Every feed but the warnings'.
    fn retry_feeds(&mut self) {
        self.tell_radar(Want::Newest);
        self.tell_national(Show::Again);
        Layer::ALL.into_iter().for_each(|layer| self.retry_layer(layer));
        self.tiles.again();
        self.rainfall.tell(rainfall::Ask::Again);
        if let Some(feed) = &self.forecast.feed {
            feed.again();
        }
        self.sounding_again();
        self.week_again();
    }

    /// Rests the feeds once the window has been out of sight for a while, and has them go on when it's back.
    fn rest(&mut self, visible: bool, now_ms: i64) {
        if visible {
            self.machine.hidden_ms = None;
            if self.machine.resting {
                self.end_rest();
            }
        } else if now_ms - *self.machine.hidden_ms.get_or_insert(now_ms) > REST_AFTER_MS && !self.machine.resting {
            self.start_rest();
        }
        self.follow_cells(self.machine.resting);
    }

    /// Rests the radar feeds, and on a phone the warnings too.
    fn start_rest(&mut self) {
        self.machine.resting = true;
        self.hold_frame();
        // So that the window doesn't come back claiming to be live.
        (self.radar.link, self.mosaics.link) = (Link::Connecting, Link::Connecting);
        self.tell_radar(Want::Nothing);
        if limits::HERE.rests_warnings {
            self.warnings.rest();
        }
        self.rainfall.tell(rainfall::Ask::Rest);
        if self.mosaics.wanted {
            self.tell_national(Show::Paused);
        }
        self.tend_stations();
        self.tend_fires();
        self.tend_hurricanes();
        self.tend_week();
    }

    fn end_rest(&mut self) {
        self.machine.resting = false;
        // A scan that landed as the feeds went to rest is not a sign they're back.
        (self.radar.link, self.mosaics.link) = (Link::Connecting, Link::Connecting);
        self.tell_radar(Want::Newest);
        self.tell_national(Show::of(self.mosaics.wanted));
        self.tend_stations();
        self.tend_fires();
        self.tend_hurricanes();
        self.ask_rainfall();
        self.tend_week();
        if limits::HERE.rests_warnings {
            self.warnings.ask_again();
        }
    }

    /// Runs the stations' feed only while they're on the map and someone may be looking.
    pub fn tend_stations(&mut self) {
        self.stations.tell(self.wanted(self.layers.stations));
    }

    /// The same for wildfires.
    pub fn tend_fires(&mut self) {
        self.fires.tell(self.wanted(self.layers.fires));
    }

    /// And for hurricanes.
    pub fn tend_hurricanes(&mut self) {
        self.hurricanes.tell(self.wanted(self.layers.hurricanes));
    }

    fn wanted(&self, on: bool) -> Show {
        if on && self.machine.resting { Show::Paused } else { Show::of(on) }
    }
}

/// A made-up outage, for a snapshot: the network went 47 minutes ago, with a warning in force.
pub fn outage(s: &mut State) {
    let last = now_ms() - 47 * 60_000;
    let format = Format { rows: 720, gates: 1200, first_gate_m: 2125.0, gate_m: 250.0, scale: 2.0, offset: 66.0, interval: 0.0 };
    let mut sweep = Sweep::new(Moment::Reflectivity, format);
    for (at, code) in sweep.codes.iter_mut().enumerate() {
        let (row, gate) = ((at / format.gates) as f32, (at % format.gates) as f32);
        let away = ((row - 480.0) / 60.0).hypot((gate - 320.0) / 130.0);
        *code = (190.0 - 110.0 * away).max(0.0) as u8;
    }
    sweep.newest_ms = last;
    let sweep = Arc::new(sweep);
    let scan = |back: i64| Scan {
        id: ((9 - back) as u64, 0),
        tilt: s.radar.tilt,
        start_ms: last - back * 5 * 60_000,
        sweeps: [Some(sweep.clone()), None, None, None, None],
    };
    s.radar.scans = (0..9).rev().map(scan).collect();
    s.radar.tilts = vec![s.radar.tilt];
    let (lat, lon, ends) = (s.site.at.lat(), s.site.at.lon(), jiff::Timestamp::from_millisecond(now_ms() + 9 * 60_000).unwrap_or_default());
    let ring = [[-1.2, -0.5], [-0.5, -0.7], [-0.4, -0.2], [-1.1, 0.0], [-1.2, -0.5]].map(|[x, y]| [lon + x, lat + y]);
    let warning = format!(
        r#"{{"features":[{{"geometry":{{"type":"Polygon","coordinates":[{ring:?}]}},"properties":{{"id":"a","areaDesc":"Made up, for a snapshot","event":"Tornado Warning","expires":"{ends}"}}}}]}}"#
    );
    s.hear_warnings(alerts::parse(&warning).ok());
    (s.warnings.storms.at_ms, s.warnings.others.at_ms) = (Some(last), Some(last));
    s.list_open = true;
    s.on_network(NetworkStatus::OFFLINE, &mut Tx::default());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::alerts::Source;
    use crate::feed::Update;
    use std::sync::mpsc;

    const WIFI: NetworkStatus = NetworkStatus::online_with(NetworkKind::Wifi);
    const NONE: NetworkStatus = NetworkStatus::OFFLINE;

    #[test]
    fn a_paused_frame_is_held_while_rainfall_hides_it() {
        let mut s = State::new();
        s.playback.at = Some(5);
        s.show_rainfall(rainfall::Period::Day);
        s.hold_frame();
        assert!(s.is_at_newest() && s.is_holding());
        s.hide_rainfall();
        assert!(s.playback.at == Some(5) && s.is_holding());
    }

    #[test]
    fn a_jump_in_wall_clock_time_is_sleep() {
        let second = Duration::from_secs(1);
        assert!(!slept(1_000, second));
        assert!(!slept(60_000, 60 * second), "a slow request is not sleep");
        assert!(slept(3 * 3_600_000, 2 * second));
        assert!(!slept(-3_600_000, second), "a clock set back is not sleep");
    }

    #[test]
    fn a_wait_ends_at_once_when_the_mac_turns_out_to_have_slept() {
        let (feed, asks) = mpsc::channel::<u8>();
        let mut watch = Watch::new();
        watch.wall_ms -= 3_600_000;
        assert_eq!(wait(&asks, &mut watch, Duration::from_secs(600)), Woke::Slept);
        assert_eq!(wait(&asks, &mut watch, Duration::ZERO), Woke::Due, "one sleep is told of once");
        feed.send(7).unwrap();
        assert_eq!(wait(&asks, &mut watch, Duration::from_secs(600)), Woke::Asked(7));
        drop(feed);
        assert_eq!(wait(&asks, &mut watch, Duration::from_secs(600)), Woke::Quit);
    }

    #[test]
    fn tries_space_out_but_never_by_more_than_half_a_minute() {
        let waits: Vec<u64> = (1..=6).map(|n| retry_after(n).as_secs()).collect();
        assert_eq!(waits, [2, 4, 8, 16, 30, 30]);
        assert_eq!(retry_after(u32::MAX), SLOWEST_RETRY);
    }

    #[test]
    fn a_sleep_or_an_ask_starts_the_count_of_failures_again() {
        let (feed, asks) = mpsc::channel::<u8>();
        let mut connection = Connection::new();
        let seconds = |connection: &mut Connection| connection.failed().as_secs();
        assert_eq!([seconds(&mut connection), seconds(&mut connection)], [2, 4]);
        assert_eq!(connection.wait(&asks, Duration::ZERO), Woke::Due);
        assert_eq!(seconds(&mut connection), 8, "a wait that runs out changes nothing");
        connection.watch.wall_ms -= 3_600_000;
        assert_eq!(connection.wait(&asks, Duration::from_secs(600)), Woke::Slept);
        assert_eq!(seconds(&mut connection), 2);
        (1..=3).for_each(|ask| feed.send(ask).unwrap());
        assert_eq!(connection.wait(&asks, Duration::from_secs(600)), Woke::Asked(vec![1, 2, 3]));
        assert_eq!(seconds(&mut connection), 2);
        connection.worked();
        assert_eq!(seconds(&mut connection), 2);
    }

    #[test]
    fn only_a_real_change_of_network_restarts_the_feeds() {
        assert!(reconnected(NONE, WIFI, false));
        assert!(reconnected(WIFI, NetworkStatus::online_with(NetworkKind::Wired), false));
        assert!(!reconnected(NetworkStatus::UNKNOWN, WIFI, false), "the first report comes at launch");
        assert!(!reconnected(WIFI, NetworkStatus::new(true, true, false, NetworkKind::Wifi), false));
        assert!(reconnected(WIFI, WIFI, true), "it may be what a failing feed was waiting for");
        assert!(!reconnected(WIFI, NONE, true));
    }

    #[test]
    fn nothing_counts_as_live_after_sleep_or_without_a_network() {
        let mut s = State::new();
        s.set_links(Link::Live);
        s.machine.watch.wall_ms -= 3_600_000;
        s.keep_up(true);
        assert!(s.links().all(|l| *l == Link::Connecting));

        s.set_links(Link::Live);
        s.on_network(NONE, &mut Tx::default());
        assert!(!s.is_online() && s.links().all(|l| *l == Link::Offline));
        s.on_network(WIFI, &mut Tx::default());
        assert!(s.is_online() && s.links().all(|l| *l == Link::Connecting));
    }

    #[test]
    fn warnings_that_stop_arriving_stop_looking_live() {
        let mut s = State::new();
        s.hear_warnings(Some(Vec::new()));
        let heard = s.warnings.storms.at_ms.unwrap();
        s.warnings.doubt(heard + 45_000);
        assert!(s.warnings.is_whole(), "one slow answer is not overdue");
        s.warnings.doubt(heard + 71_000);
        assert!(s.warnings.link() == Link::Offline);

        s.hear_warnings(Some(Vec::new()));
        let heard = s.warnings.others.at_ms.unwrap();
        s.warnings.storms.at_ms = Some(heard + 180_000);
        s.warnings.doubt(heard + 180_000);
        assert!(s.warnings.is_whole(), "the long list may take its time");
        s.warnings.doubt(heard + 201_000);
        assert!(!s.warnings.is_whole() && s.warnings.link() == Link::Live, "the storms are still up to date");
    }

    #[test]
    fn the_radar_rests_only_after_minutes_out_of_sight() {
        let mut s = State::new();
        s.set_links(Link::Live);
        s.rest(false, 0);
        s.rest(false, 4 * 60_000);
        s.rest(true, 5 * 60_000);
        s.rest(false, 6 * 60_000);
        s.rest(false, 10 * 60_000);
        assert!(!s.machine.resting, "being seen starts the count again");
        s.rest(false, 12 * 60_000);
        assert!(s.machine.resting && s.radar.link == Link::Connecting);
        assert!(s.warnings.link() == Link::Live, "a computer's warnings never rest");
        s.rest(true, 12 * 60_000);
        assert!(!s.machine.resting);
    }

    #[test]
    fn warnings_that_rest_ask_for_nothing_and_never_seem_up_to_date() {
        let mut s = State::new();
        s.set_links(Link::Live);
        let (feed, told) = mpsc::channel();
        s.warnings.storms.feed = Some(feed);
        s.warnings.rest();
        assert_eq!((told.try_recv(), s.warnings.link()), (Ok(alerts::Ask::Rest), Link::Connecting));
        s.warnings.ask_again();
        assert_eq!(told.try_recv(), Ok(alerts::Ask::Now));
    }

    #[test]
    fn a_hidden_window_that_is_never_polled_again_still_rests() {
        let mut s = State::new();
        s.keep_up(false);
        let hidden = s.machine.hidden_ms.unwrap();
        s.count_hidden(hidden + 4 * 60_000);
        assert!(!s.machine.resting);
        s.count_hidden(hidden + 6 * 60_000);
        assert!(s.machine.resting);
        s.keep_up(true);
        s.count_hidden(hidden + 20 * 60_000);
        assert!(!s.machine.resting, "it's in sight again");
    }

    fn scan(ms: i64) -> Update {
        let format = Format { rows: 360, gates: 1, first_gate_m: 0.0, gate_m: 250.0, scale: 2.0, offset: 66.0, interval: 0.0 };
        let mut sweep = Sweep::new(Moment::Reflectivity, format);
        sweep.newest_ms = ms;
        Update::Scans(vec![Scan { id: (ms as u64, 0), tilt: 0.5, start_ms: ms, sweeps: [Some(Arc::new(sweep)), None, None, None, None] }])
    }

    #[test]
    fn the_radar_is_not_called_offline_once_its_bucket_answers() {
        for answer in [Update::Skipped(1), Update::Tilts(vec![0.5])] {
            let mut s = State::new();
            s.hear_radar(s.site, scan(now_ms() - 60_000));
            s.hear_radar(s.site, Update::Offline);
            s.hear_radar(s.site, answer);
            assert!(s.radar.link == Link::Connecting);
        }
    }

    #[test]
    fn past_scans_do_not_make_a_failing_feed_look_live() {
        let mut s = State::new();
        s.hear_radar(s.site, Update::Offline);
        let Update::Scans(scans) = scan(now_ms() - 9 * 60_000) else { unreachable!() };
        s.hear_radar(s.site, Update::Past(scans));
        assert!(s.scan().is_some() && !s.is_live());
    }

    #[test]
    fn a_scan_that_lands_after_the_feeds_rest_is_not_live_when_the_window_returns() {
        let mut s = State::new();
        s.rest(false, 0);
        s.rest(false, 6 * 60_000);
        s.hear_radar(s.site, scan(now_ms() - 6 * 60_000));
        s.rest(true, 12 * 60_000);
        assert!(!s.is_live());
    }

    #[test]
    fn a_list_of_warnings_from_before_a_sleep_is_dropped() {
        let list = || alerts::read(r#"{"features":[]}"#).ok();
        for (source, slow) in [(Source::Storms, 60_000), (Source::Others, 190_000)] {
            let mut s = State::new();
            s.hear_alerts(source, now_ms() - 3_600_000, list());
            assert!(s.warnings.heard(source).link == Link::Connecting && s.warnings.heard(source).at_ms.is_none());
            let asked = now_ms() - slow;
            s.hear_alerts(source, asked, list());
            assert!(s.warnings.heard(source).link == Link::Live && s.warnings.heard(source).at_ms == Some(asked), "as old as the question, not the answer");
        }
    }
}
