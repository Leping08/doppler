//! Satellite clouds, under the radar: infrared, water vapor or visible.
//!
//! The pictures come from the GOES satellites' own files, which NOAA puts in public buckets about
//! three minutes after a scan begins, every five minutes. Only the squares in view are fetched. When
//! the files can't be had, NOAA's nowCOAST stands in with coarser pictures.

pub mod goes;
mod hdf5;
pub mod kind;
pub mod nowcoast;
mod sunlight;

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rune::AppHandle;

use crate::State;
use crate::feed::parallel;
use crate::geo::{Camera, Point};
use crate::net::{Client, Result};
use crate::recovery::{Watch, Woke, now_ms, retry_after, wait};

use goes::{Entry, Window};
use kind::{DARK, Kind, NO_DATA};
use nowcoast::{COVERAGE, Frame};

const POLL: Duration = Duration::from_secs(60);
const WORKERS: usize = 3;
/// Pictures in a row that can't be had before waiting a while.
const MOST_BAD: usize = 3;
/// The most pictures wanted at once. An hour has 13.
const MOST: usize = 16;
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

/// One satellite's part of a picture, or the whole of one from nowCOAST.
pub struct Sheet {
    pub ground: Ground,
    /// The file it's from, if it's a satellite's own.
    file: String,
    /// A code for each pixel. See [`Kind`].
    pub codes: Vec<u8>,
}

impl Sheet {
    /// The code at a place, if there's data for it.
    fn at(&self, p: Point) -> Option<u8> {
        let [x, y] = match self.ground {
            Ground::Sky(window) => window.cell(p)?,
            Ground::Map(frame) => frame.cell(p),
        };
        let [cols, rows] = self.ground.size();
        let inside = (0.0..cols as f64).contains(&x) && (0.0..rows as f64).contains(&y);
        inside.then(|| self.codes[y as usize * cols + x as usize]).filter(|&code| code != NO_DATA)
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
    fn around(camera: Camera, size: [f32; 2], kind: Kind, looping: bool) -> Option<Self> {
        let (windows, frame) = (goes::windows(Area::of(camera, size), kind, looping), Frame::around(camera, size, kind));
        (!windows.is_empty() || frame.is_some()).then_some(Self { kind, windows, frame })
    }

    /// Whether it still does for a view, or another should be made.
    fn serves(&self, camera: Camera, size: [f32; 2], kind: Kind, looping: bool) -> bool {
        self.kind == kind
            && self.frame.is_none_or(|f| f.serves(camera, size, kind))
            && self.frame.is_some() == Area::of(camera, size).meet(*COVERAGE).is_some()
            && goes::serve(&self.windows, Area::of(camera, size), kind, looping)
    }
}

pub struct Picture {
    /// When it was taken, in Unix milliseconds.
    pub ms: i64,
    pub plan: Plan,
    pub origin: Origin,
    /// From GOES-East, then GOES-West, if both see the view.
    pub sheets: Vec<Sheet>,
}

impl Picture {
    /// The code at a place, or [`NO_DATA`].
    pub fn at(&self, p: Point) -> u8 {
        self.sheets.iter().find_map(|s| s.at(p)).unwrap_or(NO_DATA)
    }

    /// The shares of a view it has no data for, and where it was too dark for any.
    fn gaps(&self, view: Area) -> [f32; 2] {
        const ACROSS: usize = 16;
        let count = view.sample(ACROSS).fold([0, 0], |[none, dark], p| {
            let code = self.at(p);
            [none + (code == NO_DATA) as usize, dark + (code == DARK) as usize]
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
    /// What the feed was last told.
    asked: Ask,
    feed: Option<Sender<Ask>>,
    /// Counts what the feed has been told, so that it can drop a picture no one wants any more.
    told: Arc<AtomicU64>,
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

/// The listed pictures that some scans need, newest first.
fn needed(scans: &[i64], listed: &[i64]) -> Vec<i64> {
    let nearest = |ms: &i64| listed.iter().copied().filter(|&p| fits(p, *ms)).min_by_key(|p| (p - ms).abs());
    let mut needed: Vec<i64> = if scans.is_empty() { listed.last().copied().into_iter().collect() } else { scans.iter().filter_map(nearest).collect() };
    needed.sort_unstable_by(|a, b| b.cmp(a));
    needed.dedup();
    needed.truncate(MOST);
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
    pub fn cloud_at_pointer(&self) -> Option<u8> {
        let at = self.camera.unproject(self.pointer?, self.size);
        Some(self.clouds()?.at(at)).filter(|&code| code != NO_DATA)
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
        let current = self.staged || self.clouds().is_none_or(|p| self.satellite_plan() == Some(&p.plan));
        current && !matches!(self.satellite_status(), Some(Status::Loading | Status::Failing))
    }

    /// Tells the feed what the view needs now, if that has changed. Cheap enough to call every frame.
    pub fn steer_satellite(&mut self) {
        // Made-up clouds stand in for the feed's.
        if self.staged {
            return;
        }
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
        let had = match &self.satellite.asked {
            Ask::Show(want) if want.plan.kind == kind => Some(&want.plan),
            _ => None,
        };
        let plan = had.filter(|p| !settled || self.satellite.served == Some(need) || p.serves(camera, size, kind, looping)).cloned();
        let Some(plan) = plan.or_else(|| Plan::around(camera, size, kind, looping)) else { return Ask::Paused };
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
            Update::Offline => self.satellite.failing = true,
        }
    }
}

pub fn start(app: &AppHandle<State>) {
    let (tx, rx) = mpsc::channel();
    let told = Arc::new(AtomicU64::new(0));
    let heard = app.clone();
    let publish = move |update| heard.update(move |s, _| s.hear_satellite(update));
    let count = told.clone();
    std::thread::Builder::new().name("satellite".into()).spawn(move || run(&rx, count, publish)).expect("spawn the satellite thread");
    app.update(move |s, _| {
        tx.send(s.satellite.asked.clone()).ok();
        (s.satellite.feed, s.satellite.told) = (Some(tx), told);
    });
}

/// What the feed's thread keeps between requests.
struct Shelf {
    client: Client,
    told: Arc<AtomicU64>,
    /// An hour's files, by where they were listed, when that was, and whether the hour was over.
    files: HashMap<String, (Instant, bool, Vec<Entry>)>,
    /// The times nowCOAST has, and when it said so.
    listed: Option<(Kind, Instant, Vec<i64>)>,
    /// In the order they came.
    held: Vec<Arc<Picture>>,
    /// Pictures that couldn't be had. They're tried again with the next listing.
    bad: Vec<(Origin, i64)>,
    /// When the satellites' files last couldn't be had.
    lost: Option<Instant>,
}

/// The pictures that could be fetched.
enum Listed {
    /// Each window's files, the largest window's first.
    Files(Vec<(Window, Vec<Entry>)>),
    NowCoast(Vec<i64>),
}

fn run(asks: &Receiver<Ask>, told: Arc<AtomicU64>, publish: impl Fn(Update)) {
    let mut shelf = Shelf { client: Client::patient(), told, files: HashMap::new(), listed: None, held: Vec::new(), bad: Vec::new(), lost: None };
    let (mut watch, mut failures, mut ask) = (Watch::new(), 0, Ask::Off);
    loop {
        let mut pause = POLL;
        if let Ask::Show(want) = &ask {
            match shelf.fetch(want) {
                Ok(done) => {
                    failures = 0;
                    publish(Update::Pictures(shelf.held.clone(), done.then(|| want.clone())));
                    if !done {
                        pause = Duration::ZERO;
                    }
                }
                Err(error) => {
                    eprintln!("satellite: {error}");
                    publish(Update::Offline);
                    failures += 1;
                    pause = retry_after(failures);
                }
            }
        }
        match wait(asks, &mut watch, pause) {
            Woke::Asked(first) => {
                for next in std::iter::once(first).chain(asks.try_iter()) {
                    if next == Ask::Again { shelf.reconnect() } else { ask = next }
                }
                failures = 0;
            }
            // Connections opened before the sleep are dead, but would look young.
            Woke::Slept => shelf.reconnect(),
            Woke::Due => {}
            Woke::Quit => return,
        }
        if ask == Ask::Off {
            shelf.held.clear();
        }
    }
}

impl Shelf {
    fn reconnect(&mut self) {
        (self.client, self.listed, self.lost) = (Client::patient(), None, None);
        self.files.retain(|_, listed| listed.1);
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
                Err(error) if want.plan.frame.is_none() => return Err(error),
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
        let needed = needed(&want.times, &good);
        if needed.is_empty() && origin == Origin::Files && want.plan.frame.is_some() {
            return Err("none from around this time".into());
        }
        tidy(&mut self.held, &want.plan, &needed);
        let has = |ms: i64| self.held.iter().any(|p| p.ms == ms && p.origin == origin && p.plan == want.plan);
        let missing: Vec<i64> = needed.iter().copied().filter(|ms| !has(*ms)).collect();
        // The newest goes alone, so that it shows at once. The files' squares come a few at a time.
        let alone = origin == Origin::Files || missing.first().is_some_and(|ms| Some(ms) == needed.first());
        let batch = &missing[..missing.len().min(if alone { 1 } else { WORKERS })];
        let wanted = || self.told.load(Ordering::Relaxed) == told;
        let pictures = match &batch {
            [ms] => vec![self.picture(&listed, &want.plan, *ms, &wanted)],
            _ => parallel(batch, |&ms| self.picture(&listed, &want.plan, ms, &wanted)),
        };
        let mut lost = None;
        for (&ms, picture) in batch.iter().zip(pictures) {
            match picture {
                Ok(Some(picture)) => self.held.push(Arc::new(picture)),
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
            // Is the network still there?
            self.files.retain(|_, listed| listed.1);
            self.listed = None;
            let bads = std::mem::take(&mut self.bad);
            self.list(origin, want)?;
            self.bad = bads;
            return if none && bad >= MOST_BAD { Err(error) } else { Ok(false) };
        }
        if none && bad > 0 {
            return Err("no picture from around this time could be had".into());
        }
        let done = batch.len() == missing.len();
        if done {
            self.held.retain(|p| p.plan == want.plan && p.origin == origin);
        }
        Ok(done)
    }

    fn list(&mut self, origin: Origin, want: &Want) -> Result<Listed> {
        let kind = want.plan.kind;
        if origin == Origin::NowCoast {
            let held = self.listed.as_ref().filter(|(k, at, _)| *k == kind && at.elapsed() < POLL);
            if let Some((.., times)) = held {
                return Ok(Listed::NowCoast(times.clone()));
            }
            let times = nowcoast::list(&self.client, kind)?;
            self.listed = Some((kind, Instant::now(), times.clone()));
            self.bad.retain(|b| b.0 != origin);
            return Ok(Listed::NowCoast(times));
        }
        let now = now_ms();
        let first = want.times.first().map_or(now, |&ms| ms.min(now)) - EARLIER_MS;
        let last = want.times.last().map_or(now, |&ms| (ms + LATER_MS).min(now));
        let mut windows = want.plan.windows.clone();
        windows.sort_by_key(|w| std::cmp::Reverse(w.cols * w.rows));
        windows.into_iter().map(|w| Ok((w, self.files_between(w, kind, first, last)?))).collect::<Result<_>>().map(Listed::Files)
    }

    /// The files a window can come from, begun from one time to another, by the hour.
    fn files_between(&mut self, window: Window, kind: Kind, first_ms: i64, last_ms: i64) -> Result<Vec<Entry>> {
        const HOUR_MS: i64 = 3_600_000;
        /// An hour's last file may take this long to come.
        const LATE_MS: i64 = 20 * 60_000;
        const MOST_HOURS: i64 = 4;
        const MOST_KEPT: usize = 64;
        let last = last_ms.div_euclid(HOUR_MS);
        let mut entries = Vec::new();
        for hour in first_ms.div_euclid(HOUR_MS).max(last - MOST_HOURS + 1)..=last {
            let url = goes::listing(window, kind, hour * HOUR_MS)?;
            if self.files.get(&url).is_none_or(|(at, over, _)| !over && at.elapsed() >= POLL) {
                let (_, body) = self.client.answer(&url, MOST_LISTING_BYTES)?;
                if self.files.len() >= MOST_KEPT {
                    self.files.clear();
                }
                let over = now_ms() > (hour + 1) * HOUR_MS + LATE_MS;
                self.files.insert(url.clone(), (Instant::now(), over, goes::entries(&String::from_utf8(body)?)?));
                self.bad.retain(|b| b.0 != Origin::Files);
            }
            entries.extend(self.files.get(&url).into_iter().flat_map(|f| f.2.iter().cloned()));
        }
        Ok(entries)
    }

    fn picture(&self, listed: &Listed, plan: &Plan, ms: i64, wanted: &(impl Fn() -> bool + Sync)) -> Result<Option<Picture>> {
        let (sheets, origin) = match listed {
            Listed::NowCoast(_) => {
                let frame = plan.frame.ok_or("nowCOAST doesn't cover this")?;
                (vec![nowcoast::fetch(&self.client, frame, plan.kind, ms)?], Origin::NowCoast)
            }
            Listed::Files(windows) => {
                let held: Vec<&Sheet> = self.held.iter().filter(|p| p.plan.kind == plan.kind).flat_map(|p| &p.sheets).collect();
                let mut sheets = Vec::new();
                for window in &plan.windows {
                    let Some(entry) = windows.iter().find(|(w, _)| w == window).and_then(|(w, files)| nearest(*w, files, ms)) else { continue };
                    let Some(sheet) = goes::fetch(&self.client, entry, *window, plan.kind, &held, wanted)? else { return Ok(None) };
                    sheets.push(sheet);
                }
                (sheets, Origin::Files)
            }
        };
        Ok(Some(Picture { ms, plan: plan.clone(), origin, sheets }))
    }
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
            Listed::NowCoast(times) => times.clone(),
            Listed::Files(windows) => {
                let Some(((window, files), others)) = windows.split_first() else { return Vec::new() };
                let whole = |ms: &i64| {
                    others.iter().all(|(w, files)| nearest(*w, files, *ms).is_some() || files.last().is_none_or(|newest| newest.ms(*w) < ms - STOPPED_MS))
                };
                files.iter().map(|e| e.ms(*window)).filter(whole).collect()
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
    let codes = (0..frame.cols * frame.rows).map(|i| {
        let (x, y) = ((i % frame.cols) as f32, (i / frame.cols) as f32);
        if dusk && x > frame.cols as f32 * 0.55 + y * 0.2 {
            return DARK;
        }
        // Stretched along the wind, with a clear slot across the middle.
        let (along, across) = ((x + y * 0.5) / 170.0, (y * 1.0 - x * 0.35 + 400.0) / 70.0);
        let puffs = (0..4).map(|o| noise(along * (1 << o) as f32, across * (1 << o) as f32) / (2 << o) as f32).sum::<f32>();
        let cloud = ((puffs - 0.36) * 2.4).clamp(0.0, 1.0);
        kind.code(match kind {
            Kind::Infrared => 10.0 - 88.0 * cloud,
            Kind::WaterVapor => -4.0 - 62.0 * cloud,
            Kind::Visible => 0.06 + 0.8 * cloud,
        })
    });
    let plan = Plan { kind, windows: Vec::new(), frame: Some(frame) };
    let sheet = Sheet { ground: Ground::Map(frame), file: String::new(), codes: codes.collect() };
    s.satellite.pictures = vec![Arc::new(Picture { ms: s.clouds_ms() - 12 * 60_000, plan, origin: Origin::Files, sheets: vec![sheet] })];
}

#[cfg(test)]
mod tests {
    use super::*;
    use goes::Bird;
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
        Plan::around(camera, SIZE, Kind::Infrared, false).unwrap()
    }

    /// The same code everywhere the satellites' part of a plan reaches.
    fn filled(minute: i64, plan: &Plan, code: u8) -> Arc<Picture> {
        let sheet = |w: &Window| Sheet { ground: Ground::Sky(*w), file: String::new(), codes: vec![code; w.cols * w.rows] };
        Arc::new(Picture { ms: minute * MINUTE, plan: plan.clone(), origin: Origin::Files, sheets: plan.windows.iter().map(sheet).collect() })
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
        assert_eq!(needed(&[4, 6, 11, 28, 90].map(|m| m * MINUTE), &listed), [20, 10, 5].map(|m| m * MINUTE));
        assert_eq!(needed(&[], &listed), [20 * MINUTE], "with no scan the newest will do");
        assert!(needed(&[MINUTE], &[]).is_empty());
        let (many, scans): (Vec<i64>, Vec<i64>) = ((0..500).collect(), (0..500).collect());
        assert_eq!(needed(&scans, &many).len(), MOST);
    }

    #[test]
    fn only_the_view_before_this_one_is_kept_while_another_loads() {
        let plans = [-97.0, -90.0, -84.0].map(|lon| plan(over(35.3, lon, 16.0)));
        let mut held: Vec<_> = plans.iter().flat_map(|p| (0..3).map(|m| filled(m, p, 9))).collect();
        let next = plan(over(40.0, -80.0, 16.0));
        tidy(&mut held, &next, &[]);
        assert!(held.len() == 3 && held.iter().all(|p| p.plan == plans[2]));
        let mut held: Vec<_> = (0..40).map(|m| Arc::new(Picture { ms: m * MINUTE, plan: next.clone(), origin: Origin::Files, sheets: Vec::new() })).collect();
        tidy(&mut held, &next, &[0, MINUTE]);
        assert!(held.len() == MOST && held[1].ms == MINUTE, "what's needed stays, however old");
    }

    #[test]
    fn a_picture_waits_for_both_satellites_unless_one_has_stopped() {
        let window = |bird| Window { bird, sector: goes::Sector::States, fine: false, col: 0, row: 0, cols: 250, rows: 250 };
        let files = |minutes: &[i64]| minutes.iter().map(|m| Entry { key: String::new(), start_ms: m * MINUTE, end_ms: m * MINUTE }).collect::<Vec<_>>();
        let times = |west: &[i64]| {
            let listed = Listed::Files(vec![(window(Bird::East), files(&[0, 5, 10, 15, 20])), (window(Bird::West), files(west))]);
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
        assert!(made.serves(norman(), SIZE, Kind::Infrared, false) && made.serves(moved, SIZE, Kind::Infrared, false));
        assert!(!made.serves(norman(), SIZE, Kind::WaterVapor, false));
        assert!(!made.serves(over(35.3, -85.0, 16.0), SIZE, Kind::Infrared, false));
    }

    #[test]
    fn the_next_kind_comes_round_and_turns_the_layer_on() {
        let mut s = watching();
        s.toggle_satellite();
        s.next_clouds();
        assert_eq!((s.layers.satellite, s.layers.clouds), (true, Kind::Infrared), "the last one comes back first");
        for kind in [Kind::WaterVapor, Kind::Visible, Kind::Infrared] {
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
            sheet.codes.iter_mut().enumerate().filter(|(i, _)| i % cols < cols / 2).for_each(|(_, c)| *c = 90);
        }
        s.hear_satellite(Update::Pictures(vec![Arc::new(half)], None));
        assert_eq!(dark(&s), Some((Dark::Some, false)));
    }
}
