//! The radar on show: which one, what has come from it, and at which tilt.

use std::sync::Arc;

use crate::feed::{Ask, Feed, HISTORY_SECONDS, Update, Want};
use crate::geo::{self, Camera, Point, Site};
use crate::palette::{Moment, Product};
use crate::rotation::Meter;
use crate::section::Section;
use crate::sweep::{Scan, ScanId, Sweep, same_tilt};
use crate::{FADE_SECONDS, History, Link, State, recovery};

pub const LOWEST_TILT: f32 = 0.5;
/// A sweep older than this is no longer live: volumes finish within about 10 minutes.
const STALE_SECONDS: i64 = 12 * 60;

/// What has come from the radar on show.
#[derive(Default)]
pub struct Radar {
    /// Oldest first: the past hour at the tilt in view, and the newest scan at every other.
    pub scans: Vec<Scan>,
    pub tilts: Vec<f32>,
    pub tilt: f32,
    pub link: Link,
    /// How much of the past hour is here.
    pub history: History,
    /// When its first echoes landed, for their fade in.
    pub shown_at: Option<f64>,
    pub feed: Option<Feed>,
}

impl Radar {
    fn add(&mut self, scans: Vec<Scan>) {
        for scan in scans {
            match self.scans.binary_search_by_key(&scan.id, |s| s.id) {
                Ok(i) => self.scans[i] = scan,
                Err(i) => self.scans.insert(i, scan),
            }
        }
    }

    /// Drops scans older than the loop, and past ones at tilts out of view. The newest at the tilt in
    /// view stays whatever its age, so that the map isn't blank after a gap, and so does the one `held`.
    fn prune(&mut self, held: Option<ScanId>) {
        let Some(newest) = self.scans.iter().map(|s| s.start_ms).max() else { return };
        let mut newer: Vec<f32> = Vec::new();
        for i in (0..self.scans.len()).rev() {
            let s = &self.scans[i];
            let latest = !newer.iter().any(|&t| same_tilt(t, s.tilt));
            newer.push(s.tilt);
            let (old, in_view) = (s.start_ms < newest - HISTORY_SECONDS * 1000, same_tilt(s.tilt, self.tilt));
            let shown = Some(s.id) == held || (latest && in_view);
            if (old && !shown) || !(latest || in_view) {
                self.scans.remove(i);
            }
        }
    }

    /// Its bucket has answered, though its scans are still on their way.
    fn doubt_offline(&mut self) {
        if self.link == Link::Offline {
            self.link = Link::Connecting;
        }
    }
}

impl State {
    pub fn follow(&mut self, site: &'static Site) {
        if std::ptr::eq(site, self.site) {
            return;
        }
        self.site = site;
        self.fit_products();
        self.radar = Radar { tilt: LOWEST_TILT, feed: self.radar.feed.take(), ..Radar::default() };
        // In the satellite's view the loop is the clouds', which go on as they were.
        if self.layers.radar {
            (self.playback.at, self.playback.next_frame) = (None, None);
            self.aside.forget_radar();
        }
        (self.nearby, self.chosen_for) = (None, None);
        // What it was pointed at may be out of this radar's reach.
        self.rotation = self.rotation.take().map(|_| Meter::default());
        self.section = self.section.take().map(|_| Section::default());
        self.ask();
    }

    pub fn open_site(&mut self, site: &'static Site) {
        self.picker = None;
        self.hide_forecast();
        self.turn_radar_on();
        self.follow(site);
        let home = self.home();
        self.fly(home);
    }

    pub fn home(&self) -> Camera {
        Camera::around(self.site.at, if self.site.is_airport() { 100_000.0 } else { 190_000.0 }, self.size)
    }

    /// The radar to watch a place from: an airport's that's already on show, if it reaches, or the nearest.
    pub fn radar_over(&self, at: Point) -> &'static Site {
        let reaches = self.site.is_airport() && geo::distance_bearing(self.site.at, at).0 < self.site.reach_m();
        if reaches { self.site } else { geo::nearest_site(at) }
    }

    /// The radar's scans a loop plays, oldest first. A split map plays those that either half can show.
    pub fn frames(&self) -> impl DoubleEndedIterator<Item = &Scan> {
        let moments = self.products().map(|p| p.moment() as usize);
        self.radar.scans.iter().filter(move |s| same_tilt(s.tilt, self.radar.tilt) && moments.iter().any(|&m| s.sweeps[m].is_some()))
    }

    /// The scan on show.
    pub fn scan(&self) -> Option<&Scan> {
        self.playback.at.and_then(|at| self.frames().find(|s| s.start_ms >= at)).or_else(|| self.frames().next_back())
    }

    /// The sweep on show, in the half in focus while the map is split.
    pub fn sweep(&self) -> Option<&Arc<Sweep>> {
        self.sweep_in(self.focus())
    }

    /// When the newest national picture was made, or the newest radial at this tilt scanned. A half
    /// that's behind the other says so itself.
    pub fn newest_ms(&self) -> Option<i64> {
        match self.national {
            true => Some(self.mosaics.list.last()?.ms),
            false => {
                let newest = self.frames().next_back()?;
                self.products().iter().filter_map(|p| Some(newest.sweeps[p.moment() as usize].as_ref()?.newest_ms)).max()
            }
        }
    }

    /// Seconds since then.
    pub fn age(&self) -> Option<i64> {
        Some(((recovery::now_ms() - self.newest_ms()?) / 1000).max(0))
    }

    pub fn is_live(&self) -> bool {
        self.shown_link() == Link::Live && self.age().is_some_and(|age| age < STALE_SECONDS)
    }

    pub fn radar_opacity(&self) -> f32 {
        if rune::is_headless() {
            return 1.0;
        }
        let t = self.radar.shown_at.map_or(0.0, |at| ((self.now - at) / FADE_SECONDS).clamp(0.0, 1.0)) as f32;
        t * (2.0 - t)
    }

    /// Its first echoes are still coming into view.
    pub fn is_radar_fading(&self) -> bool {
        self.radar.shown_at.is_some_and(|at| self.now - at <= FADE_SECONDS + 0.05)
    }

    /// The scan on show has all that this radar measures.
    pub fn is_radar_settled(&self) -> bool {
        let whole = |scan: &Scan, m: Moment| scan.sweeps[m as usize].as_ref().is_some_and(|sweep| sweep.is_complete());
        self.scan().is_some_and(|scan| Product::ALL.map(Product::moment).into_iter().filter(|&m| self.site.measures(m)).all(|m| whole(scan, m)))
    }

    pub fn tilt_index(&self) -> Option<usize> {
        self.radar.tilts.iter().position(|&t| same_tilt(t, self.radar.tilt))
    }

    pub fn step_tilt(&mut self, by: i32) {
        let Some(index) = self.tilt_index() else { return };
        let to = index.saturating_add_signed(by as isize).min(self.radar.tilts.len() - 1);
        if to != index {
            self.set_tilt(self.radar.tilts[to]);
        }
    }

    fn set_tilt(&mut self, tilt: f32) {
        self.radar.tilt = tilt;
        self.prune();
        self.ask();
    }

    pub fn ask(&mut self) {
        self.radar.history = History::Loading;
        self.tell_radar(Want::All);
    }

    pub fn tell_radar(&self, want: Want) {
        // Nothing else needs its scans, so it rests in the satellite's view.
        let want = if self.layers.radar { want } else { Want::Nothing };
        if let Some(feed) = &self.radar.feed {
            feed.ask(Ask { site: self.site, tilt: self.radar.tilt, want });
        }
    }

    pub fn hear_radar(&mut self, site: &'static Site, update: Update) {
        if !std::ptr::eq(site, self.site) {
            return;
        }
        match update {
            Update::Scans(scans) => {
                self.add_scans(scans);
                self.radar.link = Link::Live;
            }
            Update::Past(scans) => self.add_scans(scans),
            Update::Tilts(tilts) => {
                self.radar.doubt_offline();
                let nearest = tilts.iter().copied().min_by(|a, b| (a - self.radar.tilt).abs().total_cmp(&(b - self.radar.tilt).abs()));
                self.radar.tilts = tilts;
                // Some radars start lower, and a radar can change its pattern.
                if let Some(nearest) = nearest.filter(|&t| !same_tilt(t, self.radar.tilt)) {
                    self.set_tilt(nearest);
                }
            }
            Update::HistoryDone(tilt) if same_tilt(tilt, self.radar.tilt) => self.radar.history = History::Complete,
            Update::HistoryDone(_) => {}
            Update::HistoryFailed => self.radar.history = History::Failed,
            // Until a scan has landed there is nothing to call live.
            Update::Reached if self.radar.scans.is_empty() => {}
            Update::Reached => self.radar.link = Link::Live,
            Update::Skipped(id) => {
                self.radar.doubt_offline();
                if !self.layers.radar {
                    // It has just left the map, so the gap won't be filled. Coming back then starts afresh.
                    self.radar.scans.clear();
                    return;
                }
                self.hold_frame();
                self.radar.history = History::Loading;
                self.tell_radar(Want::Since(id));
            }
            Update::Offline => {
                self.radar.link = Link::Offline;
                self.hold_frame();
            }
        }
    }

    pub fn add_scans(&mut self, scans: Vec<Scan>) {
        self.radar.add(scans);
        self.prune();
        if self.scan().is_some() {
            self.radar.shown_at.get_or_insert(self.now);
        }
    }

    fn prune(&mut self) {
        let held = self.playback.held.and_then(|at| self.frames().find(|s| s.start_ms >= at)).filter(|_| self.is_holding()).map(|s| s.id);
        self.radar.prune(held);
    }

    /// Puts a made-up scan on the map, for a scene.
    pub fn show_example(&mut self, scan: Scan, camera: Camera) {
        // A view with a size keeps its camera when it's first laid out.
        (self.size, self.camera) = ([1280.0, 820.0], camera);
        self.radar.shown_at.get_or_insert(self.now);
        self.radar.scans.push(scan);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sweep::Format;

    fn scan(minute: i64, tilt: f32) -> Scan {
        let format = Format { rows: 360, gates: 1, first_gate_m: 0.0, gate_m: 250.0, scale: 2.0, offset: 66.0, interval: 0.0 };
        let sweep = Some(Arc::new(Sweep::new(Moment::Reflectivity, format)));
        Scan { id: (minute as u64, 0), tilt, start_ms: minute * 60_000, sweeps: [sweep, None, None, None, None] }
    }

    fn hear(s: &mut State, scans: Vec<Scan>) {
        s.hear_radar(s.site, Update::Scans(scans));
    }

    fn minutes(s: &State) -> Vec<u64> {
        s.frames().map(|s| s.id.0).collect()
    }

    #[test]
    fn an_example_comes_into_view_as_a_radar_does() {
        let mut heard = State::new();
        hear(&mut heard, vec![scan(100, 0.5)]);
        let mut example = State::new();
        example.show_example(scan(100, 0.5), example.camera);
        for mut s in [heard, example] {
            s.now += 5.0;
            assert_eq!(s.radar_opacity(), 1.0);
        }
    }

    #[test]
    fn a_loop_keeps_an_hour_in_order_at_the_tilt_in_view() {
        let mut s = State::new();
        hear(&mut s, vec![scan(100, 0.5), scan(101, 1.8)]);
        hear(&mut s, vec![scan(90, 0.48), scan(91, 1.8), scan(39, 0.5), scan(45, 0.5)]);
        assert_eq!(minutes(&s), [45, 90, 100], "39 is over an hour before the newest scan");
        s.radar.tilt = 1.8;
        assert_eq!(minutes(&s), [101], "other tilts keep only their newest scan");
    }

    #[test]
    fn new_scans_move_the_view_only_while_it_follows_the_newest() {
        let mut s = State::new();
        hear(&mut s, vec![scan(80, 0.5), scan(90, 0.5), scan(100, 0.5)]);
        let shown = |s: &State| s.scan().unwrap().id.0;
        hear(&mut s, vec![scan(110, 0.5)]);
        assert_eq!(shown(&s), 110);
        s.step(-2);
        assert_eq!(shown(&s), 90);
        hear(&mut s, vec![scan(120, 0.5)]);
        assert_eq!(shown(&s), 90);
        // Once the scan on show is over an hour old, the oldest one left takes its place.
        hear(&mut s, vec![scan(155, 0.5)]);
        assert_eq!(shown(&s), 100);
        s.step(9);
        assert!(s.is_at_newest() && shown(&s) == 155);
    }

    #[test]
    fn a_paused_loop_keeps_its_frame_while_a_gap_fills() {
        let mut s = State::new();
        hear(&mut s, vec![scan(80, 0.5), scan(90, 0.5), scan(100, 0.5)]);
        s.step(-1);
        s.hear_radar(s.site, Update::Offline);
        assert!(s.scan().is_some() && !s.is_live());
        s.hear_radar(s.site, Update::Skipped(100));
        for minute in [400, 395, 390, 345] {
            hear(&mut s, vec![scan(minute, 0.5)]);
            assert_eq!(s.scan().unwrap().id.0, 90);
        }
        assert_eq!(minutes(&s), [90, 345, 390, 395, 400]);
        s.show_newest();
        hear(&mut s, vec![scan(405, 0.5)]);
        assert_eq!(minutes(&s), [345, 390, 395, 400, 405], "it goes once it's no longer on show");
    }

    #[test]
    fn the_map_keeps_its_last_scan_until_a_newer_one_at_that_tilt() {
        let mut s = State::new();
        s.radar.tilt = 1.8;
        hear(&mut s, vec![scan(100, 1.8)]);
        hear(&mut s, vec![scan(400, 0.5)]);
        assert_eq!(minutes(&s), [100]);
        hear(&mut s, vec![scan(402, 1.8)]);
        assert_eq!(minutes(&s), [402]);
    }

    #[test]
    fn a_feed_that_answers_with_nothing_new_is_live_again() {
        let mut s = State::new();
        s.hear_radar(s.site, Update::Reached);
        assert!(s.radar.link == Link::Connecting, "with no scan there is nothing to call live");
        hear(&mut s, vec![scan(100, 0.5)]);
        s.hear_radar(s.site, Update::Offline);
        s.hear_radar(s.site, Update::Reached);
        assert!(s.radar.link == Link::Live);
        assert!(!s.is_live(), "a scan from 1970 is not");
    }
}
