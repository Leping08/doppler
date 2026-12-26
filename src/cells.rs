//! Storm cells and where they're heading, from the radars' own tracking.
//!
//! NOAA's public bucket keeps each volume's products under names such as `TLX_NST_2026_12_26_14_50_21`:
//! the radar without its first letter, the product, and when the volume began. They arrive as the
//! volume ends, 5 to 10 minutes later. The algorithms behind them miss storms and flag false ones, so
//! everything here is an estimate, and a cell without rotation is only one where none was flagged.

mod product;

use std::collections::{BTreeMap, HashMap};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

use rune::AppHandle;

use crate::feed::{HISTORY_SECONDS, parallel, tags};
use crate::geo::{Point, Site};
use crate::net::{Client, Result, is_refusal};
use crate::recovery::{Watch, Woke, now_ms, retry_after, wait};
use crate::{Link, State};

const BUCKET: &str = "https://unidata-nexrad-level3.s3.amazonaws.com";
const POLL: Duration = Duration::from_secs(20);
const WORKERS: usize = 4;
/// Times to ask for a file the bucket won't give.
const TRIES: u32 = 3;
/// How far back to look: the loop's hour, and the volume under way when it began.
const LOOK_MS: i64 = (HISTORY_SECONDS + 15 * 60) * 1000;
/// Cells this old have been replaced unless volumes are slow or have stopped.
const OLD_MS: i64 = 15 * 60_000;
/// By now a storm may be 15 miles from where it was.
const GONE_MS: i64 = 25 * 60_000;
/// The longest volumes take about 10 minutes, so cells from further before a past scan are from a gap.
const GAP_MS: i64 = 12 * 60_000;
/// A volume's first scan may be stamped a little before the volume.
const SLACK_MS: i64 = 30_000;

#[derive(Clone, Debug, PartialEq)]
pub struct Cell {
    /// A letter and a digit, which the radar keeps for as long as it follows the storm.
    pub id: String,
    pub at: Point,
    /// Metres per second toward the east and north. A new storm has none yet.
    pub motion: Option<[f32; 2]>,
    /// The radar trusts that movement enough to forecast from it. One it doesn't can be far off.
    pub steady: bool,
    /// Where it was in earlier volumes, newest first.
    pub past: Vec<Point>,
    /// Where it would be every quarter of an hour, as far as the radar will say.
    pub ahead: Vec<Point>,
    /// The strongest echo in dBZ, and its height above the radar in metres.
    pub echo: Option<(f32, f64)>,
    /// Its circulations, the most worrying first.
    pub rotations: Vec<Rotation>,
}

impl Cell {
    /// The strongest of its circulations.
    pub fn rotation(&self) -> Option<Rotation> {
        self.rotations.first().copied()
    }
}

/// A circulation the radar matched to a storm. It can be miles from the storm's own centre.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rotation {
    pub at: Point,
    /// The algorithm's strength rank, from 1 to 25. It lists those from 5 up.
    pub rank: u8,
    /// It also found a tornadic vortex signature.
    pub tornado: bool,
}

/// The cells found in one volume.
#[derive(Clone, Debug, PartialEq)]
pub struct Volume {
    /// When it began, in Unix milliseconds.
    pub ms: i64,
    pub cells: Vec<Cell>,
    /// Its circulations are known, so that a cell without one is a cell where none was flagged.
    pub checked: bool,
}

impl Volume {
    fn read(storms: &[u8], circulations: Option<&[u8]>, site: &Site) -> Result<Self> {
        let (ms, cells) = product::storms(storms, site)?;
        let mut volume = Self { ms, cells, checked: false };
        match circulations.map(|c| product::circulations(c, site)) {
            Some(Ok((at, found))) if at == ms => volume.add(found),
            Some(Ok(_)) => eprintln!("{}: circulations from another volume", site.id),
            Some(Err(error)) => eprintln!("{}: circulations: {error}", site.id),
            None => {}
        }
        Ok(volume)
    }

    /// Gives each cell its circulations. One whose storm isn't here would go unseen,
    /// so then the volume doesn't count as checked.
    fn add(&mut self, found: product::Circulations) {
        self.checked = true;
        for (id, rotation) in found {
            match self.cells.iter_mut().find(|c| c.id == id) {
                Some(cell) => cell.rotations.push(rotation),
                None => self.checked = false,
            }
        }
        for cell in &mut self.cells {
            cell.rotations.sort_by_key(|r| std::cmp::Reverse((r.tornado, r.rank)));
        }
    }
}

#[derive(Default)]
pub struct Cells {
    feed: Option<Sender<Ask>>,
    /// What the feed was last told to follow.
    told: Option<&'static Site>,
    /// The radar these are from, oldest first.
    site: Option<&'static Site>,
    volumes: Vec<Volume>,
    /// `None` until the feed has answered since it was last asked.
    link: Option<Link>,
    /// The past hour is all there.
    complete: bool,
    /// The ID of the cell whose card is open.
    pub selected: Option<String>,
}

/// What the layer has for the time on show.
#[derive(Debug, PartialEq)]
pub enum Showing<'a> {
    Volume(&'a Volume),
    Loading,
    /// Nothing recent, and when the newest there is was from.
    Unavailable(Option<i64>),
    /// Nothing from the past time on show.
    Missing(i64),
    /// The whole country is in view, and cells belong to one radar.
    National,
}

impl State {
    pub fn toggle_cells(&mut self) {
        self.layers.cells = !self.layers.cells;
        self.cells.selected = None;
        self.follow_cells(false);
    }

    /// Has the feed follow the radar on show while the layer is on, unless it should rest.
    pub fn follow_cells(&mut self, resting: bool) {
        let wanted = (self.layers.cells && !self.national && !resting).then_some(self.site);
        let same = |a: Option<&Site>, b: Option<&Site>| a.map(|s| s.id) == b.map(|s| s.id);
        let Some(feed) = self.cells.feed.as_ref().filter(|_| !self.staged && !same(wanted, self.cells.told)) else { return };
        feed.send(Ask::Follow(wanted)).ok();
        if wanted.is_some() && !same(wanted, self.cells.site) {
            self.cells = Cells { feed: self.cells.feed.take(), site: wanted, ..Cells::default() };
        }
        (self.cells.told, self.cells.link) = (wanted, None);
    }

    /// Has the feed try now, after time or the network was lost.
    pub fn retry_cells(&mut self) {
        if let Some(feed) = &self.cells.feed {
            feed.send(Ask::Again).ok();
            self.cells.link = None;
        }
    }

    fn hear_cells(&mut self, site: &'static Site, update: Update) {
        if self.staged || !self.cells.site.is_some_and(|s| std::ptr::eq(s, site)) {
            return;
        }
        match update {
            Update::Volumes(volumes, complete) => {
                self.cells.volumes = volumes;
                (self.cells.link, self.cells.complete) = (Some(Link::Live), complete);
                self.forget_lost_cell();
            }
            Update::Offline => self.cells.link = Some(Link::Offline),
        }
    }

    /// Closes the selected cell once the radar has lost track of it, so that a later storm given the
    /// same ID isn't taken for it. A past time can still show it.
    pub fn forget_lost_cell(&mut self) {
        let kept = |id: &String| self.cells.volumes.last().is_none_or(|v| v.cells.iter().any(|c| c.id == *id));
        if self.at_newest() && !self.cells.selected.as_ref().is_none_or(kept) {
            self.cells.selected = None;
        }
    }

    /// `None` while the layer is off.
    pub fn showing_cells(&self) -> Option<Showing<'_>> {
        self.showing_cells_at(now_ms())
    }

    fn showing_cells_at(&self, now_ms: i64) -> Option<Showing<'_>> {
        if !self.layers.cells {
            return None;
        }
        if self.national {
            return Some(Showing::National);
        }
        // Those of the radar before this one are on their way out.
        if self.cells.site.is_some_and(|s| !std::ptr::eq(s, self.site)) {
            return Some(Showing::Loading);
        }
        let volumes = &self.cells.volumes;
        Some(match self.shown_ms().filter(|_| !self.at_newest()) {
            Some(shown) => match volumes.iter().rfind(|v| v.ms <= shown + SLACK_MS).filter(|v| shown - v.ms < GAP_MS) {
                Some(volume) => Showing::Volume(volume),
                None if !self.cells.complete && self.cells.link != Some(Link::Offline) => Showing::Loading,
                None => Showing::Missing(shown),
            },
            None => match volumes.last() {
                Some(volume) if now_ms - volume.ms < GONE_MS => Showing::Volume(volume),
                _ if self.cells.link.is_none() => Showing::Loading,
                last => Showing::Unavailable(last.map(|v| v.ms)),
            },
        })
    }

    pub fn shown_cells(&self) -> &[Cell] {
        match self.showing_cells() {
            Some(Showing::Volume(volume)) => &volume.cells,
            _ => &[],
        }
    }

    /// The cells on show are the newest there are, and old.
    pub fn cells_are_old(&self, volume: &Volume) -> bool {
        self.at_newest() && now_ms() - volume.ms > OLD_MS
    }

    pub fn selected_cell(&self) -> Option<&Cell> {
        let id = self.cells.selected.as_ref()?;
        self.shown_cells().iter().find(|c| c.id == *id)
    }

    /// Whether every cell is loaded, or known not to be coming.
    pub fn cells_settled(&self) -> bool {
        !self.layers.cells || self.national || self.staged || self.cells.complete || self.cells.link == Some(Link::Offline)
    }

    /// Puts real cells on the map for a scene: central Oklahoma's on the night of 6 May 2024, as if
    /// they were found just now.
    pub fn show_example_cells(&mut self) {
        let site = crate::geo::site("KTLX").expect("KTLX is embedded");
        let mut volume = example(site);
        volume.ms = now_ms() - 6 * 60_000;
        (self.site, self.staged, self.layers.cells) = (site, true, true);
        self.cells = Cells { site: Some(site), volumes: vec![volume], link: Some(Link::Live), complete: true, ..Cells::default() };
    }

    /// For a scene: the same radar, once it finds no storms.
    pub fn show_no_cells(&mut self) {
        self.show_example_cells();
        self.cells.volumes[0].cells.clear();
    }
}

fn example(site: &Site) -> Volume {
    let (storms, circulations) = (include_bytes!("../assets/example-storms.bin"), include_bytes!("../assets/example-rotation.bin"));
    Volume::read(storms, Some(circulations), site).expect("the example is whole")
}

// ---- the feed

enum Ask {
    /// The radar to follow, or `None` to rest, keeping what's loaded.
    Follow(Option<&'static Site>),
    /// Time or the network was lost: try now, on new connections.
    Again,
}

enum Update {
    /// Every volume held, oldest first, and whether the past hour is all there.
    Volumes(Vec<Volume>, bool),
    Offline,
}

pub fn start(app: &AppHandle<State>) {
    let (tx, rx) = mpsc::channel();
    let heard = app.clone();
    let publish = move |site: &'static Site, update: Update| heard.update(move |s, _| s.hear_cells(site, update));
    std::thread::Builder::new().name("cells".into()).spawn(move || run(&rx, publish)).expect("spawn the cells thread");
    app.update(move |s, _| s.cells.feed = Some(tx));
}

fn run(asks: &Receiver<Ask>, publish: impl Fn(&'static Site, Update)) {
    const REST: Duration = Duration::from_secs(3600);
    let (mut client, mut watch, mut failures) = (Client::new(), Watch::new(), 0);
    let mut feed: Option<Feed> = None;
    let mut resting = true;
    loop {
        let pause = match feed.as_mut().filter(|_| !resting) {
            Some(feed) => match feed.step(&|url| client.bytes(url), now_ms()) {
                Ok(more) => {
                    failures = 0;
                    publish(feed.site, Update::Volumes(feed.held.values().cloned().collect(), !more));
                    if more { Duration::ZERO } else { POLL }
                }
                Err(error) => {
                    eprintln!("{}: storm cells: {error}", feed.site.id);
                    publish(feed.site, Update::Offline);
                    failures += 1;
                    retry_after(failures)
                }
            },
            None => REST,
        };
        match wait(asks, &mut watch, pause) {
            Woke::Due => {}
            // Connections opened before the sleep are dead, but would look young.
            Woke::Slept => (client, failures) = (Client::new(), 0),
            Woke::Asked(ask) => {
                for ask in std::iter::once(ask).chain(asks.try_iter()) {
                    match ask {
                        Ask::Again => client = Client::new(),
                        Ask::Follow(site) => {
                            resting = site.is_none();
                            if let Some(site) = site.filter(|&s| feed.as_ref().is_none_or(|f| !std::ptr::eq(f.site, s))) {
                                feed = Some(Feed::new(site));
                            }
                        }
                    }
                }
                failures = 0;
            }
            Woke::Quit => return,
        }
    }
}

type Get<'a> = &'a (dyn Fn(&str) -> Result<Vec<u8>> + Sync);

/// One radar's volumes from the past hour, by the time in their names.
struct Feed {
    site: &'static Site,
    held: BTreeMap<String, Volume>,
    /// Volumes to fetch, the newest last, and whether each has circulations to go with it.
    queue: Vec<(String, bool)>,
    /// How many times each has failed.
    failed: HashMap<String, u32>,
}

impl Feed {
    fn new(site: &'static Site) -> Self {
        Self { site, held: BTreeMap::new(), queue: Vec::new(), failed: HashMap::new() }
    }

    fn url(&self, product: &str, time: &str) -> String {
        format!("{BUCKET}/{}", self.key(product, time))
    }

    fn key(&self, product: &str, time: &str) -> String {
        format!("{}_{product}_{time}", &self.site.id[1..])
    }

    /// Looks for new volumes, or fetches some of those found. Says whether there are more to fetch.
    fn step(&mut self, get: Get<'_>, now_ms: i64) -> Result<bool> {
        if self.queue.is_empty() {
            self.look(get, now_ms)?;
        }
        // The newest goes alone, so that it shows at once.
        let count = if self.held.is_empty() { 1 } else { WORKERS };
        let batch = self.queue.split_off(self.queue.len().saturating_sub(count));
        let fetch = |(time, rotating): &(String, bool)| {
            let storms = get(&self.url("NST", time))?;
            let circulations = match rotating.then(|| get(&self.url("NMD", time))) {
                Some(Err(error)) if !is_refusal(&*error) => return Err(error),
                found => found.and_then(Result::ok),
            };
            Ok((storms, circulations))
        };
        let mut lost = None;
        for ((time, _), files) in batch.iter().zip(parallel(&batch, fetch)) {
            let read = match files {
                Ok((storms, circulations)) => Volume::read(&storms, circulations.as_deref(), self.site),
                Err(error) => {
                    // A bad connection says nothing about the file, which is asked for until it comes.
                    if is_refusal(&*error) {
                        *self.failed.entry(time.clone()).or_default() += 1;
                    }
                    lost = Some(error);
                    continue;
                }
            };
            match read {
                Ok(volume) if starts(time).is_some_and(|ms| (ms - volume.ms).abs() < 60_000) => {
                    if !volume.checked {
                        *self.failed.entry(time.clone()).or_default() += 1;
                    }
                    self.held.insert(time.clone(), volume);
                }
                // It won't read any better next time.
                other => {
                    let why = other.map_or_else(|error| error.to_string(), |_| "a file from another time".to_owned());
                    eprintln!("{}: {why}", self.key("NST", time));
                    self.failed.insert(time.clone(), TRIES);
                }
            }
        }
        match lost {
            Some(error) => {
                self.queue.clear();
                Err(error)
            }
            None => Ok(!self.queue.is_empty()),
        }
    }

    /// Lists the past hour's volumes, and queues the ones not held yet or whose circulations are missing.
    fn look(&mut self, get: Get<'_>, now_ms: i64) -> Result<()> {
        let since = jiff::Timestamp::from_millisecond(now_ms - LOOK_MS)?.strftime("%Y_%m_%d_%H_%M_%S").to_string();
        let list = |product: &&str| {
            let (prefix, after) = (self.key(product, ""), self.key(product, &since));
            let listing = String::from_utf8(get(&format!("{BUCKET}/?list-type=2&prefix={prefix}&start-after={after}"))?)?;
            Ok(tags(&listing, "Key").filter_map(|k| k.strip_prefix(&prefix)).filter(|t| starts(t).is_some()).map(str::to_owned).collect::<Vec<_>>())
        };
        let mut lists = parallel(&["NST", "NMD"], list).into_iter();
        let (Some(storms), Some(circulations)) = (lists.next(), lists.next()) else { return Ok(()) };
        // Without the second list the storms are still worth showing.
        let (storms, circulations) = (storms?, circulations.unwrap_or_default());
        self.held.retain(|time, _| *time >= since);
        self.failed.retain(|time, _| *time >= since);
        let wanted = |time: &String| {
            let lacking = self.held.get(time).is_none_or(|v| !v.checked && circulations.contains(time));
            lacking && self.failed.get(time).is_none_or(|&n| n < TRIES)
        };
        self.queue = storms.into_iter().filter(wanted).map(|time| (time.clone(), circulations.contains(&time))).collect();
        Ok(())
    }
}

/// When the volume in a name began, in Unix milliseconds.
fn starts(time: &str) -> Option<i64> {
    let time = jiff::civil::DateTime::strptime("%Y_%m_%d_%H_%M_%S", time).ok()?;
    Some(time.to_zoned(jiff::tz::TimeZone::UTC).ok()?.timestamp().as_millisecond())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Camera, Motion, geo};
    use std::sync::Mutex;

    const MINUTE: i64 = 60_000;

    fn site() -> &'static Site {
        geo::site("KTLX").unwrap()
    }

    fn volume(ms: i64) -> Volume {
        Volume { ms, ..example(site()) }
    }

    fn state(volumes: Vec<Volume>) -> State {
        let mut s = State::new();
        (s.site, s.layers.cells, s.size) = (site(), true, [1280.0, 820.0]);
        s.camera = Camera::around(site().at, 190_000.0, s.size);
        s.cells = Cells { site: Some(site()), ..Cells::default() };
        s.hear_cells(site(), Update::Volumes(volumes, true));
        s
    }

    #[test]
    fn a_cell_has_its_circulations_strongest_first() {
        let v = volume(0);
        assert!(v.checked);
        let mut flagged: Vec<_> = v.cells.iter().filter_map(|c| c.rotation().map(|r| (c.id.as_str(), r.rank, r.tornado))).collect();
        flagged.sort();
        assert_eq!(flagged, [("J0", 5, false), ("M2", 9, false), ("N0", 6, true), ("S4", 5, false), ("V4", 6, false), ("Y4", 7, false)]);
        let mut v = v;
        let at = site().at;
        v.cells.retain(|c| c.id == "M2");
        v.add([(3, false), (5, true), (12, false)].map(|(rank, tornado)| ("M2".into(), Rotation { at, rank, tornado })).into());
        assert_eq!(v.cells[0].rotations.iter().map(|r| r.rank).collect::<Vec<_>>(), [5, 12, 9, 3], "all of them, a tornado signature first");
    }

    #[test]
    fn rotation_is_unknown_without_circulations_that_belong() {
        let (storms, circulations) = (include_bytes!("../assets/example-storms.bin"), include_bytes!("../assets/example-rotation.bin"));
        assert!(!Volume::read(storms, None, site()).unwrap().checked);
        assert!(!Volume::read(storms, Some(&circulations[..900]), site()).unwrap().checked);
        assert!(!Volume::read(storms, Some(&stamped(circulations, 0)), site()).unwrap().checked, "from another volume");
        let mut lost = Volume::read(storms, Some(circulations), site()).unwrap();
        lost.cells.retain(|c| c.id != "N0");
        lost.add(vec![("N0".into(), Rotation { at: site().at, rank: 6, tornado: true })]);
        assert!(!lost.checked, "it has nowhere to show");
    }

    #[test]
    fn cells_grow_old_and_then_go() {
        let s = state(vec![volume(0), volume(10 * MINUTE)]);
        assert!(matches!(s.showing_cells_at(20 * MINUTE), Some(Showing::Volume(v)) if v.ms == 10 * MINUTE));
        assert_eq!(s.showing_cells_at(36 * MINUTE), Some(Showing::Unavailable(Some(10 * MINUTE))));
        assert!(s.shown_cells().is_empty(), "1970 is long gone");
    }

    #[test]
    fn having_no_storms_is_told_from_having_no_word() {
        let mut s = state(vec![Volume { ms: 0, cells: Vec::new(), checked: true }]);
        assert!(matches!(s.showing_cells_at(MINUTE), Some(Showing::Volume(v)) if v.cells.is_empty()));
        s.hear_cells(site(), Update::Volumes(Vec::new(), true));
        assert_eq!(s.showing_cells_at(MINUTE), Some(Showing::Unavailable(None)));
        s.cells = Cells { site: Some(site()), ..Cells::default() };
        assert_eq!(s.showing_cells_at(MINUTE), Some(Showing::Loading));
        s.hear_cells(site(), Update::Offline);
        assert_eq!(s.showing_cells_at(MINUTE), Some(Showing::Unavailable(None)));
        s.national = true;
        assert_eq!(s.showing_cells_at(MINUTE), Some(Showing::National));
        s.layers.cells = false;
        assert_eq!(s.showing_cells_at(MINUTE), None);
    }

    #[test]
    fn the_past_shows_the_cells_of_that_time_or_none() {
        let mut s = state([10, 15, 40].map(|m| volume(m * MINUTE)).to_vec());
        let format = crate::sweep::Format { rows: 360, gates: 1, first_gate_m: 0.0, gate_m: 250.0, scale: 2.0, offset: 66.0, interval: 0.0 };
        let sweep = std::sync::Arc::new(crate::sweep::Sweep::new(crate::palette::Moment::Reflectivity, format));
        let scan = |m: i64| crate::Scan { id: (m as u64, 0), tilt: 0.5, start_ms: m * MINUTE, sweeps: [Some(sweep.clone()), None, None, None, None] };
        s.scans = [5, 10, 17, 30, 41, 46].map(scan).to_vec();
        let mut at = |frame: usize| {
            s.show_frame(frame);
            match s.showing_cells_at(47 * MINUTE).unwrap() {
                Showing::Volume(v) => Ok(v.ms / MINUTE),
                Showing::Missing(ms) => Err(ms / MINUTE),
                other => panic!("{other:?}"),
            }
        };
        assert_eq!([0, 1, 2, 3, 4, 5].map(&mut at), [Err(5), Ok(10), Ok(15), Err(30), Ok(40), Ok(40)]);
        s.show_frame(3);
        s.cells.complete = false;
        assert_eq!(s.showing_cells_at(47 * MINUTE), Some(Showing::Loading));
    }

    #[test]
    fn a_selected_cells_motion_comes_before_a_warnings() {
        let mut s = state(vec![volume(now_ms())]);
        s.warnings = std::sync::Arc::new(crate::alerts::examples());
        let cell = s.shown_cells().iter().find(|c| c.id == "J4").unwrap().clone();
        let at = s.camera.project(cell.at, s.size);
        s.click(at, 1);
        assert_eq!(s.cells.selected.as_deref(), Some("J4"));
        assert!(matches!(s.storm_motion(), Some(Motion::Cell(v)) if Some(v) == cell.motion));
        // The radar itself won't forecast from this one.
        s.cells.volumes[0].cells.iter_mut().for_each(|c| c.steady = false);
        assert!(!matches!(s.storm_motion(), Some(Motion::Cell(_))));
        s.cells.volumes = vec![volume(now_ms())];
        // A new cell has no motion to give.
        s.cells.selected = Some("R4".into());
        assert!(!matches!(s.storm_motion(), Some(Motion::Cell(_))));
        s.cells.selected = Some("J4".into());
        s.toggle_cells();
        assert!(s.selected_cell().is_none() && !matches!(s.storm_motion(), Some(Motion::Cell(_))));
    }

    #[test]
    fn a_card_closes_once_the_radar_loses_its_storm() {
        let now = now_ms();
        let mut s = state(vec![volume(now - 5 * MINUTE)]);
        s.cells.selected = Some("J4".into());
        s.hear_cells(site(), Update::Volumes(vec![volume(now - 5 * MINUTE), volume(now)], true));
        assert!(s.selected_cell().is_some());
        let mut next = volume(now);
        next.cells.retain(|c| c.id != "J4");
        s.hear_cells(site(), Update::Volumes(vec![next], true));
        assert_eq!(s.cells.selected, None);
        s.hear_cells(geo::site("KFWS").unwrap(), Update::Volumes(Vec::new(), true));
        assert!(!s.shown_cells().is_empty(), "word of another radar's");
    }

    #[test]
    fn a_storm_lost_while_paused_is_not_mistaken_for_a_later_one_with_its_id() {
        let now = now_ms();
        let mut s = state(vec![volume(now - 10 * MINUTE)]);
        (s.cells.selected, s.at) = (Some("J4".into()), Some(now - 10 * MINUTE));
        let mut without = volume(now - 5 * MINUTE);
        without.cells.retain(|c| c.id != "J4");
        s.hear_cells(site(), Update::Volumes(vec![volume(now - 10 * MINUTE), without.clone()], true));
        assert!(s.cells.selected.is_some(), "a past time may still have it");
        s.show_newest();
        s.hear_cells(site(), Update::Volumes(vec![without, volume(now)], true));
        assert!(s.selected_cell().is_none());
        // Its note over the country can always be turned off.
        s.national = true;
        assert!(s.can(crate::command::Command::Cells));
    }

    #[test]
    fn the_feed_is_told_only_of_changes_and_rests_when_not_needed() {
        let (tx, rx) = mpsc::channel();
        let mut s = State::new();
        (s.site, s.cells.feed) = (site(), Some(tx));
        let told = |s: &mut State, resting| {
            s.follow_cells(resting);
            rx.try_iter().map(|a| if let Ask::Follow(site) = a { site.map(|s| s.id) } else { panic!() }).collect::<Vec<_>>()
        };
        assert_eq!(told(&mut s, false), []);
        s.layers.cells = true;
        assert_eq!(told(&mut s, false), [Some("KTLX")]);
        assert_eq!(told(&mut s, false), []);
        assert_eq!(told(&mut s, true), [None]);
        assert_eq!(told(&mut s, false), [Some("KTLX")]);
        s.site = geo::site("KFWS").unwrap();
        assert_eq!(told(&mut s, false), [Some("KFWS")]);
        s.national = true;
        assert_eq!(told(&mut s, false), [None]);
    }

    // ---- the feed

    /// A file as if its volume began at another time.
    fn stamped(file: &[u8], ms: i64) -> Vec<u8> {
        const BODY: usize = 30;
        let (day, second) = (ms.div_euclid(86_400_000) + 1, ms.rem_euclid(86_400_000) / 1000);
        let mut file = file.to_vec();
        file[BODY + 40..BODY + 42].copy_from_slice(&(day as i16).to_be_bytes());
        file[BODY + 42..BODY + 46].copy_from_slice(&(second as i32).to_be_bytes());
        file
    }

    #[derive(Default)]
    struct Bucket {
        files: BTreeMap<String, Vec<u8>>,
        asked: Mutex<Vec<String>>,
        down: bool,
    }

    const NOW: i64 = 1_798_300_800_000;

    impl Bucket {
        fn put(&mut self, minutes_ago: i64, products: &[&str]) {
            let ms = NOW - minutes_ago * MINUTE;
            let time = jiff::Timestamp::from_millisecond(ms).unwrap().strftime("%Y_%m_%d_%H_%M_%S").to_string();
            for product in products {
                let file: &[u8] = if *product == "NST" { include_bytes!("../assets/example-storms.bin") } else { include_bytes!("../assets/example-rotation.bin") };
                self.files.insert(format!("TLX_{product}_{time}"), stamped(file, ms));
            }
        }

        fn get(&self, url: &str) -> Result<Vec<u8>> {
            if self.down {
                return Err("no network".into());
            }
            let path = url.strip_prefix(BUCKET).unwrap().trim_start_matches('/');
            let Some(query) = path.strip_prefix("?list-type=2&prefix=") else {
                self.asked.lock().unwrap().push(path.into());
                return self.files.get(path).cloned().ok_or("not there".into());
            };
            let (prefix, after) = query.split_once("&start-after=").unwrap();
            Ok(self.files.keys().filter(|k| k.starts_with(prefix) && k.as_str() > after).map(|k| format!("<Key>{k}</Key>")).collect::<String>().into())
        }

        fn settle(&self, feed: &mut Feed) {
            for _ in 0..20 {
                if !feed.step(&|url| self.get(url), NOW).unwrap() {
                    return;
                }
            }
            panic!("the feed never settles");
        }

        fn asked(&self) -> usize {
            std::mem::take(&mut *self.asked.lock().unwrap()).len()
        }
    }

    /// How long ago each volume held began, and whether its circulations are known.
    fn held(feed: &Feed) -> Vec<(i64, bool)> {
        feed.held.values().map(|v| ((NOW - v.ms) / MINUTE, v.checked)).collect()
    }

    #[test]
    fn the_newest_volume_loads_first_then_the_hour_and_each_only_once() {
        let mut bucket = Bucket::default();
        for minutes in [200, 60, 50, 40, 30, 20, 10] {
            bucket.put(minutes, &["NST", "NMD"]);
        }
        let mut feed = Feed::new(site());
        assert!(feed.step(&|url| bucket.get(url), NOW).unwrap());
        assert_eq!(held(&feed), [(10, true)]);
        bucket.settle(&mut feed);
        assert_eq!(held(&feed), [60, 50, 40, 30, 20, 10].map(|m| (m, true)));
        assert_eq!(bucket.asked(), 12);
        bucket.settle(&mut feed);
        assert_eq!(bucket.asked(), 0);
        bucket.put(5, &["NST", "NMD"]);
        bucket.settle(&mut feed);
        assert_eq!((bucket.asked(), held(&feed).last().copied()), (2, Some((5, true))));
    }

    #[test]
    fn circulations_that_come_late_are_added() {
        let mut bucket = Bucket::default();
        bucket.put(5, &["NST"]);
        let mut feed = Feed::new(site());
        bucket.settle(&mut feed);
        assert_eq!(held(&feed), [(5, false)]);
        bucket.asked();
        bucket.settle(&mut feed);
        assert_eq!(bucket.asked(), 0, "there's nothing new to ask for");
        bucket.put(5, &["NMD"]);
        bucket.settle(&mut feed);
        assert_eq!(held(&feed), [(5, true)]);
    }

    #[test]
    fn a_bad_file_is_passed_over_and_not_asked_for_again() {
        let mut bucket = Bucket::default();
        bucket.put(10, &["NST", "NMD"]);
        bucket.put(5, &["NST", "NMD"]);
        let newest = bucket.files.keys().rfind(|k| k.contains("NST")).unwrap().clone();
        bucket.files.get_mut(&newest).unwrap().truncate(4000);
        let mut feed = Feed::new(site());
        bucket.settle(&mut feed);
        assert_eq!(held(&feed), [(10, true)]);
        bucket.asked();
        bucket.settle(&mut feed);
        assert_eq!(bucket.asked(), 0);
    }

    #[test]
    fn a_bad_connection_loses_no_volumes() {
        let mut bucket = Bucket::default();
        for minutes in [50, 40, 30, 20, 10] {
            bucket.put(minutes, &["NST", "NMD"]);
        }
        let mut feed = Feed::new(site());
        // The short listings get through, and then only half of each pair of files.
        for part in ["_", "NMD"] {
            for _ in 0..2 * TRIES {
                let faulty = |url: &str| if url.contains("list-type") || !url.contains(part) { bucket.get(url) } else { Err("timed out".into()) };
                assert!(feed.step(&faulty, NOW).is_err());
            }
        }
        bucket.settle(&mut feed);
        assert_eq!(held(&feed), [50, 40, 30, 20, 10].map(|m| (m, true)));
    }

    #[test]
    fn a_lost_network_keeps_what_is_held_and_picks_up_after() {
        let mut bucket = Bucket::default();
        bucket.put(10, &["NST", "NMD"]);
        let mut feed = Feed::new(site());
        bucket.settle(&mut feed);
        bucket.down = true;
        assert!(feed.step(&|url| bucket.get(url), NOW).is_err());
        assert_eq!(held(&feed).len(), 1);
        bucket.down = false;
        bucket.put(5, &["NST", "NMD"]);
        bucket.settle(&mut feed);
        assert_eq!(held(&feed).len(), 2);
    }
}
