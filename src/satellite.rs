//! Infrared satellite clouds, under the radar.
//!
//! NOAA's nowCOAST serves the GOES satellites' longwave window channel, which works day and night,
//! every five minutes. Each picture covers the view and some ground around it, in the map's own
//! projection. Its greys say how cold the ground or cloud top is: high cloud is cold.

use std::io::Cursor;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use rune::AppHandle;

use crate::State;
use crate::feed::parallel;
use crate::geo::{Camera, Point};
use crate::net::{Client, Result};
use crate::recovery::{Watch, Woke, now_ms, retry_after, wait};

const SERVICE: &str = "https://nowcoast.noaa.gov/geoserver/satellite/goes_longwave_imagery/ows?service=WMS&version=1.3.0";
const LAYER: &str = "goes_longwave_imagery";
const POLL: Duration = Duration::from_secs(60);
const WORKERS: usize = 3;
/// Pictures in a row that can't be had before waiting a while.
const MOST_BAD: usize = 3;
/// The most pictures wanted at once. An hour has 13.
const MOST: usize = 16;
const MOST_LISTING_BYTES: u64 = 1 << 20;
/// One of the largest pictures takes about a megabyte.
const MOST_PICTURE_BYTES: u64 = 8 << 20;

/// Pictures reach the service about 10 minutes after they're taken, and sometimes more.
const EARLIER_MS: i64 = 20 * 60_000;
/// A picture from after the scan is no more than the gap between two, so that now never shows over then.
const LATER_MS: i64 = 5 * 60_000;
/// Past this, the clouds have moved enough to say how far apart the two are.
const NOTABLE_MS: i64 = 5 * 60_000;

/// How long the map must be still before its clouds are fetched.
const SETTLE_SECONDS: f64 = 0.4;
/// How far a picture reaches, against the view.
const REACH: f64 = 1.5;
/// It reaches at least this far from its centre. The satellite sees no detail finer than about 2 km,
/// so up close more ground costs little.
const LEAST_REACH_M: f64 = 500_000.0;
const FINEST_M: f64 = 1500.0;
const MOST_PIXELS: f64 = 1600.0;
/// A picture is replaced once the view could show one this many times finer.
const COARSE: f64 = 1.6;

/// A piece of the map.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub min: Point,
    pub max: Point,
}

/// The ground the service has pictures of. Alaska is beyond it.
static COVERAGE: LazyLock<Area> = LazyLock::new(|| Area { min: Point::from_lat_lon(50.55, -179.5), max: Point::from_lat_lon(10.92, -50.75) });

impl Area {
    fn of(camera: Camera, size: [f32; 2]) -> Self {
        Self { min: camera.unproject([0.0; 2], size), max: camera.unproject(size, size) }
    }

    fn meet(self, other: Self) -> Option<Self> {
        let min = Point { x: self.min.x.max(other.min.x), y: self.min.y.max(other.min.y) };
        let max = Point { x: self.max.x.min(other.max.x), y: self.max.y.min(other.max.y) };
        (min.x < max.x && min.y < max.y).then_some(Self { min, max })
    }

    fn extent(self) -> f64 {
        (self.max.x - self.min.x) * (self.max.y - self.min.y)
    }

    fn holds(self, inner: Self) -> bool {
        self.min.x <= inner.min.x && self.min.y <= inner.min.y && self.max.x >= inner.max.x && self.max.y >= inner.max.y
    }
}

/// The ground a picture covers, and its pixels across and down.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub area: Area,
    pub cols: usize,
    pub rows: usize,
}

impl Frame {
    /// The picture to fetch for a view, if the service covers any of it.
    fn around(camera: Camera, size: [f32; 2]) -> Option<Self> {
        let view = Area::of(camera, size);
        view.meet(*COVERAGE)?;
        let (center, least) = (camera.center, LEAST_REACH_M * camera.center.per_metre());
        let half = |across: f64| (across / 2.0 * REACH).max(least);
        let (w, h) = (half(view.max.x - view.min.x), half(view.max.y - view.min.y));
        let around = Area { min: Point { x: center.x - w, y: center.y - h }, max: Point { x: center.x + w, y: center.y + h } };
        let area = around.meet(*COVERAGE)?;
        let (w, h) = (area.max.x - area.min.x, area.max.y - area.min.y);
        let pixel = (1.0 / camera.scale()).max(FINEST_M * center.per_metre()).max(w.max(h) / MOST_PIXELS);
        let count = |across: f64| (across / pixel).round().max(1.0) as usize;
        Some(Self { area, cols: count(w), rows: count(h) })
    }

    /// Mercator units per pixel.
    fn pixel(self) -> f64 {
        (self.area.max.x - self.area.min.x) / self.cols as f64
    }

    /// Whether it still does for a view, or another should be fetched.
    fn serves(self, camera: Camera, size: [f32; 2]) -> bool {
        let Some(view) = Area::of(camera, size).meet(*COVERAGE) else { return false };
        self.area.holds(view) && Self::around(camera, size).is_some_and(|best| self.pixel() <= best.pixel() * COARSE)
    }

    fn url(self, ms: i64) -> Result<String> {
        const HALF_WORLD_M: f64 = 20_037_508.342_789;
        let [west, east] = [self.area.min.x, self.area.max.x].map(|x| (x * 2.0 - 1.0) * HALF_WORLD_M);
        let [north, south] = [self.area.min.y, self.area.max.y].map(|y| (1.0 - y * 2.0) * HALF_WORLD_M);
        // As the service lists it: one written any other way counts as a near miss.
        let time = jiff::Timestamp::from_millisecond(ms)?.strftime("%Y-%m-%dT%H:%M:%S%.3fZ");
        let (cols, rows) = (self.cols, self.rows);
        Ok(format!(
            "{SERVICE}&request=GetMap&layers={LAYER}&styles=&crs=EPSG:3857&format=image/png&transparent=true\
             &width={cols}&height={rows}&bbox={west:.0},{south:.0},{east:.0},{north:.0}&time={time}"
        ))
    }
}

pub struct Picture {
    /// When it was taken, in Unix milliseconds.
    pub ms: i64,
    pub frame: Frame,
    /// How cold each pixel is, from 1 to 255. 0 is no data.
    pub cold: Vec<u8>,
}

impl Picture {
    /// The share of a view it has data for.
    fn share(&self, view: Area) -> f32 {
        const ACROSS: usize = 16;
        let along = |from: f64, to: f64, i: usize| from + (to - from) * (i as f64 + 0.5) / ACROSS as f64;
        let points = (0..ACROSS * ACROSS).map(|i| Point { x: along(view.min.x, view.max.x, i % ACROSS), y: along(view.min.y, view.max.y, i / ACROSS) });
        points.filter(|&p| self.has(p)).count() as f32 / (ACROSS * ACROSS) as f32
    }

    fn has(&self, p: Point) -> bool {
        let Frame { area, cols, rows } = self.frame;
        let col = (p.x - area.min.x) / (area.max.x - area.min.x) * cols as f64;
        let row = (p.y - area.min.y) / (area.max.y - area.min.y) * rows as f64;
        (0.0..cols as f64).contains(&col) && (0.0..rows as f64).contains(&row) && self.cold[row as usize * cols + col as usize] > 0
    }
}

/// What the feed should fetch.
#[derive(Clone, Debug, PartialEq)]
struct Want {
    frame: Frame,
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
    /// What the feed was last told.
    asked: Ask,
    feed: Option<Sender<Ask>>,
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
    },
    Loading,
    Offline,
    Failing,
    /// The service has no pictures of this part of the world.
    Beyond,
    /// Nothing was taken close enough to the scan's time.
    NoneThen,
}

/// Whether a picture shows the sky much as it was at a time.
fn fits(picture_ms: i64, ms: i64) -> bool {
    (-LATER_MS..=EARLIER_MS).contains(&(ms - picture_ms))
}

/// The picture for a time: one that covers the view if any does, then the nearest in time, then the
/// most detailed.
fn choose(pictures: &[Arc<Picture>], ms: i64, view: Area) -> Option<&Arc<Picture>> {
    let rank = |p: &Picture| (!p.frame.area.holds(view), (p.ms - ms).abs(), p.frame.pixel());
    let near = pictures.iter().filter(|p| fits(p.ms, ms) && p.frame.area.meet(view).is_some());
    near.min_by(|a, b| rank(a).partial_cmp(&rank(b)).unwrap_or(std::cmp::Ordering::Equal))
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

    /// The time the clouds should match.
    fn clouds_ms(&self) -> i64 {
        self.shown_ms().unwrap_or_else(now_ms)
    }

    /// The clouds to draw under what's on show.
    pub fn clouds(&self) -> Option<&Arc<Picture>> {
        let view = Area::of(self.camera, self.size).meet(*COVERAGE).filter(|_| self.layers.satellite)?;
        choose(&self.satellite.pictures, self.clouds_ms(), view)
    }

    pub fn satellite_status(&self) -> Option<Status> {
        const MOST_MISSING: f32 = 0.15;
        /// The service's own edge is there to stay, and looks like clear sky.
        const MOST_BEYOND: f64 = 0.01;
        if !self.layers.satellite {
            return None;
        }
        let view = Area::of(self.camera, self.size);
        if let Some(picture) = self.clouds() {
            let behind = self.clouds_ms() - picture.ms;
            let beyond = 1.0 - view.meet(*COVERAGE).map_or(0.0, Area::extent) / view.extent();
            let partial = picture.share(view) < 1.0 - MOST_MISSING || beyond > MOST_BEYOND;
            return Some(Status::Shown { ms: picture.ms, behind_ms: (behind.abs() >= NOTABLE_MS).then_some(behind), partial });
        }
        let done = matches!(&self.satellite.asked, Ask::Show(want) if self.satellite.done.as_ref() == Some(want));
        Some(match () {
            _ if view.meet(*COVERAGE).is_none() => Status::Beyond,
            _ if !self.online() => Status::Offline,
            _ if self.satellite.failing => Status::Failing,
            _ if done => Status::NoneThen,
            _ => Status::Loading,
        })
    }

    /// There's nothing more to wait for, for a snapshot.
    pub fn satellite_settled(&self) -> bool {
        !matches!(self.satellite_status(), Some(Status::Loading | Status::Failing))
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

    fn satellite_ask(&self) -> Ask {
        if !self.layers.satellite {
            return Ask::Off;
        }
        if self.resting() || !self.online() || self.size[0] == 0.0 {
            return Ask::Paused;
        }
        let settled = self.satellite.view.is_some_and(|(.., since)| self.now - since >= SETTLE_SECONDS);
        let had = match &self.satellite.asked {
            Ask::Show(want) => Some(want.frame),
            _ => None,
        };
        let frame = had.filter(|f| !settled || f.serves(self.camera, self.size)).or_else(|| Frame::around(self.camera, self.size));
        let Some(frame) = frame else { return Ask::Paused };
        // The past is fetched once someone looks at it.
        let times = if self.at_newest() && !self.is_playing() { self.shown_ms().into_iter().collect() } else { self.times() };
        Ask::Show(Want { frame, times })
    }

    /// Has the feed try now, whatever it was waiting for.
    pub fn retry_satellite(&self) {
        self.tell_satellite(Ask::Again);
    }

    fn tell_satellite(&self, ask: Ask) {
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
    let heard = app.clone();
    let publish = move |update| heard.update(move |s, _| s.hear_satellite(update));
    std::thread::Builder::new().name("satellite".into()).spawn(move || run(&rx, publish)).expect("spawn the satellite thread");
    app.update(move |s, _| {
        tx.send(s.satellite.asked.clone()).ok();
        s.satellite.feed = Some(tx);
    });
}

/// What the feed's thread keeps between requests.
struct Shelf {
    client: Client,
    /// The times the service has, oldest first, and when it said so.
    listed: Option<(Instant, Vec<i64>)>,
    /// In the order they came.
    held: Vec<Arc<Picture>>,
    /// Pictures that couldn't be had. They're tried again with the next listing.
    bad: Vec<i64>,
}

fn run(asks: &Receiver<Ask>, publish: impl Fn(Update)) {
    let mut shelf = Shelf { client: Client::new(), listed: None, held: Vec::new(), bad: Vec::new() };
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
        (self.client, self.listed) = (Client::new(), None);
    }

    /// Fetches the next few pictures wanted, and says whether that's all of them. Until it is, those
    /// of the ground last on show stay to stand in.
    fn fetch(&mut self, want: &Want) -> Result<bool> {
        if self.listed.as_ref().is_none_or(|(at, _)| at.elapsed() >= POLL) {
            let listed = times(&self.list()?)?;
            self.listed = Some((Instant::now(), listed));
            self.bad.clear();
        }
        // Where one can't be had, the next nearest does.
        let good: Vec<i64> = self.listed.iter().flat_map(|l| &l.1).copied().filter(|ms| !self.bad.contains(ms)).collect();
        let needed = needed(&want.times, &good);
        tidy(&mut self.held, want.frame, &needed);
        let has = |ms: i64| self.held.iter().any(|p| p.ms == ms && p.frame == want.frame);
        let missing: Vec<i64> = needed.iter().copied().filter(|ms| !has(*ms)).collect();
        // The newest goes alone, so that it shows at once.
        let alone = missing.first().is_some_and(|ms| Some(ms) == needed.first());
        let batch = &missing[..missing.len().min(if alone { 1 } else { WORKERS })];
        let mut lost = None;
        for (&ms, picture) in batch.iter().zip(parallel(batch, |&ms| self.picture(want.frame, ms))) {
            match picture {
                Ok(picture) => self.held.push(Arc::new(picture)),
                Err(error) => {
                    eprintln!("satellite picture: {error}");
                    self.bad.push(ms);
                    lost = Some(error);
                }
            }
        }
        let none = !self.held.iter().any(|p| p.frame == want.frame);
        if let Some(error) = lost {
            // Is the network still there?
            if let Err(error) = self.list() {
                self.bad.clear();
                return Err(error);
            }
            return if none && self.bad.len() >= MOST_BAD { Err(error) } else { Ok(false) };
        }
        if none && !self.bad.is_empty() {
            return Err("no picture from around this time could be had".into());
        }
        let done = batch.len() == missing.len();
        if done {
            self.held.retain(|p| p.frame == want.frame);
        }
        Ok(done)
    }

    fn list(&self) -> Result<String> {
        let (_, body) = self.client.answer(&format!("{SERVICE}&request=GetCapabilities"), MOST_LISTING_BYTES)?;
        Ok(String::from_utf8(body)?)
    }

    fn picture(&self, frame: Frame, ms: i64) -> Result<Picture> {
        let (headers, body) = self.client.answer(&frame.url(ms)?, MOST_PICTURE_BYTES)?;
        let header = |name: &str| headers.get(name).and_then(|v| v.to_str().ok()).unwrap_or_default();
        check(ms, header("content-type"), header("warning"), &body)?;
        Ok(Picture { ms, frame, cold: decode(&body, frame)? })
    }
}

/// Lets go of pictures that aren't needed once there are more than an hour's, and of any ground but
/// this and the last before it, so that a view that keeps moving can't pile them up.
fn tidy(held: &mut Vec<Arc<Picture>>, frame: Frame, needed: &[i64]) {
    let last = held.iter().rev().map(|p| p.frame).find(|f| *f != frame);
    held.retain(|p| p.frame == frame || Some(p.frame) == last);
    let mut spare = held.iter().filter(|p| p.frame == frame).count().saturating_sub(MOST);
    held.retain(|p| {
        let drop = spare > 0 && p.frame == frame && !needed.contains(&p.ms);
        spare -= drop as usize;
        !drop
    });
}

/// The times in the service's description of itself, oldest first.
fn times(xml: &str) -> Result<Vec<i64>> {
    let list = xml.split("<Dimension").skip(1).find(|d| d.split('>').next().is_some_and(|tag| tag.contains("name=\"time\"")));
    let list = list.and_then(|d| d.split_once('>')?.1.split('<').next()).ok_or_else(|| format!("no list of pictures: {}", complaint(xml)))?;
    let mut times: Vec<i64> = list.split(',').filter_map(|t| Some(t.trim().parse::<jiff::Timestamp>().ok()?.as_millisecond())).collect();
    times.sort_unstable();
    times.dedup();
    if times.is_empty() { Err("the list of pictures is empty".into()) } else { Ok(times) }
}

/// What an answer that isn't what was asked for says, cut short.
fn complaint(body: &str) -> String {
    let said = body.split_once("<ServiceException ").and_then(|(_, rest)| rest.split_once('>')?.1.split('<').next()).unwrap_or(body);
    said.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(160).collect()
}

/// Whether an answer is the picture asked for. The service sends its errors as XML with status 200,
/// and answers for a time it lacks with the nearest it has, or with nothing drawn.
fn check(ms: i64, content_type: &str, warning: &str, body: &[u8]) -> Result<()> {
    if content_type.split(';').next().map(str::trim) != Some("image/png") {
        return Err(format!("not a picture: {}", complaint(&String::from_utf8_lossy(&body[..body.len().min(4096)]))).into());
    }
    // It may also name the very time asked for.
    let used = warning.split_once("time=").and_then(|(_, rest)| rest.split_whitespace().next()?.parse::<jiff::Timestamp>().ok());
    if warning.contains("nearest value") || warning.contains("Nearest value") && used.map(|t| t.as_millisecond()) != Some(ms) {
        return Err("the picture is from another time".into());
    }
    Ok(())
}

fn decode(png: &[u8], frame: Frame) -> Result<Vec<u8>> {
    const MOST_GREY_OFF: u8 = 8;
    let mut decoder = png::Decoder::new_with_limits(Cursor::new(png), png::Limits { bytes: 32 << 20 });
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    // Before anything is set aside for its pixels.
    let info = decoder.read_header_info()?;
    if (info.width as usize, info.height as usize) != (frame.cols, frame.rows) {
        return Err("the picture is the wrong size".into());
    }
    let mut reader = decoder.read_info()?;
    let samples = reader.output_color_type().0.samples();
    let mut pixels = vec![0; reader.output_buffer_size().ok_or("the picture is too big")?];
    reader.next_frame(&mut pixels)?;
    let mut cold = Vec::with_capacity(frame.cols * frame.rows);
    for pixel in pixels.chunks_exact(samples) {
        let (grey, alpha) = match *pixel {
            [grey] => (grey, 255),
            [grey, alpha] => (grey, alpha),
            [r, g, b, ref rest @ ..] => {
                let (low, high) = (r.min(g).min(b), r.max(g).max(b));
                let alpha = rest.first().copied().unwrap_or(255);
                if alpha > 0 && high - low > MOST_GREY_OFF {
                    return Err("the picture is in colour, so its greys can't be trusted".into());
                }
                (g, alpha)
            }
            _ => return Err("the picture has no pixels".into()),
        };
        cold.push(if alpha < 128 { 0 } else { grey.max(1) });
    }
    if cold.len() != frame.cols * frame.rows {
        return Err("the picture is cut short".into());
    }
    if cold.iter().all(|&c| c == 0) {
        return Err("the picture is blank".into());
    }
    Ok(cold)
}

/// Made-up clouds around the radar, 12 minutes behind a made-up scan, for a snapshot.
pub fn example(s: &mut State) {
    use crate::rotation::{Spot, example};
    let now = now_ms();
    s.show_example(example(Spot { ground_m: 62_000.0, bearing: 228.0 }, now), Camera { center: s.site.at, zoom: 15.6 });
    (s.layers.satellite, s.staged) = (true, true);
    let Some(frame) = Frame::around(s.camera, s.size) else { return };
    let hash = |x: i32, y: i32| (((x as f32 * 12.9898 + y as f32 * 78.233).sin() * 43758.547).fract()).abs();
    let ease = |t: f32| t * t * (3.0 - 2.0 * t);
    let noise = |x: f32, y: f32| {
        let (i, j, fx, fy) = (x.floor() as i32, y.floor() as i32, ease(x.fract()), ease(y.fract()));
        let along = |j: i32| hash(i, j) * (1.0 - fx) + hash(i + 1, j) * fx;
        along(j) * (1.0 - fy) + along(j + 1) * fy
    };
    let cold = (0..frame.cols * frame.rows).map(|i| {
        let (x, y) = ((i % frame.cols) as f32, (i / frame.cols) as f32);
        // Stretched along the wind, with a clear slot across the middle.
        let (along, across) = ((x + y * 0.5) / 170.0, (y * 1.0 - x * 0.35 + 400.0) / 70.0);
        let puffs = (0..4).map(|o| noise(along * (1 << o) as f32, across * (1 << o) as f32) / (2 << o) as f32).sum::<f32>();
        (95.0 + ((puffs - 0.36) * 2.4).clamp(0.0, 1.0) * 135.0) as u8
    });
    let picture = Picture { ms: s.clouds_ms() - 12 * 60_000, frame, cold: cold.collect() };
    s.satellite.pictures = vec![Arc::new(picture)];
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

    fn picture(minute: i64, frame: Frame) -> Arc<Picture> {
        Arc::new(Picture { ms: minute * MINUTE, frame, cold: vec![100; frame.cols * frame.rows] })
    }

    fn encoded(cols: u32, rows: u32, color: png::ColorType, pixels: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut encoder = png::Encoder::new(&mut out, cols, rows);
        encoder.set_color(color);
        encoder.write_header().unwrap().write_image_data(pixels).unwrap();
        out
    }

    fn frame(cols: usize, rows: usize) -> Frame {
        Frame { cols, rows, ..Frame::around(norman(), SIZE).unwrap() }
    }

    #[test]
    fn the_nearest_picture_shows_and_never_one_from_well_after_the_scan() {
        let (camera, view) = (norman(), Area::of(norman(), SIZE));
        let frame = Frame::around(camera, SIZE).unwrap();
        let pictures: Vec<_> = [100, 105, 110].map(|m| picture(m, frame)).into();
        let at = |minute: i64| choose(&pictures, minute * MINUTE, view).map(|p| p.ms / MINUTE);
        assert_eq!(at(104), Some(105));
        assert_eq!(at(122), Some(110), "the satellite runs behind the radar");
        assert_eq!(at(130), Some(110));
        assert_eq!(at(131), None, "too old to stand for now");
        assert_eq!(at(95), Some(100));
        assert_eq!(at(94), None, "now must not show over then");
    }

    #[test]
    fn a_picture_that_covers_the_view_comes_before_a_nearer_one_that_does_not() {
        let view = Area::of(norman(), SIZE);
        let (here, beside) = (Frame::around(norman(), SIZE).unwrap(), Frame::around(over(35.3, -91.0, 16.0), SIZE).unwrap());
        assert!(beside.area.meet(view).is_some() && !beside.area.holds(view));
        let pictures = [picture(100, here), picture(105, beside)];
        assert_eq!(choose(&pictures, 105 * MINUTE, view).unwrap().ms, 100 * MINUTE);
        assert_eq!(choose(&pictures[1..], 105 * MINUTE, view).unwrap().ms, 105 * MINUTE, "part of the view is better than none");
        assert!(choose(&pictures, 105 * MINUTE, Area::of(over(45.0, -120.0, 16.0), SIZE)).is_none());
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
    fn a_small_move_keeps_the_picture_and_a_big_one_replaces_it() {
        let camera = norman();
        let frame = Frame::around(camera, SIZE).unwrap();
        assert!(frame.serves(camera, SIZE));
        let mut moved = camera;
        moved.pan(150.0, -100.0);
        moved.zoom += 0.3;
        assert!(frame.serves(moved, SIZE));
        assert!(!frame.serves(over(35.3, -90.0, 16.0), SIZE), "out of its reach");
        let country = Frame::around(crate::geo::country(SIZE), SIZE).unwrap();
        assert!(country.area.holds(Area::of(camera, SIZE)) && !country.serves(camera, SIZE), "too coarse up close");
    }

    #[test]
    fn pictures_stay_small_and_inside_the_coverage() {
        for (camera, size) in [(norman(), SIZE), (crate::geo::country(SIZE), SIZE), (over(39.0, -98.0, 12.0), [5120.0, 2880.0]), (over(28.0, -81.0, 20.5), SIZE)] {
            let frame = Frame::around(camera, size).unwrap();
            assert!(COVERAGE.holds(frame.area) && frame.cols.max(frame.rows) <= MOST_PIXELS as usize, "{frame:?}");
            let down = (frame.area.max.y - frame.area.min.y) / frame.rows as f64;
            assert!((down / frame.pixel() - 1.0).abs() < 0.01, "pixels are square");
            assert!(frame.serves(camera, size), "or it would be fetched again and again");
        }
        assert!(Frame::around(over(64.0, -150.0, 16.0), SIZE).is_none(), "Alaska");
    }

    #[test]
    fn only_the_view_before_this_one_is_kept_while_another_loads() {
        let frames = [-97.0, -90.0, -84.0].map(|lon| Frame::around(over(35.3, lon, 16.0), SIZE).unwrap());
        let mut held: Vec<_> = frames.iter().flat_map(|f| (0..3).map(|m| picture(m, *f))).collect();
        let next = Frame::around(over(40.0, -80.0, 16.0), SIZE).unwrap();
        tidy(&mut held, next, &[]);
        assert!(held.len() == 3 && held.iter().all(|p| p.frame == frames[2]));
        let mut held: Vec<_> = (0..40).map(|m| picture(m, next)).collect();
        tidy(&mut held, next, &[0, MINUTE]);
        assert!(held.len() == MOST && held[1].ms == MINUTE, "what's needed stays, however old");
    }

    #[test]
    fn times_are_read_from_the_service_and_nonsense_is_not() {
        let xml = r#"<Layer><Dimension name="elevation">5</Dimension><Dimension name="time" default="x" nearestValue="1">2026-12-26T14:53:00.000Z,oops,2026-12-26T14:48:00.000Z</Dimension></Layer>"#;
        let minutes: Vec<i64> = times(xml).unwrap().iter().map(|ms| ms / MINUTE % 60).collect();
        assert_eq!(minutes, [48, 53]);
        assert!(times(r#"<Dimension name="time"></Dimension>"#).is_err());
        assert!(times("<html>Down for maintenance</html>").is_err());
        assert!(times("").is_err());
    }

    #[test]
    fn an_error_sent_as_a_success_is_not_a_picture() {
        let xml = br#"<?xml version="1.0"?><ServiceExceptionReport><ServiceException code="LayerNotDefined">
            Could not find layer</ServiceException></ServiceExceptionReport>"#;
        let error = check(0, "text/xml;charset=UTF-8", "", xml).unwrap_err().to_string();
        assert_eq!(error, "not a picture: Could not find layer");
        assert!(check(0, "", "", b"").is_err());
        assert!(decode(xml, frame(2, 2)).is_err());
    }

    #[test]
    fn a_picture_from_another_time_is_refused() {
        let ms = "2026-12-26T14:48:00Z".parse::<jiff::Timestamp>().unwrap().as_millisecond();
        let answer = |warning: &str| check(ms, "image/png", warning, b"");
        assert!(answer("").is_ok());
        assert!(answer("99 Nearest value used: time=2026-12-26T14:48:00.000Z ISO8601 (satellite)").is_ok());
        assert!(answer("99 Nearest value used: time=2026-12-26T14:43:00.000Z ISO8601 (satellite)").is_err());
        assert!(answer("99 Nearest value used: soon").is_err());
        assert!(answer("99 No nearest value found on satellite: time").is_err(), "nothing is drawn");
        assert!(frame(2, 2).url(ms).unwrap().ends_with("&time=2026-12-26T14:48:00.000Z"));
    }

    #[test]
    fn a_picture_is_read_as_coldness_with_gaps_where_it_is_clear() {
        let png = encoded(2, 2, png::ColorType::GrayscaleAlpha, &[0, 255, 200, 255, 90, 0, 255, 255]);
        assert_eq!(decode(&png, frame(2, 2)).unwrap(), [1, 200, 0, 255], "black is warm, not missing");
        let png = encoded(2, 1, png::ColorType::Rgba, &[70, 70, 70, 255, 255, 0, 0, 0]);
        assert_eq!(decode(&png, frame(2, 1)).unwrap(), [70, 0]);
    }

    #[test]
    fn a_picture_that_is_not_what_was_asked_for_is_refused() {
        let grey = encoded(4, 4, png::ColorType::Grayscale, &[80; 16]);
        assert!(decode(&grey, frame(4, 4)).is_ok());
        assert!(decode(&grey, frame(4, 5)).is_err(), "the wrong size");
        assert!(decode(&grey[..grey.len() - 24], frame(4, 4)).is_err(), "cut short");
        assert!(decode(&encoded(1, 1, png::ColorType::Rgb, &[250, 40, 40]), frame(1, 1)).is_err(), "in colour");
        assert!(decode(&encoded(1, 1, png::ColorType::GrayscaleAlpha, &[80, 0]), frame(1, 1)).is_err(), "blank");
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
        assert_eq!(wanted(&s).unwrap().frame, first.frame);
        s.now += 0.3;
        s.steer_satellite();
        assert_ne!(wanted(&s).unwrap().frame, first.frame);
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
        s.hear_satellite(Update::Pictures(vec![picture(100, frame(4, 4))], None));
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
            s.hear_satellite(Update::Pictures(vec![picture(minute, want.frame)], Some(want.clone())));
            assert_eq!(s.satellite_status(), Some(Status::Shown { ms: minute * MINUTE, behind_ms, partial: false }));
        }
        s.hear_satellite(Update::Pictures(vec![picture(70, want.frame)], Some(want.clone())));
        assert_eq!((s.satellite_status(), s.clouds().is_none()), (Some(Status::NoneThen), true));
        s.camera = over(64.0, -150.0, 16.0);
        assert_eq!(s.satellite_status(), Some(Status::Beyond));
    }

    #[test]
    fn a_view_the_picture_only_partly_fills_is_said_to_be_partial() {
        let mut s = watching();
        s.camera = over(50.0, -97.0, 16.0);
        let frame = Frame::around(s.camera, SIZE).unwrap();
        s.hear_satellite(Update::Pictures(vec![picture(98, frame)], None));
        assert!(matches!(s.satellite_status(), Some(Status::Shown { partial: true, .. })));
    }
}
