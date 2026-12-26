//! Satellite clouds, under the radar: infrared, water vapor, visible, and two that combine them.
//!
//! The pictures come from the GOES satellites' own files, which NOAA puts in public buckets about
//! three minutes after a scan begins, every five minutes, or every minute where a satellite is watching a
//! storm. Only the squares in view are fetched, and at no more detail than the screen can show. When the
//! files can't be had, NOAA's nowCOAST stands in with coarser pictures.

pub mod goes;
mod hdf5;
pub mod kind;
pub mod nowcoast;
mod sunlight;

use std::collections::{BTreeSet, HashMap};
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rune::AppHandle;

use crate::State;
use crate::feed::parallel;
use crate::geo::{Camera, Point};
use crate::net::Result;
use crate::recovery::{Connection, Woke, now_ms};

use goes::{Bird, Entry, Look, Sector, Squares, StormBox, Window};
use kind::{DARK, Kind, NO_DATA, Scale};
use nowcoast::{COVERAGE, Feed, Frame};

const POLL: Duration = Duration::from_secs(60);
const WORKERS: usize = 3;
/// Pictures in a row that can't be had before waiting a while.
const MOST_BAD: usize = 3;
/// The most pictures wanted at once. An hour has 13.
const MOST: usize = 16;
/// The most squares of the satellites' files for an hour's pictures, at about 75 KB each. A view that would take
/// more gets fewer pictures, so no loop downloads much more than 100 MB.
const MOST_SQUARES_IN_HOUR: usize = 1_400;
const MOST_LISTING_BYTES: u64 = 1 << 20;
/// How long nowCOAST stands in before the satellites' files are tried again.
const STAND_IN: Duration = Duration::from_secs(5 * 60);

/// Pictures come about 3 minutes after they're taken, 10 for the whole disk, and sometimes more.
const EARLIER_MS: i64 = 20 * 60_000;
/// A picture from after the scan is no more than the gap between two, so that now never shows over then.
const LATER_MS: i64 = 5 * 60_000;
/// Past this, the clouds have moved enough to say how far apart the two are.
const NOTABLE_MS: i64 = 5 * 60_000;
/// Both satellites scan the lower 48 states at once, and their files come seconds apart. One whose
/// newest is older than this has stopped, and isn't waited for.
const TOGETHER_MS: i64 = 4 * 60_000;
const STOPPED_MS: i64 = 12 * 60_000;

/// How often to ask where the satellites' boxes are. They stay put for hours.
const BOXES_EVERY: Duration = Duration::from_secs(5 * 60);
/// A picture of more squares than this shows coarse first.
const MANY_SQUARES: usize = 40;
/// Pixels per point on the displays a picture's detail is chosen for.
const DENSITY: f64 = 2.0;

/// How long the map must be still before its clouds are fetched.
const SETTLE_SECONDS: f64 = 0.4;

/// A piece of the map.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub min: Point,
    pub max: Point,
}

impl Area {
    fn of(camera: Camera, size: [f32; 2]) -> Self {
        Self { min: camera.unproject([0.0; 2], size), max: camera.unproject(size, size) }
    }

    fn meet(self, other: Self) -> Option<Self> {
        let min = Point { x: self.min.x.max(other.min.x), y: self.min.y.max(other.min.y) };
        let max = Point { x: self.max.x.min(other.max.x), y: self.max.y.min(other.max.y) };
        (min.x < max.x && min.y < max.y).then_some(Self { min, max })
    }

    fn holds(self, inner: Self) -> bool {
        self.min.x <= inner.min.x && self.min.y <= inner.min.y && self.max.x >= inner.max.x && self.max.y >= inner.max.y
    }

    /// Places spread evenly inside it, so many across and down.
    fn sample(self, across: usize) -> impl Iterator<Item = Point> {
        let along = move |from: f64, to: f64, i: usize| from + (to - from) * (i as f64 + 0.5) / across as f64;
        (0..across * across).map(move |i| Point { x: along(self.min.x, self.max.x, i % across), y: along(self.min.y, self.max.y, i / across) })
    }
}

/// Where a sheet's pixels lie.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ground {
    /// As a satellite sees them.
    Sky(Window),
    /// Laid out on the map.
    Map(Frame),
}

impl Ground {
    /// Pixels across and down.
    pub fn size(self) -> [usize; 2] {
        match self {
            Ground::Sky(w) => [w.cols, w.rows],
            Ground::Map(f) => [f.cols, f.rows],
        }
    }
}

/// What a sheet has of a picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layer {
    /// What the kind measures, at its finest.
    Main,
    /// Infrared, for the night or for colour.
    Tops,
    /// How green and how blue it is, against its red.
    Tint,
}

/// A code for each pixel, a row at a time. See [`Kind`].
#[derive(Clone, Debug, PartialEq)]
pub enum Codes {
    Bytes(Vec<u8>),
    Deep(Vec<u16>),
    Pairs(Vec<[u8; 2]>),
}

impl Codes {
    fn get(&self, i: usize) -> u16 {
        match self {
            Codes::Bytes(codes) => codes[i] as u16,
            Codes::Deep(codes) => codes[i],
            Codes::Pairs(codes) => codes[i][0] as u16,
        }
    }

    /// The same at half the size, each pixel the mean of four, for a screen that can't show them all.
    fn halved(&self, cols: usize, rows: usize) -> Self {
        /// The mean of those that are measurements. With none, night wins over nothing.
        fn mean(four: [u16; 4]) -> u16 {
            let (sum, count) = four.iter().filter(|c| **c > DARK).fold((0, 0), |(sum, count), &c| (sum + c as u32, count + 1));
            let mean = (sum + count / 2).checked_div(count);
            mean.map_or_else(|| four.into_iter().max().unwrap_or(NO_DATA), |mean| mean as u16)
        }
        fn halve<T: Copy, U>(codes: &[T], cols: usize, rows: usize, one: impl Fn([T; 4]) -> U) -> Vec<U> {
            let (across, down) = ((cols / 2).max(1), (rows / 2).max(1));
            let at = |c: usize, r: usize| codes[r.min(rows - 1) * cols + c.min(cols - 1)];
            (0..across * down)
                .map(|i| (i % across * 2, i / across * 2))
                .map(|(c, r)| one([at(c, r), at(c + 1, r), at(c, r + 1), at(c + 1, r + 1)]))
                .collect()
        }
        match self {
            Codes::Bytes(codes) => Codes::Bytes(halve(codes, cols, rows, |four| mean(four.map(u16::from)) as u8)),
            Codes::Deep(codes) => Codes::Deep(halve(codes, cols, rows, mean)),
            Codes::Pairs(codes) => Codes::Pairs(halve(codes, cols, rows, |four| [0, 1].map(|i| mean(four.map(|c| c[i] as u16)) as u8))),
        }
    }
}

/// One satellite's part of a layer, or the whole of one from nowCOAST.
pub struct Sheet {
    pub layer: Layer,
    pub ground: Ground,
    pub codes: Codes,
    /// The same at a half and a quarter of the size.
    pub smaller: [Codes; 2],
}

impl Sheet {
    fn new(layer: Layer, ground: Ground, codes: Codes) -> Self {
        let [cols, rows] = ground.size();
        let half = codes.halved(cols, rows);
        let quarter = half.halved((cols / 2).max(1), (rows / 2).max(1));
        Self { layer, ground, codes, smaller: [half, quarter] }
    }

    /// The code at a place, if there's data for it.
    fn at(&self, p: Point) -> Option<u16> {
        let [x, y] = match self.ground {
            Ground::Sky(window) => window.cell(p)?,
            Ground::Map(frame) => frame.cell(p),
        };
        let [cols, rows] = self.ground.size();
        let inside = (0.0..cols as f64).contains(&x) && (0.0..rows as f64).contains(&y);
        inside.then(|| self.codes.get(y as usize * cols + x as usize)).filter(|&code| code != NO_DATA)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// The satellites' own files.
    Files,
    NowCoast,
}

/// What to fetch for a view: from the satellites' files, and from nowCOAST in case they can't be had.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub kind: Kind,
    windows: Vec<Window>,
    frame: Option<Frame>,
}

impl Plan {
    fn around(camera: Camera, size: [f32; 2], kind: Kind, looping: bool, boxes: &[StormBox]) -> Option<Self> {
        let (windows, frame) = (goes::windows(&look(camera, size, kind, looping, boxes)), Frame::around(camera, size, kind));
        (!windows.is_empty() || frame.is_some()).then_some(Self { kind, windows, frame })
    }

    /// Whether it still does for a view, or another should be made.
    fn serves(&self, camera: Camera, size: [f32; 2], kind: Kind, looping: bool, boxes: &[StormBox]) -> bool {
        self.kind == kind
            && self.frame.is_none_or(|f| f.serves(camera, size, kind))
            && self.frame.is_some() == Area::of(camera, size).meet(*COVERAGE).is_some()
            && goes::serve(&self.windows, &look(camera, size, kind, looping, boxes))
    }

    /// Whether to show the same ground coarse before its many squares have come.
    fn starts_rough(&self, pictures: usize) -> bool {
        let squares: usize = self.windows.iter().filter(|w| w.grain < goes::COARSE).map(|w| w.squares()).sum();
        squares > if pictures > 1 { 0 } else { MANY_SQUARES }
    }

    /// How many pictures an hour of it may have.
    fn most(&self) -> usize {
        (MOST_SQUARES_IN_HOUR / goes::cost(&self.windows, self.kind).max(1)).clamp(5, MOST)
    }

    /// Whether it uses a box scanned every minute.
    fn is_of_a_storm(&self) -> bool {
        self.windows.iter().any(|w| matches!(w.sector, Sector::Storm { .. }))
    }
}

fn look(camera: Camera, size: [f32; 2], kind: Kind, looping: bool, boxes: &[StormBox]) -> Look<'_> {
    let pixel_m = 1.0 / (camera.scale() * DENSITY) / camera.center.per_metre();
    Look { view: Area::of(camera, size), kind, pixel_m, looping, boxes }
}

pub struct Picture {
    /// When it was taken, in Unix milliseconds.
    pub ms: i64,
    pub plan: Plan,
    pub origin: Origin,
    /// It has less detail than its plan. The rest is on its way.
    rough: bool,
    /// Each layer from GOES-East, then GOES-West, if both see the view.
    pub sheets: Vec<Sheet>,
}

impl Picture {
    /// The way to the sun when it was taken, on axes from the Earth's centre towards 0 east, 90 east and
    /// the north pole.
    pub fn sun(&self) -> [f64; 3] {
        sunlight::sun(self.ms)
    }

    fn layer(&self, layer: Layer, p: Point) -> u16 {
        self.sheets.iter().filter(|s| s.layer == layer).find_map(|s| s.at(p)).unwrap_or(NO_DATA)
    }

    /// The code at a place, or [`NO_DATA`].
    pub fn at(&self, p: Point) -> u16 {
        self.layer(Layer::Main, p)
    }

    /// The code at a place in the scale of the kind's key, or [`NO_DATA`].
    fn on_key(&self, p: Point) -> u16 {
        self.layer(if self.plan.kind == Kind::StormTops { Layer::Tops } else { Layer::Main }, p)
    }

    /// The shares of a view it has no data for, and where it was too dark for a visible one.
    fn gaps(&self, view: Area) -> [f32; 2] {
        const ACROSS: usize = 16;
        let bare = |p: Point, code: u16| code == NO_DATA || code == DARK && self.plan.kind.has_night() && self.layer(Layer::Tops, p) == NO_DATA;
        let count = view.sample(ACROSS).fold([0, 0], |[none, dark], p| {
            let code = self.at(p);
            [none + bare(p, code) as usize, dark + (code == DARK && !bare(p, code)) as usize]
        });
        count.map(|c| c as f32 / (ACROSS * ACROSS) as f32)
    }
}

/// What the feed should fetch.
#[derive(Clone, Debug, PartialEq)]
struct Want {
    plan: Plan,
    /// The scans that need clouds, oldest first. With none, the newest picture will do.
    times: Vec<i64>,
}

#[derive(Clone, Debug, Default, PartialEq)]
enum Ask {
    Show(Want),
    /// Keep the pictures, but fetch no more.
    Paused,
    #[default]
    Off,
    /// Time or the network was lost: try now, on new connections.
    Again,
}

enum Update {
    /// Every picture held, and what was asked for if that's all there is of it.
    Pictures(Vec<Arc<Picture>>, Option<Want>),
    /// Where the satellites' boxes are.
    Boxes(Vec<StormBox>),
    Offline,
}

#[derive(Default)]
pub struct Satellite {
    pictures: Vec<Arc<Picture>>,
    /// What the feed has finished fetching.
    done: Option<Want>,
    failing: bool,
    /// The view when it last moved, and when that was.
    view: Option<(Camera, [f32; 2], f64)>,
    /// What the plan last asked for was found to serve.
    served: Option<(Camera, [f32; 2], Kind, bool)>,
    /// The boxes scanned every minute, once the feed has looked.
    boxes: Option<Vec<StormBox>>,
    /// What the feed was last told.
    asked: Ask,
    feed: Option<Sender<Ask>>,
    /// Counts what the feed has been told, so that it can drop a picture no one wants any more.
    told: Arc<AtomicU64>,
    /// The time on show, whose picture the feed fetches first.
    showing: Arc<AtomicI64>,
}

/// How much of a view was too dark for a visible picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dark {
    None,
    Some,
    All,
}

/// What to say of the clouds while the layer is on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Status {
    /// Clouds are on show.
    Shown {
        ms: i64,
        /// How long after the picture the radar scanned, if that's worth saying.
        behind_ms: Option<i64>,
        /// Some of the view has no picture.
        partial: bool,
        dark: Dark,
        origin: Origin,
    },
    Loading,
    Offline,
    Failing,
    /// No satellite sees this part of the world.
    Beyond,
    /// Nothing was taken close enough to the scan's time.
    NoneThen,
}

/// Whether a picture shows the sky much as it was at a time.
fn fits(picture_ms: i64, ms: i64) -> bool {
    (-LATER_MS..=EARLIER_MS).contains(&(ms - picture_ms))
}

/// The picture for a time: one made for this view if there is one, then the nearest in time, then the
/// satellites' own.
fn choose<'a>(pictures: &'a [Arc<Picture>], kind: Kind, ms: i64, view: Area, plan: Option<&Plan>) -> Option<&'a Arc<Picture>> {
    let near = pictures.iter().filter(|p| p.plan.kind == kind && fits(p.ms, ms));
    let rank = |p: &Picture| (Some(&p.plan) != plan, (p.ms - ms).abs(), p.origin != Origin::Files);
    let mut near: Vec<_> = near.collect();
    near.sort_by_key(|p| rank(p));
    // One made for another view may show none of this one.
    near.into_iter().find(|p| Some(&p.plan) == plan || view.sample(5).any(|at| p.at(at) != NO_DATA))
}

/// The listed pictures that some scans need, newest first. If that's more than `most`, only the first of
/// every 10 minutes counts, or of every 15 or 20, and the newest. They go by the clock, so that the next scan
/// needs no others.
fn needed(scans: &[i64], listed: &[i64], most: usize) -> Vec<i64> {
    const STEP_MS: i64 = 5 * 60_000;
    let from = |listed: &[i64]| {
        let nearest = |ms: &i64| listed.iter().copied().filter(|&p| fits(p, *ms)).min_by_key(|p| (p - ms).abs());
        let mut needed: Vec<i64> = if scans.is_empty() { listed.last().copied().into_iter().collect() } else { scans.iter().filter_map(nearest).collect() };
        needed.sort_unstable_by(|a, b| b.cmp(a));
        needed.dedup();
        needed.truncate(MOST);
        needed
    };
    let mut needed = from(listed);
    for steps in 2..=4 {
        if needed.len() <= most {
            break;
        }
        let part = |ms: i64| ms.div_euclid(steps * STEP_MS);
        let first = |i: usize| i + 1 == listed.len() || i == 0 || part(listed[i]) != part(listed[i - 1]);
        needed = from(&(0..listed.len()).filter(|&i| first(i)).map(|i| listed[i]).collect::<Vec<_>>());
    }
    needed
}

impl State {
    pub fn toggle_satellite(&mut self) {
        self.layers.satellite = !self.layers.satellite;
        self.steer_satellite();
    }

    /// Shows a kind of picture, turning the clouds on.
    pub fn show_clouds(&mut self, kind: Kind) {
        (self.layers.satellite, self.layers.clouds) = (true, kind);
        self.steer_satellite();
    }

    /// Goes on to the next kind of picture. With the clouds off, it brings back the last one.
    pub fn next_clouds(&mut self) {
        let kind = self.layers.clouds;
        self.show_clouds(if self.layers.satellite { kind.next() } else { kind });
    }

    /// The layer is on. Over a forecast it stays hidden: no satellite has seen the hours to come.
    fn clouds_wanted(&self) -> bool {
        self.layers.satellite && !self.forecast.on
    }

    /// The time the clouds should match.
    fn clouds_ms(&self) -> i64 {
        self.shown_ms().unwrap_or_else(now_ms)
    }

    fn satellite_plan(&self) -> Option<&Plan> {
        match &self.satellite.asked {
            Ask::Show(want) => Some(&want.plan),
            _ => None,
        }
    }

    /// The clouds to draw under what's on show.
    pub fn clouds(&self) -> Option<&Arc<Picture>> {
        if !self.clouds_wanted() {
            return None;
        }
        choose(&self.satellite.pictures, self.layers.clouds, self.clouds_ms(), Area::of(self.camera, self.size), self.satellite_plan())
    }

    /// How cloudy it is at the pointer, as a code, if it's over a picture.
    pub fn cloud_at_pointer(&self) -> Option<u16> {
        let at = self.camera.unproject(self.pointer?, self.size);
        Some(self.clouds()?.on_key(at)).filter(|&code| code != NO_DATA)
    }

    pub fn satellite_status(&self) -> Option<Status> {
        /// While more may come, a picture can miss some of the view. Once all has, a gap is there to
        /// stay, and looks like clear sky.
        const MOST_MISSING: [f32; 2] = [0.15, 0.02];
        if !self.clouds_wanted() {
            return None;
        }
        let view = Area::of(self.camera, self.size);
        let done = matches!(&self.satellite.asked, Ask::Show(want) if self.satellite.done.as_ref() == Some(want));
        if let Some(picture) = self.clouds() {
            let behind = self.clouds_ms() - picture.ms;
            let [missing, dark] = picture.gaps(view);
            return Some(Status::Shown {
                ms: picture.ms,
                behind_ms: (behind.abs() >= NOTABLE_MS).then_some(behind),
                partial: missing > MOST_MISSING[done as usize],
                dark: if dark == 0.0 { Dark::None } else if dark + missing > 0.97 { Dark::All } else { Dark::Some },
                origin: picture.origin,
            });
        }
        Some(match () {
            _ if view.meet(*COVERAGE).is_none() && !goes::sees(view) => Status::Beyond,
            _ if !self.online() => Status::Offline,
            _ if self.satellite.failing => Status::Failing,
            _ if done => Status::NoneThen,
            _ => Status::Loading,
        })
    }

    /// There's nothing more to wait for, for a snapshot.
    pub fn satellite_settled(&self) -> bool {
        // A box may have a fresher picture, once it's known where they are.
        let looked = self.satellite.boxes.is_some() || !self.at_newest();
        let final_one = |p: &Arc<Picture>| self.satellite_plan() == Some(&p.plan) && !p.rough && (looked || p.origin == Origin::NowCoast);
        let current = self.staged || self.clouds().is_none_or(final_one);
        current && !matches!(self.satellite_status(), Some(Status::Loading | Status::Failing))
    }

    /// Tells the feed what the view needs now, if that has changed. Cheap enough to call every frame.
    pub fn steer_satellite(&mut self) {
        // Made-up clouds stand in for the feed's.
        if self.staged {
            return;
        }
        self.satellite.showing.store(self.clouds_ms(), Ordering::Relaxed);
        let (camera, size, now) = (self.camera, self.size, self.now);
        if self.satellite.view.is_none_or(|(c, s, _)| (c, s) != (camera, size)) {
            self.satellite.view = Some((camera, size, now));
        }
        let ask = self.satellite_ask();
        if ask == self.satellite.asked {
            return;
        }
        if ask == Ask::Off {
            (self.satellite.pictures, self.satellite.done, self.satellite.failing) = (Vec::new(), None, false);
            (self.satellite.boxes, self.satellite.served) = (None, None);
        }
        self.satellite.asked = ask.clone();
        self.tell_satellite(ask);
    }

    fn satellite_ask(&mut self) -> Ask {
        if !self.clouds_wanted() {
            return Ask::Off;
        }
        if self.resting() || !self.online() || self.size[0] == 0.0 {
            return Ask::Paused;
        }
        let settled = self.satellite.view.is_some_and(|(.., since)| self.now - since >= SETTLE_SECONDS);
        // The past is fetched once someone looks at it.
        let looping = !self.at_newest() || self.is_playing();
        let need = (self.camera, self.size, self.layers.clouds, looping);
        let (camera, size, kind, _) = need;
        let boxes = self.satellite.boxes.as_deref().unwrap_or_default();
        let had = match &self.satellite.asked {
            Ask::Show(want) if want.plan.kind == kind => Some(&want.plan),
            _ => None,
        };
        let plan = had.filter(|p| !settled || self.satellite.served == Some(need) || p.serves(camera, size, kind, looping, boxes)).cloned();
        let Some(plan) = plan.or_else(|| Plan::around(camera, size, kind, looping, boxes)) else { return Ask::Paused };
        if settled {
            self.satellite.served = Some(need);
        }
        let times = if looping { self.times() } else { self.shown_ms().into_iter().collect() };
        Ask::Show(Want { plan, times })
    }

    /// Has the feed try now, whatever it was waiting for.
    pub fn retry_satellite(&self) {
        self.tell_satellite(Ask::Again);
    }

    fn tell_satellite(&self, ask: Ask) {
        self.satellite.told.fetch_add(1, Ordering::Relaxed);
        if let Some(feed) = &self.satellite.feed {
            feed.send(ask).ok();
        }
    }

    fn hear_satellite(&mut self, update: Update) {
        // One sent before the layer went off.
        if !self.layers.satellite || self.staged {
            return;
        }
        match update {
            Update::Pictures(pictures, done) => (self.satellite.pictures, self.satellite.done, self.satellite.failing) = (pictures, done, false),
            Update::Boxes(boxes) => {
                (self.satellite.boxes, self.satellite.served) = (Some(boxes), None);
                // A map that's still moving says so again with its next frame.
                if let Some((.., since)) = &mut self.satellite.view {
                    *since = f64::MIN;
                }
                self.steer_satellite();
            }
            Update::Offline => self.satellite.failing = true,
        }
    }
}

pub fn start(app: &AppHandle<State>) {
    let (tx, rx) = mpsc::channel();
    let told = Arc::new(AtomicU64::new(0));
    let heard = app.clone();
    let publish = move |update| heard.update(move |s, _| s.hear_satellite(update));
    let showing = Arc::new(AtomicI64::new(i64::MAX));
    let shared = (told.clone(), showing.clone());
    std::thread::Builder::new().name("satellite".into()).spawn(move || run(&rx, shared, publish)).expect("spawn the satellite thread");
    app.update(move |s, _| {
        tx.send(s.satellite.asked.clone()).ok();
        (s.satellite.feed, s.satellite.told, s.satellite.showing) = (Some(tx), told, showing);
    });
}

/// What the feed's thread keeps between requests.
struct Shelf {
    connection: Connection,
    told: Arc<AtomicU64>,
    showing: Arc<AtomicI64>,
    /// An hour's files, by where they were listed, when that was, and whether the hour was over.
    files: HashMap<String, (Instant, bool, Vec<Entry>)>,
    /// The times nowCOAST has of each of its pictures, and when it said so.
    listed: HashMap<Feed, (Instant, Vec<i64>)>,
    squares: Squares,
    /// When it last looked for the satellites' boxes.
    looked: Option<Instant>,
    /// In the order they came.
    held: Vec<Arc<Picture>>,
    /// Pictures that couldn't be had. They're tried again with the next listing.
    bad: Vec<(Origin, i64)>,
    /// When the satellites' files last couldn't be had.
    lost: Option<Instant>,
}

/// The pictures that could be fetched.
enum Listed {
    /// The largest window first.
    Files(Vec<Part>),
    /// Each of nowCOAST's that go together.
    NowCoast(Vec<Vec<i64>>),
}

/// A window, and the files of each of its sources. If it starts rough, those of its coarse sources too.
struct Part {
    window: Window,
    files: Vec<Vec<Entry>>,
    rough: Vec<Vec<Entry>>,
}

impl Part {
    /// The files from the scan at a time, one for each source, if they've all come.
    fn scan(&self, ms: i64, rough: bool) -> Option<Vec<&Entry>> {
        let first = nearest(self.window, self.files.first()?, ms)?;
        if rough { &self.rough } else { &self.files }.iter().map(|files| goes::alongside(files, first)).collect()
    }

    fn whole(&self, ms: i64) -> bool {
        self.scan(ms, false).is_some() && self.scan(ms, true).is_some()
    }
}

fn run(asks: &Receiver<Ask>, (told, showing): (Arc<AtomicU64>, Arc<AtomicI64>), publish: impl Fn(Update)) {
    let mut shelf = Shelf { connection: Connection::patient(), told, showing, files: HashMap::new(), listed: HashMap::new(), squares: Squares::default(), looked: None, held: Vec::new(), bad: Vec::new(), lost: None };
    let mut ask = Ask::Off;
    loop {
        let mut pause = POLL;
        if let Ask::Show(want) = &ask {
            match shelf.fetch(want) {
                Ok(done) => {
                    shelf.connection.worked();
                    publish(Update::Pictures(shelf.held.clone(), done.then(|| want.clone())));
                    if !done {
                        pause = Duration::ZERO;
                    } else if let Some(boxes) = shelf.look_for_boxes(want) {
                        publish(Update::Boxes(boxes));
                    }
                }
                // The box may have moved on. The satellite's usual pictures are still there.
                Err(error) if want.plan.is_of_a_storm() => {
                    eprintln!("satellite box: {error}");
                    shelf.looked = Some(Instant::now());
                    publish(Update::Boxes(Vec::new()));
                }
                Err(error) => {
                    eprintln!("satellite: {error}");
                    publish(Update::Offline);
                    pause = shelf.connection.failed();
                }
            }
        }
        match shelf.connection.wait(asks, pause) {
            Woke::Asked(asked) => {
                for next in asked {
                    if next == Ask::Again {
                        shelf.connection.reconnect();
                        shelf.look_again();
                    } else {
                        ask = next;
                    }
                }
            }
            Woke::Slept => shelf.look_again(),
            Woke::Due => {}
            Woke::Quit => return,
        }
        if ask == Ask::Off {
            shelf.held.clear();
            shelf.squares.clear();
            shelf.looked = None;
        }
    }
}

impl Shelf {
    /// Lists everything that may have changed afresh, and tries the satellites' files first.
    fn look_again(&mut self) {
        self.lost = None;
        self.listed.clear();
        self.files.retain(|_, listed| listed.1);
    }

    /// Finds where the satellites' boxes are now, if it's time to and one picture is on show.
    fn look_for_boxes(&mut self, want: &Want) -> Option<Vec<StormBox>> {
        if want.times.len() > 1 || self.looked.is_some_and(|at| at.elapsed() < BOXES_EVERY) {
            return None;
        }
        self.looked = Some(Instant::now());
        let birds: Vec<Bird> = Bird::ALL.into_iter().filter(|b| want.plan.windows.iter().any(|w| w.bird == *b)).collect();
        // Without them there are still the usual pictures.
        Some(goes::storm_boxes(&self.connection.client, &birds, now_ms()).unwrap_or_else(|error| {
            eprintln!("satellite boxes: {error}");
            Vec::new()
        }))
    }

    /// Fetches the next few pictures wanted, and says whether that's all of them. Until it is, those
    /// of the ground last on show stay to stand in.
    fn fetch(&mut self, want: &Want) -> Result<bool> {
        let resting = self.lost.is_some_and(|at| at.elapsed() < STAND_IN);
        if !want.plan.windows.is_empty() && !(resting && want.plan.frame.is_some()) {
            match self.fetch_from(Origin::Files, want) {
                Ok(done) => {
                    self.lost = None;
                    return Ok(done);
                }
                Err(error) if want.plan.frame.is_none() || want.plan.is_of_a_storm() => return Err(error),
                Err(error) => {
                    eprintln!("satellite files: {error}");
                    self.lost = Some(Instant::now());
                }
            }
        }
        let done = self.fetch_from(Origin::NowCoast, want);
        if done.is_err() {
            self.lost = None;
        }
        done
    }

    fn fetch_from(&mut self, origin: Origin, want: &Want) -> Result<bool> {
        let told = self.told.load(Ordering::Relaxed);
        let listed = self.list(origin, want)?;
        // Where one can't be had, the next nearest does.
        let good: Vec<i64> = listed.times().into_iter().filter(|&ms| !self.bad.contains(&(origin, ms))).collect();
        let most = if origin == Origin::Files { want.plan.most() } else { MOST };
        let needed = needed(&want.times, &good, most);
        if needed.is_empty() && origin == Origin::Files && want.plan.frame.is_some() {
            return Err("none from around this time".into());
        }
        tidy(&mut self.held, &want.plan, &needed);
        let has = |ms: i64, rough: bool| self.held.iter().any(|p| p.ms == ms && p.origin == origin && p.plan == want.plan && (rough || !p.rough));
        let missing: Vec<i64> = needed.iter().copied().filter(|&ms| !has(ms, false)).collect();
        // Every picture shows coarse before any is sharpened, unless there's one to stand in.
        let stands_in = |p: &Arc<Picture>, ms: i64| {
            let near = p.plan.kind == want.plan.kind && p.origin == origin && (p.ms - ms).abs() < 60_000;
            near && want.plan.windows.iter().all(|w| p.plan.windows.iter().any(|h| h.covers(*w)))
        };
        let rough: Vec<i64> = match origin == Origin::Files && want.plan.starts_rough(needed.len()) {
            true => missing.iter().copied().filter(|&ms| !has(ms, true) && !self.held.iter().any(|p| stands_in(p, ms))).collect(),
            false => Vec::new(),
        };
        let (mut todo, rough) = if rough.is_empty() { (missing, false) } else { (rough, true) };
        let showing = self.showing.load(Ordering::Relaxed);
        todo.sort_by_key(|ms| ms.abs_diff(showing));
        // The first goes alone, so that it shows at once. The files' squares come a few at a time.
        let alone = origin == Origin::Files || todo.len() == needed.len();
        let batch = &todo[..todo.len().min(if alone { 1 } else { WORKERS })];
        let wanted = || self.told.load(Ordering::Relaxed) == told;
        let pictures = match &batch {
            [ms] => vec![self.picture(&listed, &want.plan, *ms, rough, &wanted)],
            _ => parallel(batch, |&ms| self.picture(&listed, &want.plan, ms, rough, &wanted)),
        };
        let mut lost = None;
        for (&ms, picture) in batch.iter().zip(pictures) {
            match picture {
                Ok(Some(picture)) => {
                    // In place of the rough one.
                    self.held.retain(|p| (p.ms, p.origin, &p.plan) != (ms, origin, &want.plan));
                    self.held.push(Arc::new(picture));
                }
                Ok(None) => return Ok(false),
                Err(error) => {
                    eprintln!("satellite picture: {error}");
                    self.bad.push((origin, ms));
                    lost = Some(error);
                }
            }
        }
        let none = !self.held.iter().any(|p| p.plan == want.plan && p.origin == origin);
        let bad = self.bad.iter().filter(|b| b.0 == origin).count();
        if let Some(error) = lost {
            if want.plan.is_of_a_storm() {
                return Err(error);
            }
            // Is the network still there?
            self.files.retain(|_, listed| listed.1);
            self.listed.clear();
            let bads = std::mem::take(&mut self.bad);
            self.list(origin, want)?;
            self.bad = bads;
            return if none && bad >= MOST_BAD { Err(error) } else { Ok(false) };
        }
        if none && bad > 0 {
            return Err("no picture from around this time could be had".into());
        }
        let done = !rough && batch.len() == todo.len();
        if done {
            self.held.retain(|p| p.plan == want.plan && p.origin == origin);
        }
        Ok(done)
    }

    fn list(&mut self, origin: Origin, want: &Want) -> Result<Listed> {
        let kind = want.plan.kind;
        if origin == Origin::NowCoast {
            let mut all = Vec::new();
            for &feed in nowcoast::feeds(kind) {
                if self.listed.get(&feed).is_none_or(|(at, _)| at.elapsed() >= POLL) {
                    let times = nowcoast::list(&self.connection.client, feed)?;
                    self.listed.insert(feed, (Instant::now(), times));
                    self.bad.retain(|b| b.0 != origin);
                }
                all.push(self.listed[&feed].1.clone());
            }
            return Ok(Listed::NowCoast(all));
        }
        let now = now_ms();
        let first = want.times.first().map_or(now, |&ms| ms.min(now)) - EARLIER_MS;
        let last = want.times.last().map_or(now, |&ms| (ms + LATER_MS).min(now));
        let mut windows = want.plan.windows.clone();
        windows.sort_by_key(|w| std::cmp::Reverse(w.cols * w.rows));
        let rough = want.plan.starts_rough(want.times.len());
        let mut parts = Vec::new();
        for window in windows {
            let urls = |grain: usize| goes::sources(kind, grain).into_iter().map(|source| hours(first, last).map(|hour| Ok((hour, goes::listing(window, source, hour)?))).collect()).collect::<Result<Vec<Vec<_>>>>();
            parts.push((window, urls(window.grain)?, if rough { urls(goes::COARSE)? } else { Vec::new() }));
        }
        self.refresh(parts.iter().flat_map(|(_, files, rough)| files.iter().chain(rough)).flatten())?;
        let read = |sources: Vec<Vec<(i64, String)>>| sources.iter().map(|urls| urls.iter().filter_map(|(_, url)| self.files.get(url)).flat_map(|f| f.2.iter().cloned()).collect()).collect();
        Ok(Listed::Files(parts.into_iter().map(|(window, files, rough)| Part { window, files: read(files), rough: read(rough) }).collect()))
    }

    /// Lists the files of some hours again, where there may be new ones.
    fn refresh<'a>(&mut self, hours: impl Iterator<Item = &'a (i64, String)>) -> Result<()> {
        /// An hour's last file may take this long to come.
        const LATE_MS: i64 = 20 * 60_000;
        const MOST_KEPT: usize = 128;
        const AT_ONCE: usize = 6;
        let stale: BTreeSet<&(i64, String)> = hours.filter(|(_, url)| self.files.get(url).is_none_or(|(at, over, _)| !over && at.elapsed() >= POLL)).collect();
        if stale.is_empty() {
            return Ok(());
        }
        if self.files.len() + stale.len() > MOST_KEPT {
            self.files.retain(|_, listed| !listed.1);
        }
        let stale: Vec<_> = stale.into_iter().collect();
        for some in stale.chunks(AT_ONCE) {
            let lists = parallel(some, |(_, url)| goes::entries(&String::from_utf8(self.connection.client.answer(url, MOST_LISTING_BYTES)?.1)?));
            for ((hour, url), list) in some.iter().zip(lists) {
                self.files.insert(url.clone(), (Instant::now(), now_ms() > hour + HOUR_MS + LATE_MS, list?));
            }
        }
        self.bad.retain(|b| b.0 != Origin::Files);
        Ok(())
    }

    fn picture(&self, listed: &Listed, plan: &Plan, ms: i64, rough: bool, wanted: &(impl Fn() -> bool + Sync)) -> Result<Option<Picture>> {
        let mut sheets = Vec::new();
        let origin = match listed {
            Listed::NowCoast(times) => {
                let frame = plan.frame.ok_or("nowCOAST doesn't cover this")?;
                for (&feed, times) in nowcoast::feeds(plan.kind).iter().zip(times) {
                    // Those that go together are taken a few minutes apart at most.
                    let near = times.iter().copied().min_by_key(|t| (t - ms).abs()).filter(|t| (t - ms).abs() <= LATER_MS).ok_or("a part of the picture is missing")?;
                    sheets.push(nowcoast::fetch(&self.connection.client, frame, feed, near, sheets.is_empty())?);
                }
                Origin::NowCoast
            }
            Listed::Files(parts) => {
                for window in &plan.windows {
                    let Some(scan) = parts.iter().find(|p| p.window == *window).and_then(|p| p.scan(ms, rough)) else { continue };
                    let window = if rough { window.at_grain(goes::COARSE) } else { *window };
                    let Some(more) = goes::fetch(&self.connection.client, &scan, window, plan.kind, &self.squares, wanted)? else { return Ok(None) };
                    sheets.extend(more);
                }
                Origin::Files
            }
        };
        Ok(Some(Picture { ms, plan: plan.clone(), origin, rough, sheets }))
    }
}

const HOUR_MS: i64 = 3_600_000;

/// When each hour began that files from one time to another may be listed under.
fn hours(first_ms: i64, last_ms: i64) -> impl Iterator<Item = i64> {
    const MOST_HOURS: i64 = 4;
    let last = last_ms.div_euclid(HOUR_MS);
    (first_ms.div_euclid(HOUR_MS).max(last - MOST_HOURS + 1)..=last).map(|hour| hour * HOUR_MS)
}

/// A window's file from the scan at a time.
fn nearest(window: Window, files: &[Entry], ms: i64) -> Option<&Entry> {
    files.iter().min_by_key(|e| (e.ms(window) - ms).abs()).filter(|e| (e.ms(window) - ms).abs() < TOGETHER_MS)
}

impl Listed {
    /// When the pictures were taken, oldest first. One that another satellite's part is still to come
    /// for isn't there yet.
    fn times(&self) -> Vec<i64> {
        match self {
            Listed::NowCoast(times) => {
                let Some((first, others)) = times.split_first() else { return Vec::new() };
                let near = |ms: i64| others.iter().all(|times| times.iter().any(|t| (t - ms).abs() <= LATER_MS));
                first.iter().copied().filter(|&ms| near(ms)).collect()
            }
            Listed::Files(parts) => {
                let Some((part, others)) = parts.split_first() else { return Vec::new() };
                let stopped = |p: &Part, ms: i64| p.files[0].last().is_none_or(|newest| newest.ms(p.window) < ms - STOPPED_MS);
                let whole = |ms: &i64| part.whole(*ms) && others.iter().all(|p| p.whole(*ms) || stopped(p, *ms));
                part.files[0].iter().map(|e| e.ms(part.window)).filter(whole).collect()
            }
        }
    }
}

/// Lets go of pictures that aren't needed once there are more than an hour's, and of any made for
/// another view but the last before this, so that a view that keeps moving can't pile them up.
fn tidy(held: &mut Vec<Arc<Picture>>, plan: &Plan, needed: &[i64]) {
    let last = held.iter().rev().map(|p| &p.plan).find(|p| *p != plan).cloned();
    held.retain(|p| p.plan == *plan || Some(&p.plan) == last.as_ref());
    let mut spare = held.iter().filter(|p| p.plan == *plan).count().saturating_sub(MOST);
    held.retain(|p| {
        let drop = spare > 0 && p.plan == *plan && !needed.contains(&p.ms);
        spare -= drop as usize;
        !drop
    });
}

/// Made-up clouds around the radar, 12 minutes behind a made-up scan, for a snapshot.
pub fn example(s: &mut State) {
    example_of(s, Kind::Infrared, false);
}

/// The same of any kind, with the sun down over half the view if it's `dusk`.
pub fn example_of(s: &mut State, kind: Kind, dusk: bool) {
    use crate::rotation::{Spot, example};
    let now = now_ms();
    s.show_example(example(Spot { ground_m: 62_000.0, bearing: 228.0 }, now), Camera { center: s.site.at, zoom: 15.6 });
    (s.layers.satellite, s.layers.clouds, s.staged) = (true, kind, true);
    let Some(frame) = Frame::around(s.camera, s.size, Kind::Infrared) else { return };
    let hash = |x: i32, y: i32| (((x as f32 * 12.9898 + y as f32 * 78.233).sin() * 43758.547).fract()).abs();
    let ease = |t: f32| t * t * (3.0 - 2.0 * t);
    let noise = |x: f32, y: f32| {
        let (i, j, fx, fy) = (x.floor() as i32, y.floor() as i32, ease(x.fract()), ease(y.fract()));
        let along = |j: i32| hash(i, j) * (1.0 - fx) + hash(i + 1, j) * fx;
        along(j) * (1.0 - fy) + along(j + 1) * fy
    };
    let cloudy = |i: usize| {
        let (x, y) = ((i % frame.cols) as f32, (i / frame.cols) as f32);
        let night = dusk && x > frame.cols as f32 * 0.55 + y * 0.2;
        // Stretched along the wind, with a clear slot across the middle.
        let (along, across) = ((x + y * 0.5) / 170.0, (y * 1.0 - x * 0.35 + 400.0) / 70.0);
        let puffs = (0..4).map(|o| noise(along * (1 << o) as f32, across * (1 << o) as f32) / (2 << o) as f32).sum::<f32>();
        (((puffs - 0.36) * 2.4).clamp(0.0, 1.0), night)
    };
    let clouds: Vec<(f32, bool)> = (0..frame.cols * frame.rows).map(cloudy).collect();
    let deep = |scale: Scale, clear: f32, colder: f32| Codes::Deep(clouds.iter().map(|(cloud, _)| scale.code(clear - colder * cloud)).collect());
    let main = match kind {
        Kind::Infrared => deep(Scale::Tops, 10.0, 88.0),
        Kind::WaterVapor => deep(Scale::Vapor, -4.0, 62.0),
        _ => Codes::Bytes(clouds.iter().map(|(cloud, night)| if *night { DARK as u8 } else { Scale::Light.code(0.06 + 0.8 * cloud) as u8 }).collect()),
    };
    let sheet = |layer, codes| Sheet::new(layer, Ground::Map(frame), codes);
    let mut sheets = vec![sheet(Layer::Main, main)];
    if kind == Kind::TrueColor {
        // Brown ground, and white cloud.
        sheets.push(sheet(Layer::Tint, Codes::Pairs(clouds.iter().map(|(cloud, _)| [118 + (cloud * 10.0) as u8, 98 + (cloud * 30.0) as u8]).collect())));
    }
    if kind.has_night() {
        sheets.push(sheet(Layer::Tops, deep(Scale::Tops, 10.0, 88.0)));
    }
    let plan = Plan { kind, windows: Vec::new(), frame: Some(frame) };
    s.satellite.pictures = vec![Arc::new(Picture { ms: s.clouds_ms() - 12 * 60_000, plan, origin: Origin::Files, rough: false, sheets })];
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{NetworkKind, NetworkStatus, Tx};

    const SIZE: [f32; 2] = [1280.0, 820.0];
    const MINUTE: i64 = 60_000;

    fn over(lat: f64, lon: f64, zoom: f64) -> Camera {
        Camera { center: Point::from_lat_lon(lat, lon), zoom }
    }

    fn norman() -> Camera {
        over(35.3, -97.3, 16.0)
    }

    fn plan(camera: Camera) -> Plan {
        Plan::around(camera, SIZE, Kind::Infrared, false, &[]).unwrap()
    }

    /// The same code everywhere the satellites' part of a plan reaches.
    fn filled(minute: i64, plan: &Plan, code: u16) -> Arc<Picture> {
        let sheet = |w: &Window| Sheet::new(Layer::Main, Ground::Sky(*w), Codes::Deep(vec![code; w.cols * w.rows]));
        Arc::new(Picture { ms: minute * MINUTE, plan: plan.clone(), origin: Origin::Files, rough: false, sheets: plan.windows.iter().map(sheet).collect() })
    }

    fn picture(minute: i64, plan: &Plan) -> Arc<Picture> {
        filled(minute, plan, 100)
    }

    fn pick(pictures: &[Arc<Picture>], minute: i64, camera: Camera, plan: Option<&Plan>) -> Option<i64> {
        choose(pictures, Kind::Infrared, minute * MINUTE, Area::of(camera, SIZE), plan).map(|p| p.ms / MINUTE)
    }

    #[test]
    fn the_nearest_picture_shows_and_never_one_from_well_after_the_scan() {
        let plan = plan(norman());
        let pictures: Vec<_> = [100, 105, 110].map(|m| picture(m, &plan)).into();
        let at = |minute: i64| pick(&pictures, minute, norman(), Some(&plan));
        assert_eq!(at(104), Some(105));
        assert_eq!(at(122), Some(110), "the satellite runs behind the radar");
        assert_eq!(at(130), Some(110));
        assert_eq!(at(131), None, "too old to stand for now");
        assert_eq!(at(95), Some(100));
        assert_eq!(at(94), None, "now must not show over then");
        assert!(choose(&pictures, Kind::Visible, 105 * MINUTE, Area::of(norman(), SIZE), None).is_none(), "one kind must not pass for another");
    }

    #[test]
    fn a_picture_made_for_the_view_comes_before_a_nearer_one_that_was_not() {
        let (here, beside) = (plan(norman()), plan(over(35.3, -91.0, 16.0)));
        let pictures = [picture(100, &here), picture(105, &beside)];
        assert_eq!(pick(&pictures, 105, norman(), Some(&here)), Some(100));
        assert_eq!(pick(&pictures[1..], 105, norman(), Some(&here)), Some(105), "part of the view is better than none");
        assert_eq!(pick(&pictures, 105, over(45.0, -120.0, 16.0), None), None);
    }

    #[test]
    fn a_loop_needs_each_picture_once_and_none_for_scans_without_one() {
        let listed = [0, 5, 10, 15, 20].map(|m| m * MINUTE);
        assert_eq!(needed(&[4, 6, 11, 28, 90].map(|m| m * MINUTE), &listed, MOST), [20, 10, 5].map(|m| m * MINUTE));
        assert_eq!(needed(&[], &listed, MOST), [20 * MINUTE], "with no scan the newest will do");
        assert!(needed(&[MINUTE], &[], MOST).is_empty());
        let (many, scans): (Vec<i64>, Vec<i64>) = ((0..500).collect(), (0..500).collect());
        assert_eq!(needed(&scans, &many, MOST).len(), MOST);
        // An hour that's too much is thinned out, and the next scan asks for only one more.
        let hour = |from: i64| (from..from + 13).map(|i| i * 5 * MINUTE).collect::<Vec<_>>();
        let all: Vec<i64> = (0..30).map(|i| i * 5 * MINUTE).collect();
        let [few, next] = [2, 3].map(|from| needed(&hour(from), &all[..from as usize + 13], 8));
        assert!(few.len() <= 8 && few[0] == 14 * 5 * MINUTE && next.iter().filter(|ms| !few.contains(ms)).count() == 1, "{few:?} {next:?}");
        assert!(hour(2).iter().all(|&ms| few.iter().any(|&p| fits(p, ms))), "every scan still has one");
        assert!(needed(&hour(2), &all, 5).len() <= 5);
    }

    #[test]
    fn only_the_view_before_this_one_is_kept_while_another_loads() {
        let plans = [-97.0, -90.0, -84.0].map(|lon| plan(over(35.3, lon, 16.0)));
        let mut held: Vec<_> = plans.iter().flat_map(|p| (0..3).map(|m| filled(m, p, 9))).collect();
        let next = plan(over(40.0, -80.0, 16.0));
        tidy(&mut held, &next, &[]);
        assert!(held.len() == 3 && held.iter().all(|p| p.plan == plans[2]));
        let mut held: Vec<_> = (0..40).map(|m| Arc::new(Picture { ms: m * MINUTE, plan: next.clone(), origin: Origin::Files, rough: false, sheets: Vec::new() })).collect();
        tidy(&mut held, &next, &[0, MINUTE]);
        assert!(held.len() == MOST && held[1].ms == MINUTE, "what's needed stays, however old");
    }

    #[test]
    fn a_picture_waits_for_both_satellites_unless_one_has_stopped() {
        let window = |bird| Window { bird, sector: Sector::States, grain: goes::COARSE, col: 0, row: 0, cols: 250, rows: 250 };
        let files = |minutes: &[i64]| minutes.iter().map(|m| Entry { key: String::new(), start_ms: m * MINUTE, end_ms: m * MINUTE }).collect::<Vec<_>>();
        let times = |west: &[i64]| {
            let part = |bird, minutes: &[i64]| Part { window: window(bird), files: vec![files(minutes)], rough: Vec::new() };
            let listed = Listed::Files(vec![part(Bird::East, &[0, 5, 10, 15, 20]), part(Bird::West, west)]);
            listed.times().iter().map(|ms| ms / MINUTE).collect::<Vec<_>>()
        };
        assert_eq!(times(&[0, 5, 10, 15, 20]), [0, 5, 10, 15, 20]);
        assert_eq!(times(&[0, 5, 10, 15]), [0, 5, 10, 15], "the west's newest is on its way");
        assert_eq!(times(&[0, 5]), [0, 5, 20], "the west has stopped");
        assert_eq!(times(&[]), [0, 5, 10, 15, 20]);
        let picked = nearest(window(Bird::West), &files(&[0, 5]), 6 * MINUTE).unwrap().start_ms;
        assert_eq!(picked, 5 * MINUTE);
        assert!(nearest(window(Bird::West), &files(&[0, 5]), 12 * MINUTE).is_none(), "halves of a picture are from the same scan");
    }

    /// Over a radar with a scan at minute 100, the layer on and the map still.
    fn watching() -> State {
        let mut s = State::new();
        (s.size, s.camera, s.now) = (SIZE, norman(), 10.0);
        let mut scan = crate::rotation::example(crate::rotation::Spot { ground_m: 62_000.0, bearing: 228.0 }, 100 * MINUTE);
        scan.start_ms = 100 * MINUTE;
        s.show_example(scan, norman());
        s.product = crate::Product::Velocity;
        assert_eq!(s.shown_ms(), Some(100 * MINUTE));
        s.toggle_satellite();
        s
    }

    fn wanted(s: &State) -> Option<Want> {
        if let Ask::Show(want) = &s.satellite.asked { Some(want.clone()) } else { None }
    }

    #[test]
    fn nothing_is_asked_for_while_the_map_moves() {
        let mut s = watching();
        let first = wanted(&s).unwrap();
        s.camera = over(40.0, -80.0, 16.0);
        s.steer_satellite();
        s.now += 0.2;
        s.steer_satellite();
        assert_eq!(wanted(&s).unwrap().plan, first.plan);
        s.now += 0.3;
        s.steer_satellite();
        assert_ne!(wanted(&s).unwrap().plan, first.plan);
    }

    #[test]
    fn a_small_move_keeps_the_plan() {
        let made = plan(norman());
        let mut moved = norman();
        moved.pan(100.0, -60.0);
        moved.zoom += 0.1;
        assert!(made.serves(norman(), SIZE, Kind::Infrared, false, &[]) && made.serves(moved, SIZE, Kind::Infrared, false, &[]));
        assert!(!made.serves(norman(), SIZE, Kind::WaterVapor, false, &[]));
        assert!(!made.serves(over(35.3, -85.0, 16.0), SIZE, Kind::Infrared, false, &[]));
    }

    #[test]
    fn the_next_kind_comes_round_and_turns_the_layer_on() {
        let mut s = watching();
        s.toggle_satellite();
        s.next_clouds();
        assert_eq!((s.layers.satellite, s.layers.clouds), (true, Kind::Infrared), "the last one comes back first");
        for kind in [Kind::WaterVapor, Kind::StormTops, Kind::TrueColor, Kind::Visible, Kind::Infrared] {
            s.next_clouds();
            assert_eq!((s.layers.clouds, wanted(&s).unwrap().plan.kind), (kind, kind));
        }
        let told = s.satellite.told.load(Ordering::Relaxed);
        s.show_clouds(Kind::Infrared);
        assert_eq!(s.satellite.told.load(Ordering::Relaxed), told, "nothing new was asked for");
        s.show_clouds(Kind::Visible);
        assert!(s.satellite.told.load(Ordering::Relaxed) > told, "so the feed drops what it was fetching");
    }

    #[test]
    fn the_feed_rests_when_the_layer_is_off_or_the_network_is_gone() {
        let mut s = watching();
        assert!(wanted(&s).is_some());
        s.on_network(NetworkStatus::OFFLINE, &mut Tx::default());
        s.steer_satellite();
        assert_eq!((&s.satellite.asked, s.satellite_status()), (&Ask::Paused, Some(Status::Offline)));
        s.on_network(NetworkStatus::online_with(NetworkKind::Wifi), &mut Tx::default());
        s.steer_satellite();
        assert!(wanted(&s).is_some());
        s.toggle_satellite();
        assert_eq!((&s.satellite.asked, s.satellite_status()), (&Ask::Off, None));
        s.hear_satellite(Update::Pictures(vec![picture(100, &plan(norman()))], None));
        assert!(s.satellite.pictures.is_empty(), "one on its way when the layer went off");
    }

    #[test]
    fn clouds_say_how_old_they_are_and_why_there_are_none() {
        let mut s = watching();
        let want = wanted(&s).unwrap();
        assert_eq!(s.satellite_status(), Some(Status::Loading));
        s.hear_satellite(Update::Offline);
        assert_eq!(s.satellite_status(), Some(Status::Failing));
        for (minute, behind_ms) in [(98, None), (88, Some(12 * MINUTE))] {
            s.hear_satellite(Update::Pictures(vec![picture(minute, &want.plan)], Some(want.clone())));
            let shown = Status::Shown { ms: minute * MINUTE, behind_ms, partial: false, dark: Dark::None, origin: Origin::Files };
            assert_eq!(s.satellite_status(), Some(shown));
        }
        s.hear_satellite(Update::Pictures(vec![picture(70, &want.plan)], Some(want.clone())));
        assert_eq!((s.satellite_status(), s.clouds().is_none()), (Some(Status::NoneThen), true));
        s.camera = over(75.0, 60.0, 16.0);
        assert_eq!(s.satellite_status(), Some(Status::Beyond));
    }

    #[test]
    fn a_view_the_picture_only_partly_fills_is_said_to_be_partial() {
        let mut s = watching();
        let plan = plan(norman());
        s.hear_satellite(Update::Pictures(vec![picture(98, &plan)], None));
        s.camera = over(35.3, -88.0, 16.0);
        assert!(matches!(s.satellite_status(), Some(Status::Shown { partial: true, .. })));
    }

    #[test]
    fn night_is_said_to_be_night() {
        let mut s = watching();
        s.show_clouds(Kind::Visible);
        let plan = wanted(&s).unwrap().plan;
        let dark = |s: &State| if let Some(Status::Shown { dark, partial, .. }) = s.satellite_status() { Some((dark, partial)) } else { None };
        s.hear_satellite(Update::Pictures(vec![filled(98, &plan, DARK)], None));
        assert_eq!(dark(&s), Some((Dark::All, false)));
        let mut half = Arc::into_inner(filled(98, &plan, DARK)).unwrap();
        for sheet in &mut half.sheets {
            let cols = sheet.ground.size()[0];
            let Codes::Deep(codes) = &mut sheet.codes else { panic!("as filled") };
            codes.iter_mut().enumerate().filter(|(i, _)| i % cols < cols / 2).for_each(|(_, c)| *c = 90);
        }
        s.hear_satellite(Update::Pictures(vec![Arc::new(half)], None));
        assert_eq!(dark(&s), Some((Dark::Some, false)));
    }
    #[test]
    fn a_picture_waits_for_every_channel_it_is_made_from() {
        let window = Window { bird: Bird::East, sector: Sector::States, grain: 1, col: 0, row: 0, cols: 250, rows: 250 };
        let files = |minutes: &[i64]| minutes.iter().map(|m| Entry { key: String::new(), start_ms: m * MINUTE, end_ms: m * MINUTE }).collect::<Vec<_>>();
        let times = |red: &[i64], blue: &[i64]| Listed::Files(vec![Part { window, files: vec![files(red), files(blue)], rough: Vec::new() }]).times().len();
        assert_eq!(times(&[0, 5, 10], &[0, 5, 10]), 3);
        assert_eq!(times(&[0, 5, 10], &[0, 5]), 2, "the newest blue is on its way");
        assert_eq!(times(&[0, 5, 10], &[]), 0);
    }

    #[test]
    fn a_rough_picture_shows_but_is_not_the_last_word() {
        let mut s = watching();
        s.satellite.boxes = Some(Vec::new());
        s.show_clouds(Kind::Visible);
        let plan = wanted(&s).unwrap().plan;
        let mut rough = Arc::into_inner(filled(98, &plan, 90)).unwrap();
        rough.rough = true;
        s.hear_satellite(Update::Pictures(vec![Arc::new(rough)], None));
        assert!(matches!(s.satellite_status(), Some(Status::Shown { .. })) && !s.satellite_settled());
        s.hear_satellite(Update::Pictures(vec![filled(98, &plan, 90)], None));
        assert!(s.satellite_settled());
        assert!(plan.starts_rough(13), "an hour's worth");
        assert!(!self::plan(norman()).starts_rough(13), "infrared has no finer pixels to wait for");
    }

    #[test]
    fn a_box_over_the_view_is_used_once_found_and_let_go_when_it_moves() {
        let mut s = watching();
        s.satellite.pictures = vec![picture(98, &wanted(&s).unwrap().plan)];
        assert!(!s.satellite_settled(), "there may be a fresher one");
        s.camera = over(35.3, -97.3, 18.0);
        s.now += 1.0;
        s.steer_satellite();
        s.now += 1.0;
        s.steer_satellite();
        // However lately the map moved.
        s.camera = over(35.3, -97.2, 18.0);
        s.steer_satellite();
        // A box around Norman, from where GOES-East sees it.
        let [x, y] = Bird::East.sees(norman().center).unwrap();
        let at = [(x + 0.151_872) / 14e-6 - 1000.0, (0.151_872 - y) / 14e-6 - 1000.0].map(|v| v as u16);
        s.hear_satellite(Update::Boxes(vec![StormBox { bird: Bird::East, number: 1, at }]));
        assert!(wanted(&s).unwrap().plan.is_of_a_storm());
        s.hear_satellite(Update::Boxes(Vec::new()));
        assert!(!wanted(&s).unwrap().plan.is_of_a_storm());
        s.toggle_satellite();
        assert_eq!(s.satellite.boxes, None, "they're looked for again next time");
    }

    #[test]
    fn by_night_infrared_fills_in_for_the_kinds_that_have_it() {
        let mut s = watching();
        s.show_clouds(Kind::TrueColor);
        let plan = wanted(&s).unwrap().plan;
        let mut night = Arc::into_inner(filled(98, &plan, DARK)).unwrap();
        let tops: Vec<Sheet> = plan.windows.iter().map(|w| w.at_grain(goes::COARSE)).map(|w| Sheet::new(Layer::Tops, Ground::Sky(w), Codes::Deep(vec![900; w.cols * w.rows]))).collect();
        night.sheets.extend(tops);
        s.hear_satellite(Update::Pictures(vec![Arc::new(night)], None));
        assert!(matches!(s.satellite_status(), Some(Status::Shown { dark: Dark::All, partial: false, .. })));
        s.hear_satellite(Update::Pictures(vec![filled(98, &plan, DARK)], None));
        assert!(matches!(s.satellite_status(), Some(Status::Shown { partial: true, .. })), "without infrared there's nothing to show");
    }

    #[test]
    fn half_the_size_keeps_the_mean_and_leaves_gaps_out_of_it() {
        let codes = Codes::Deep(vec![10, 20, NO_DATA, DARK, 30, 40, NO_DATA, NO_DATA, NO_DATA, 9, 7, 7, 9, 9, 7, 8]);
        assert_eq!(codes.halved(4, 4), Codes::Deep(vec![25, DARK, 9, 7]));
        assert_eq!(Codes::Bytes(vec![4]).halved(1, 1), Codes::Bytes(vec![4]));
        assert_eq!(Codes::Pairs(vec![[2, 10], [4, 20]]).halved(2, 1), Codes::Pairs(vec![[3, 15]]));
    }
}
