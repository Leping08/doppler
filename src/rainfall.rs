//! Rainfall over the past one, two or three days, from NOAA's hourly MRMS totals.
//!
//! They share the national picture's grid and packing. A total runs to the hour in its file's name,
//! and the best of them, corrected by the most rain gauges, comes about an hour after that.

use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

use rune::AppHandle;

use crate::feed::tags;
use crate::geo::{Camera, Point};
use crate::mosaic::{BUCKET, Grid, NORTH, WEST, decode, time_of};
use crate::net::{Client, Result};
use crate::recovery::{Watch, Woke, now_ms, retry_after, wait};
use crate::rotation::Meter;
use crate::section::Section;
use crate::{Link, State};

const HOUR_MS: i64 = 3600 * 1000;
/// The best total is under two hours old while all is well. One this old is late.
const LATE_MS: i64 = 3 * HOUR_MS;
/// A total that ended longer ago than this is no longer the past few days'.
const GONE_MS: i64 = 24 * HOUR_MS;
/// From the end of one best total to when the next has surely come.
const NEXT_MS: i64 = 2 * HOUR_MS;
/// Between looks for a total that's due.
const LOOK: Duration = Duration::from_secs(5 * 60);
/// How long totals are kept after they leave the map.
const LINGER: Duration = Duration::from_secs(5 * 60);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Period {
    Day,
    TwoDays,
    ThreeDays,
}

impl Period {
    pub const ALL: [Period; 3] = [Period::Day, Period::TwoDays, Period::ThreeDays];

    pub fn hours(self) -> u32 {
        match self {
            Period::Day => 24,
            Period::TwoDays => 48,
            Period::ThreeDays => 72,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Period::Day => "Rainfall, 24 hours",
            Period::TwoDays => "Rainfall, 48 hours",
            Period::ThreeDays => "Rainfall, 72 hours",
        }
    }
}

/// What a total was made from, best first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// Radar, corrected by the rain gauges that report within the hour.
    Gauges,
    /// The same, 40 minutes sooner and with fewer gauges.
    FewGauges,
    /// Radar alone.
    Radar,
}

impl Source {
    const ALL: [Source; 3] = [Source::Gauges, Source::FewGauges, Source::Radar];

    /// The folder its files are in.
    fn folder(self, period: Period) -> String {
        let hours = period.hours();
        match self {
            Source::Gauges => format!("MultiSensor_QPE_{hours}H_Pass2_00.00"),
            Source::FewGauges => format!("MultiSensor_QPE_{hours}H_Pass1_00.00"),
            Source::Radar => format!("RadarOnly_QPE_{hours}H_00.00"),
        }
    }
}

#[derive(Clone)]
pub struct Total {
    pub period: Period,
    pub source: Source,
    /// When its period ended, in Unix milliseconds.
    pub end_ms: i64,
    pub grid: Arc<Grid>,
}

/// What the ground holds at a point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Reading {
    NoData,
    Dry,
    Rain(f64),
}

/// What there is to see in part of the map.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum View {
    Rain,
    Dry,
    /// Dry wherever there are totals, which isn't everywhere.
    PartlyDry,
    NoData,
}

/// What reads the radar, put aside while rainfall hides it.
#[derive(Default)]
pub struct Aside {
    at: Option<i64>,
    playing: bool,
    rotation: Option<Meter>,
    section: Option<Section>,
}

impl Aside {
    /// Where a paused loop will come back to.
    pub fn paused_at(&self) -> Option<i64> {
        self.at.filter(|_| !self.playing)
    }

    /// Another radar has other scans.
    pub fn forget_radar(&mut self) {
        *self = Self { section: self.section.take(), rotation: self.rotation.take().map(|_| Meter::default()), ..Self::default() };
    }

    /// Another tool has taken the map's clicks.
    pub fn forget_tools(&mut self) {
        (self.rotation, self.section) = (None, None);
    }
}

pub struct Rainfall {
    /// The period on the map, in place of the radar.
    pub shown: Option<Period>,
    pub link: Link,
    pub aside: Aside,
    /// The one on show, and the one before it.
    totals: Vec<Total>,
    feed: Option<Sender<Ask>>,
}

impl Default for Rainfall {
    fn default() -> Self {
        Self { shown: None, link: Link::Connecting, aside: Aside::default(), totals: Vec::new(), feed: None }
    }
}

impl Rainfall {
    /// The total on show, once it has come and until it's too old to matter.
    pub fn total(&self) -> Option<&Total> {
        self.totals.iter().find(|t| Some(t.period) == self.shown && now_ms() - t.end_ms < GONE_MS)
    }

    pub fn is_late(&self) -> bool {
        self.total().is_some_and(|t| is_late(t.end_ms, now_ms()))
    }

    /// There's nothing more to wait for.
    pub fn settled(&self) -> bool {
        self.shown.is_none() || self.link != Link::Connecting
    }

    pub fn tell(&self, ask: Ask) {
        if let Some(feed) = &self.feed {
            feed.send(ask).ok();
        }
    }

    fn hear(&mut self, update: Update) {
        let (period, link) = match update {
            Update::Totals(period, totals) => {
                self.totals = totals;
                (period, Link::Live)
            }
            Update::Offline(period) => (period, Link::Offline),
            Update::Dropped => return self.totals.clear(),
        };
        // An answer about a period since left says nothing of this one.
        if self.shown == Some(period) {
            self.link = link;
        }
    }
}

impl State {
    /// Shows a period's rainfall in place of the radar, or brings the radar back.
    pub fn toggle_rainfall(&mut self, period: Period) {
        if self.rainfall.shown == Some(period) { self.hide_rainfall() } else { self.show_rainfall(period) }
    }

    pub fn show_rainfall(&mut self, period: Period) {
        if self.rainfall.shown.is_none() {
            // The rest of the map shows what's true now, since the loop is out of sight.
            self.rainfall.aside =
                Aside { at: self.at.take(), playing: self.next_frame.take().is_some(), rotation: self.rotation.take(), section: self.section.take() };
        }
        self.rainfall.shown = Some(period);
        self.ask_rainfall();
    }

    /// Brings back the radar as it was left.
    pub fn hide_rainfall(&mut self) {
        if self.rainfall.shown.take().is_none() {
            return;
        }
        self.rainfall.tell(Ask::Show(None));
        let aside = std::mem::take(&mut self.rainfall.aside);
        (self.at, self.next_frame) = (aside.at, aside.playing.then_some(self.now));
        if !self.is_picking() {
            (self.rotation, self.section) = (aside.rotation, aside.section);
        }
    }

    /// Makes way for a tool that reads the radar, in place of any put aside.
    pub fn end_rainfall_for_tool(&mut self) {
        if self.rainfall.shown.is_some() {
            self.end_tools();
            self.hide_rainfall();
        }
    }

    /// Has the feed follow what's on show.
    pub fn ask_rainfall(&mut self) {
        self.rainfall.link = if self.online() { Link::Connecting } else { Link::Offline };
        self.rainfall.tell(Ask::Show(self.rainfall.shown));
    }

    /// Puts a made-up total on the map, for a scene.
    pub fn show_example_rainfall(&mut self, total: Total, camera: Camera) {
        (self.size, self.camera) = ([1280.0, 820.0], camera);
        (self.rainfall.shown, self.rainfall.link, self.staged) = (Some(total.period), Link::Live, true);
        self.rainfall.totals = vec![total];
    }
}

// ---- amounts

/// Codes are even steps of `ln(1 + mm / KNEE_MM)`: about a tenth of a millimetre each for a little
/// rain, and 3% for a lot. 0 is no data and 1 is no rain.
const NO_DATA: u8 = 0;
const DRY: u8 = 1;
const FIRST: u8 = 2;
const KNEE_MM: f64 = 3.0;
/// The most a file's 16 bits hold, and more than has ever fallen in three days.
const MOST_MM: f64 = 6553.5;

fn step() -> f64 {
    (MOST_MM / KNEE_MM).ln_1p() / (u8::MAX - FIRST) as f64
}

/// The totals mark missing with -1 and no coverage with -3. An amount past belief isn't one.
fn code(mm: f32) -> u8 {
    match mm as f64 {
        0.0 => DRY,
        mm if mm > 0.0 && mm <= MOST_MM => FIRST + ((mm / KNEE_MM).ln_1p() / step()).round() as u8,
        _ => NO_DATA,
    }
}

fn read(code: u8) -> Reading {
    match code {
        NO_DATA => Reading::NoData,
        DRY => Reading::Dry,
        _ => Reading::Rain(((code - FIRST) as f64 * step()).exp_m1() * KNEE_MM),
    }
}

impl Total {
    pub fn at(&self, p: Point) -> Reading {
        self.grid.code_at(p).map_or(Reading::NoData, read)
    }

    /// What lies between two corners, north-west and south-east.
    pub fn between(&self, nw: Point, se: Point) -> View {
        let grid = &self.grid;
        let cells = |from: f64, to: f64, count: usize| {
            let end = |at: f64| (at / grid.cell_deg).clamp(0.0, count as f64);
            end(from) as usize..end(to).ceil() as usize
        };
        let (cols, rows) = (cells(nw.lon() - WEST, se.lon() - WEST, grid.cols), cells(NORTH - nw.lat(), NORTH - se.lat(), grid.rows));
        let covered = |p: Point| grid.code_at(p).is_some();
        let (mut dry, mut gaps) = (false, !covered(nw) || !covered(se));
        for row in rows {
            let codes = &grid.codes[row * grid.cols..][cols.clone()];
            if codes.iter().any(|&c| c >= FIRST) {
                return View::Rain;
            }
            dry = dry || codes.contains(&DRY);
            gaps = gaps || codes.contains(&NO_DATA);
        }
        match (dry, gaps) {
            (true, false) => View::Dry,
            (true, true) => View::PartlyDry,
            (false, _) => View::NoData,
        }
    }
}

/// Bands from each depth, in inches, to the next. Blue through violet to gold, rather than the
/// radar's green, yellow and red.
pub const BANDS: [(f64, [u8; 4]); 13] = [
    (0.01, [104, 140, 184, 120]),
    (0.1, [122, 172, 226, 205]),
    (0.25, [74, 134, 222, 255]),
    (0.5, [44, 88, 192, 255]),
    (1.0, [84, 58, 176, 255]),
    (2.0, [138, 58, 186, 255]),
    (3.0, [192, 62, 176, 255]),
    (4.0, [228, 86, 140, 255]),
    (6.0, [240, 126, 96, 255]),
    (8.0, [246, 170, 70, 255]),
    (10.0, [250, 214, 96, 255]),
    (15.0, [252, 240, 184, 255]),
    (20.0, [116, 72, 46, 255]),
];
/// Less than the first band.
const TRACE: [u8; 4] = [104, 140, 184, 60];

pub const MM_PER_INCH: f64 = 25.4;

/// The band an amount falls in, unless it's only a trace.
pub fn band(mm: f64) -> Option<usize> {
    BANDS.partition_point(|b| b.0 * MM_PER_INCH <= mm).checked_sub(1)
}

/// The colour of each code.
pub fn table() -> [[u8; 4]; 256] {
    std::array::from_fn(|code| match read(code as u8) {
        Reading::Rain(mm) => band(mm).map_or(TRACE, |i| BANDS[i].1),
        _ => [0; 4],
    })
}

// ---- the feed

/// What the feed should do.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ask {
    /// Follow a period, or none. Totals are dropped a while after.
    Show(Option<Period>),
    /// No one is looking. Keep the totals, but fetch no more.
    Rest,
    /// Time or the network was lost: try now, if one is on.
    Again,
}

enum Update {
    /// Every total held, now that this period's is the newest there is, if there is one.
    Totals(Period, Vec<Total>),
    Offline(Period),
    Dropped,
}

pub fn start(app: &AppHandle<State>) {
    let (tx, asks) = mpsc::channel();
    let heard = app.clone();
    let publish = move |update| heard.update(move |s, _| if !s.staged { s.rainfall.hear(update) });
    std::thread::Builder::new().name("rainfall".into()).spawn(move || run(&asks, publish)).expect("spawn the rainfall thread");
    app.update(move |s, _| {
        s.rainfall.feed = Some(tx);
        // A snapshot's made-up total stands in for the feed's.
        if !s.staged && s.rainfall.shown.is_some() {
            s.ask_rainfall();
        }
    });
}

/// What has been asked of the feed so far.
struct Asked<'a> {
    asks: &'a Receiver<Ask>,
    show: Option<Period>,
    resting: bool,
    again: bool,
}

impl Asked<'_> {
    fn hear(&mut self, ask: Ask) {
        match ask {
            Ask::Show(show) => (self.show, self.resting) = (show, false),
            Ask::Rest => self.resting = true,
            Ask::Again => self.again = true,
        }
    }

    fn wanted(&self) -> Option<Period> {
        self.show.filter(|_| !self.resting)
    }

    /// Whether what's being fetched is still what's wanted.
    fn still(&mut self, period: Period) -> bool {
        while let Ok(ask) = self.asks.try_recv() {
            self.hear(ask);
        }
        !self.again && self.wanted() == Some(period)
    }
}

fn run(asks: &Receiver<Ask>, publish: impl Fn(Update)) {
    let (mut client, mut watch, mut failures) = (Client::new(), Watch::new(), 0);
    let mut asked = Asked { asks, show: None, resting: false, again: false };
    let mut held: Vec<Total> = Vec::new();
    loop {
        let mut pause = LINGER;
        if let Some(period) = asked.wanted() {
            if std::mem::take(&mut asked.again) {
                client = Client::new();
            }
            match refresh(&client, &mut held, period, &mut asked) {
                Ok(false) => continue,
                Ok(true) => {
                    failures = 0;
                    publish(Update::Totals(period, held.clone()));
                    pause = next_look(held.last().filter(|t| t.period == period).map(|t| (t.source, t.end_ms)), now_ms());
                }
                Err(error) => {
                    eprintln!("rainfall: {error}");
                    failures += 1;
                    publish(Update::Offline(period));
                    // These are large, and an hour old at best: a file that stays bad can wait.
                    pause = if failures > 5 { LOOK } else { retry_after(failures) };
                }
            }
        }
        match wait(asks, &mut watch, pause) {
            Woke::Asked(ask) => {
                asked.hear(ask);
                failures = 0;
            }
            // Connections opened before the sleep are dead, but would look young.
            Woke::Slept => (client, failures) = (Client::new(), 0),
            Woke::Due if asked.show.is_none() && !held.is_empty() => {
                held.clear();
                publish(Update::Dropped);
            }
            Woke::Due => {}
            Woke::Quit => return,
        }
    }
}

/// Fetches a period's best total, or failing that the next best, unless it's held already. It ends
/// up last. Says whether that's still what's wanted.
fn refresh(client: &Client, held: &mut Vec<Total>, period: Period, asked: &mut Asked) -> Result<bool> {
    let now = now_ms();
    held.retain(|t| now - t.end_ms < GONE_MS);
    held.sort_by_key(|t| t.period == period);
    let list = |source| Ok(newest(&client.text(&listing(source, period, now)?)?, now));
    best(now, list, |source, (end_ms, key)| {
        if held.iter().any(|t| (t.period, t.source, t.end_ms) == (period, source, end_ms)) {
            return Ok(true);
        }
        make_room(held, period);
        let Some(file) = client.bytes_while(&format!("{BUCKET}/{key}"), || asked.still(period))? else { return Ok(false) };
        let grid = Arc::new(decode(&file, code)?);
        held.retain(|t| t.period != period);
        held.push(Total { period, source, end_ms, grid });
        Ok(asked.still(period))
    })
}

/// A file's end, in Unix milliseconds, and its key.
type File = (i64, String);

/// Takes the best source's newest file, moving on to the next when that's late, missing or bad.
/// With nothing recent the newest will do, and the best of those as new. True if there is none.
fn best(now: i64, list: impl Fn(Source) -> Result<Option<File>>, mut take: impl FnMut(Source, File) -> Result<bool>) -> Result<bool> {
    let (mut late, mut failure) = (Vec::new(), None);
    for source in Source::ALL {
        match list(source)? {
            Some(file) if is_late(file.0, now) => late.push((source, file)),
            Some(file) => match take(source, file) {
                Ok(wanted) => return Ok(wanted),
                Err(error) => failure = Some(error),
            },
            None => {}
        }
    }
    late.sort_by_key(|(_, file)| std::cmp::Reverse(file.0));
    for (source, file) in late {
        match take(source, file) {
            Ok(wanted) => return Ok(wanted),
            Err(error) => failure = Some(error),
        }
    }
    failure.map_or(Ok(true), Err)
}

/// Leaves this period's total, and the last of the others.
fn make_room(held: &mut Vec<Total>, period: Period) {
    let last = held.iter().rfind(|t| t.period != period).map(|t| t.period);
    held.retain(|t| t.period == period || Some(t.period) == last);
}

/// Where to list a period's files from the past day.
fn listing(source: Source, period: Period, now: i64) -> Result<String> {
    let (folder, since) = (source.folder(period), jiff::Timestamp::from_millisecond(now - GONE_MS)?);
    let (day, time) = (since.strftime("%Y%m%d"), since.strftime("%Y%m%d-%H%M%S"));
    Ok(format!("{BUCKET}/?list-type=2&prefix=CONUS/{folder}/&start-after=CONUS/{folder}/{day}/MRMS_{folder}_{time}"))
}

/// The end and key of the newest file listed that isn't past its day.
fn newest(listing: &str, now: i64) -> Option<File> {
    let files = tags(listing, "Key").filter_map(|key| Some((time_of(key)?, key.to_owned())));
    files.filter(|f| now - f.0 < GONE_MS).max()
}

fn is_late(end_ms: i64, now: i64) -> bool {
    now - end_ms > LATE_MS
}

/// How long until a better or newer total than this may have come.
fn next_look(held: Option<(Source, i64)>, now: i64) -> Duration {
    match held {
        Some((Source::Gauges, end_ms)) => Duration::from_millis((end_ms + NEXT_MS - now).clamp(0, NEXT_MS) as u64).max(LOOK),
        _ => LOOK,
    }
}

// ---- for a scene

/// A made-up storm: rings of every depth round a point, a trace beyond them, no rain past that, and
/// no data to the east.
pub fn example(period: Period, source: Source, center: Point, end_ms: i64) -> Total {
    const CELL_DEG: f64 = 0.02;
    let (cols, rows) = (3500, 1750);
    let mut codes = vec![DRY; cols * rows];
    for (i, cell) in codes.iter_mut().enumerate() {
        let (lon, lat) = (WEST + ((i % cols) as f64 + 0.5) * CELL_DEG - center.lon(), NORTH - ((i / cols) as f64 + 0.5) * CELL_DEG - center.lat());
        let away = (lon * 0.8).hypot(lat * 1.3);
        *cell = match away {
            _ if lon > 2.6 => code(-3.0),
            ..1.8 => code((900.0 * (-away * 5.0).exp()) as f32),
            ..2.0 => code(0.2),
            _ => code(0.0),
        };
    }
    Total { period, source, end_ms, grid: Arc::new(Grid { cols, rows, cell_deg: CELL_DEG, codes }) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Measure;
    use crate::command::Command;
    use crate::palette::Product;
    use rune::{Key, KeyEvent, Tx};

    fn total(period: Period, codes: Vec<u8>, cols: usize) -> Total {
        let rows = codes.len() / cols;
        Total { period, source: Source::Gauges, end_ms: now_ms() - HOUR_MS, grid: Arc::new(Grid { cols, rows, cell_deg: 0.01, codes }) }
    }

    #[test]
    fn amounts_survive_their_codes_from_a_trace_to_a_hurricane() {
        for tenths in 1..=65_535 {
            let mm = tenths as f64 / 10.0;
            let Reading::Rain(back) = read(code(mm as f32)) else { panic!("{mm} mm is rain") };
            assert!((back - mm).abs() < 0.05 + mm * 0.016, "{mm} came back as {back}");
        }
        let few: Vec<u8> = (1..=20).map(|hundredths| code(hundredths as f32 * 0.254)).collect();
        assert!(few.is_sorted_by(|a, b| a < b), "each hundredth of an inch stands apart");
        assert!(code(3000.0) < code(4000.0) && code(4000.0) < code(6500.0), "nothing is capped");
    }

    #[test]
    fn no_rain_no_data_and_nonsense_are_told_apart() {
        assert_eq!(read(code(0.0)), Reading::Dry);
        for bad in [-1.0, -3.0, -999.0, f32::NAN, f32::INFINITY, 1e9] {
            assert_eq!(read(code(bad)), Reading::NoData, "{bad}");
        }
        assert!(matches!(read(code(0.01)), Reading::Rain(_)), "the least of rain isn't none");
    }

    #[test]
    fn every_band_has_its_own_colour_and_starts_where_it_says() {
        let colors = table();
        assert_eq!((colors[NO_DATA as usize], colors[DRY as usize]), ([0; 4], [0; 4]));
        for (i, (inches, color)) in BANDS.iter().enumerate() {
            assert_eq!(band(inches * MM_PER_INCH), Some(i));
            assert_eq!(colors[code((inches * MM_PER_INCH * 1.04) as f32) as usize], *color, "{inches} in");
            assert_eq!(BANDS.iter().filter(|b| b.1 == *color).count(), 1);
        }
        assert_eq!(band(0.2), None);
        assert_eq!(colors[code(0.2) as usize], TRACE);
    }

    #[test]
    fn a_dry_view_is_not_one_without_data() {
        let t = total(Period::Day, vec![1, 1, 0, 0, 1, 9, 0, 0], 4);
        let corner = |row: f64, col: f64| Point::from_lat_lon(NORTH - row * 0.01, WEST + col * 0.01);
        assert_eq!(t.between(corner(0.1, 0.1), corner(0.9, 1.9)), View::Dry);
        assert_eq!(t.between(corner(0.1, 0.1), corner(1.9, 1.9)), View::Rain);
        assert_eq!(t.between(corner(0.1, 0.1), corner(0.9, 3.9)), View::PartlyDry);
        assert_eq!(t.between(corner(0.1, 2.1), corner(1.9, 3.9)), View::NoData);
        assert_eq!(t.between(corner(-0.5, 0.1), corner(0.9, 1.9)), View::PartlyDry, "past the grid's edge");
        assert_eq!(t.between(Point::from_lat_lon(22.0, -160.0), Point::from_lat_lon(19.0, -154.0)), View::NoData, "Hawaii");
        assert_eq!(t.at(Point::from_lat_lon(61.2, -150.0)), Reading::NoData, "Alaska");
    }

    #[test]
    fn the_newest_file_is_found_and_what_is_not_one_is_passed_over() {
        let now = "2026-12-26T15:30:00Z".parse::<jiff::Timestamp>().unwrap().as_millisecond();
        let name = |stamp: &str| format!("<Key>CONUS/A/20261226/MRMS_MultiSensor_QPE_24H_Pass2_00.00_{stamp}.grib2.gz</Key>");
        let list = [name("20261226-130000"), name("20261226-140000"), name("garbage"), "<Key>index.html</Key>".into()].concat();
        let (end, key) = newest(&list, now).unwrap();
        assert_eq!(now - end, HOUR_MS * 3 / 2);
        assert!(key.contains("-140000"));
        assert!(!is_late(end, now) && is_late(end - 2 * HOUR_MS, now));
        assert_eq!(newest(&name("20261224-140000"), now), None, "that was days ago");
        assert_eq!(newest("not xml", now), None);
        let url = listing(Source::Gauges, Period::ThreeDays, now).unwrap();
        assert!(url.ends_with("start-after=CONUS/MultiSensor_QPE_72H_Pass2_00.00/20261225/MRMS_MultiSensor_QPE_72H_Pass2_00.00_20261225-153000"), "{url}");
    }

    #[test]
    fn the_best_total_is_taken_unless_it_is_late_missing_or_bad() {
        use Source::{FewGauges, Gauges, Radar};
        // Each source's hours since its newest ended, and which of them can't be read.
        let taken = |hours: [Option<i64>; 3], bad: &[Source]| {
            let mut tried = Vec::new();
            let done = best(
                100 * HOUR_MS,
                |source| Ok(hours[source as usize].map(|h| ((100 - h) * HOUR_MS, String::new()))),
                |source, _| {
                    tried.push(source);
                    if bad.contains(&source) { Err("bad".into()) } else { Ok(true) }
                },
            );
            (done.is_ok(), tried)
        };
        assert_eq!(taken([Some(2), Some(1), Some(1)], &[]), (true, vec![Gauges]), "more gauges beat a newer hour");
        assert_eq!(taken([Some(5), Some(1), Some(1)], &[]), (true, vec![FewGauges]));
        assert_eq!(taken([None, None, Some(1)], &[]), (true, vec![Radar]));
        assert_eq!(taken([Some(9), Some(9), Some(7)], &[]), (true, vec![Radar]), "all are late, so the newest");
        assert_eq!(taken([Some(9), Some(9), Some(9)], &[]), (true, vec![Gauges]));
        assert_eq!(taken([Some(1), Some(1), Some(1)], &[Gauges]), (true, vec![Gauges, FewGauges]));
        assert_eq!(taken([Some(1), None, Some(8)], &[Gauges, Radar]), (false, vec![Gauges, Radar]));
        assert_eq!(taken([None; 3], &[]), (true, vec![]));
        assert!(best(0, |_| Err("no network".into()), |_, _| Ok(true)).is_err());
    }

    #[test]
    fn a_new_total_is_looked_for_when_it_is_due() {
        let minutes = |held, now: i64| next_look(held, now * 60_000).as_secs() / 60;
        assert_eq!(minutes(Some((Source::Gauges, 0)), 60), 60);
        assert_eq!(minutes(Some((Source::Gauges, 0)), 150), 5, "it's overdue");
        assert_eq!(minutes(Some((Source::FewGauges, 0)), 60), 5, "a better one may come");
        assert_eq!(minutes(None, 0), 5);
    }

    #[test]
    fn only_the_last_other_period_is_kept() {
        let mut held: Vec<Total> = Period::ALL.map(|p| total(p, vec![1], 1)).into();
        make_room(&mut held, Period::ThreeDays);
        assert_eq!(held.iter().map(|t| t.period).collect::<Vec<_>>(), [Period::TwoDays, Period::ThreeDays]);
        make_room(&mut held, Period::Day);
        assert_eq!(held.iter().map(|t| t.period).collect::<Vec<_>>(), [Period::ThreeDays]);
    }

    #[test]
    fn asking_for_something_else_ends_a_download() {
        let (tx, asks) = mpsc::channel();
        let mut asked = Asked { asks: &asks, show: Some(Period::Day), resting: false, again: false };
        assert!(asked.still(Period::Day));
        tx.send(Ask::Show(Some(Period::TwoDays))).unwrap();
        assert!(!asked.still(Period::Day) && asked.still(Period::TwoDays));
        tx.send(Ask::Rest).unwrap();
        assert!(!asked.still(Period::TwoDays));
        assert_eq!((asked.wanted(), asked.show), (None, Some(Period::TwoDays)));
    }

    #[test]
    fn rainfall_puts_the_radar_aside_and_brings_it_back_as_it_was() {
        let (mut s, mut tx) = (State::new(), Tx::default());
        s.size = [1280.0, 820.0];
        s.product = Product::Velocity;
        (s.at, s.next_frame, s.rotation) = (Some(5), Some(1.0), Some(Meter::default()));
        let (camera, site) = (s.camera, s.site.id);
        s.run(Command::Rainfall(Period::Day), &mut tx);
        assert!(s.at_newest() && !s.is_playing() && s.metering().is_none());
        assert_eq!(s.is_on(Command::Show(Product::Velocity)), Some(false));
        for radar in [Command::Play, Command::StepBack, Command::HigherTilt] {
            assert!(!s.can(radar), "{radar:?} would act out of sight");
        }
        s.run(Command::Rainfall(Period::ThreeDays), &mut tx);
        assert_eq!(s.is_on(Command::Rainfall(Period::ThreeDays)), Some(true));
        assert_eq!(s.is_on(Command::Rainfall(Period::Day)), Some(false));
        s.run(Command::Rainfall(Period::ThreeDays), &mut tx);
        assert!(s.rainfall.shown.is_none() && s.at == Some(5) && s.is_playing() && s.metering().is_some());
        assert_eq!((s.product, s.camera, s.site.id), (Product::Velocity, camera, site));
    }

    #[test]
    fn choosing_a_product_or_a_radar_tool_ends_rainfall() {
        let (mut s, mut tx) = (State::new(), Tx::default());
        s.size = [1280.0, 820.0];
        s.show_rainfall(Period::Day);
        s.run(Command::Show(Product::Correlation), &mut tx);
        assert!(s.rainfall.shown.is_none() && s.product == Product::Correlation);

        s.show_rainfall(Period::Day);
        s.run(Command::Section, &mut tx);
        assert!(s.rainfall.shown.is_none() && s.section.is_some());
        s.show_rainfall(Period::Day);
        s.run(Command::Rotation, &mut tx);
        assert!(s.rainfall.shown.is_none() && s.metering().is_some() && s.section.is_none(), "only one tool is ever on");

        s.show_rainfall(Period::Day);
        s.run(Command::Measure, &mut tx);
        assert!(s.rainfall.shown.is_some() && s.measure.is_some(), "distances don't need the radar");
        s.measure = Some(Measure::default());
        s.hide_rainfall();
        assert!(s.measure.is_some() && s.rotation.is_none());
    }

    #[test]
    fn another_radar_keeps_nothing_of_the_last_ones_loop() {
        let mut s = State::new();
        s.size = [1280.0, 820.0];
        s.site = crate::geo::site("KTLX").unwrap();
        (s.at, s.next_frame) = (Some(5), Some(1.0));
        s.show_rainfall(Period::Day);
        s.open_site(crate::geo::site("KFWS").unwrap());
        assert!(s.rainfall.shown.is_some());
        s.hide_rainfall();
        assert!(s.at_newest() && !s.is_playing());
    }

    #[test]
    fn escape_closes_the_places_panel_then_rainfall_then_a_warning() {
        let (mut s, mut tx) = (State::new(), Tx::default());
        s.show_rainfall(Period::Day);
        (s.places_open, s.selected) = (true, Some("a".into()));
        let open = |s: &State| (s.places_open, s.rainfall.shown.is_some(), s.selected.is_some());
        let escape = KeyEvent { key: Key::Escape, mods: Default::default() };
        for left in [(false, true, true), (false, false, true), (false, false, false)] {
            assert!(s.on_key(&escape, &mut tx));
            assert_eq!(open(&s), left);
        }
    }

    #[test]
    fn the_feed_rests_with_the_window_out_of_sight_and_follows_the_period_after() {
        let (tx, asks) = mpsc::channel();
        let mut s = State::new();
        s.rainfall.feed = Some(tx);
        s.show_rainfall(Period::TwoDays);
        s.keep_up(false);
        s.count_hidden(now_ms() + 6 * 60_000);
        s.keep_up(true);
        s.hide_rainfall();
        let on = Ask::Show(Some(Period::TwoDays));
        assert_eq!(asks.try_iter().collect::<Vec<_>>(), [on, Ask::Rest, on, Ask::Show(None)]);
    }

    #[test]
    fn an_answer_about_another_period_does_not_settle_this_one() {
        let mut s = State::new();
        s.show_rainfall(Period::Day);
        s.show_rainfall(Period::TwoDays);
        s.rainfall.hear(Update::Totals(Period::Day, vec![total(Period::Day, vec![1], 1)]));
        assert!(s.rainfall.link == Link::Connecting && s.rainfall.total().is_none());
        s.rainfall.hear(Update::Totals(Period::TwoDays, vec![total(Period::TwoDays, vec![1], 1)]));
        assert!(s.rainfall.settled() && s.rainfall.total().is_some());
        s.rainfall.totals[0].end_ms -= GONE_MS;
        assert!(s.rainfall.total().is_none(), "a day-old total goes away");
    }

    #[test]
    fn a_file_that_is_not_a_total_is_refused() {
        assert!(decode(b"<html>Not found</html>", code).is_err());
        let zip = |bytes: &[u8]| {
            let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
            std::io::Write::write_all(&mut gz, bytes).unwrap();
            gz.finish().unwrap()
        };
        assert!(decode(&zip(b"GRIB"), code).is_err());
        assert!(decode(&zip(&[b"GRIB".as_slice(), &[0; 200]].concat()), code).is_err());
    }
}
