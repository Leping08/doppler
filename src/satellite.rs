//! Satellite clouds, under the radar: infrared, water vapor, visible, and two that combine them.
//!
//! The pictures come from the GOES satellites' own files, which NOAA puts in public buckets about
//! three minutes after a scan begins, every five minutes, or every minute where a satellite is watching a
//! storm. Only the squares in view are fetched, and at no more detail than the screen can show. When the
//! files can't be had, NOAA's nowCOAST stands in with coarser pictures.

mod alone;
mod drift;
pub mod feed;
pub mod goes;
mod hdf5;
pub mod kind;
pub mod nowcoast;
mod sunlight;

use std::sync::Arc;
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::sync::mpsc::Sender;

use crate::geo::{Camera, Point};
use crate::recovery::now_ms;
use crate::{State, limits};

pub use alone::STEP_MS as CLOUD_STEP_MS;
pub use drift::Drift;
use feed::{Ask, Update, Want};
use goes::{Look, Sector, StormBox, Window};
use kind::{DARK, Kind, NO_DATA, Scale};
use nowcoast::{COVERAGE, Frame};

/// The most pictures wanted at once. An hour has 13.
const MOST: usize = 16;
/// The most squares of the satellites' files for an hour's pictures. A view that would take more gets fewer pictures.
const MOST_SQUARES_IN_HOUR: usize = limits::HERE.squares_in_hour;

/// Pictures come about 3 minutes after they're taken, 10 for the whole disk, and sometimes more.
const EARLIER_MS: i64 = 20 * 60_000;
/// A picture from after the scan is no more than the gap between two, so that now never shows over then.
const LATER_MS: i64 = 5 * 60_000;
/// Past this, the clouds have moved enough to say how far apart the two are.
const NOTABLE_MS: i64 = 5 * 60_000;

/// A picture of more squares than this shows coarse first.
const MANY_SQUARES: usize = 40;
/// Pixels per point on the displays a picture's detail is chosen for.
const DENSITY: f64 = 2.0;

/// How long the map must be still before its clouds are fetched.
const SETTLE_SECONDS: f64 = 0.4;
/// How long the clouds of a paused loop take to come to rest, and of one that begins to play to be with it.
const REST_SECONDS: f64 = 0.35;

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

    /// Where a place is on its own axes: the angles east and north its satellite sees it at, or its spot on the map.
    fn spot(self, p: Point) -> Option<[f64; 2]> {
        match self {
            Ground::Sky(w) => w.bird.sees(p),
            Ground::Map(_) => Some([p.x, p.y]),
        }
    }

    /// Where a spot on its axes is in it, in pixels right and down from its corner, even if that's outside.
    fn cell(self, [x, y]: [f64; 2]) -> [f64; 2] {
        let ([left, top], [across, down]) = (self.corner(), self.pixel());
        [(x - left) / across, (y - top) / down]
    }

    /// The spot at its north-west corner.
    pub fn corner(self) -> [f64; 2] {
        match self {
            Ground::Sky(w) => w.corner(),
            Ground::Map(f) => [f.area.min.x, f.area.min.y],
        }
    }

    /// The most a metre on the ground can be on its axes.
    pub fn per_metre(self) -> f64 {
        match self {
            // Straight under the satellite.
            Ground::Sky(_) => 1.0 / goes::HEIGHT_M,
            Ground::Map(f) => f.area.min.per_metre().max(f.area.max.per_metre()),
        }
    }

    /// How far on its axes the next pixel to the right is, and the next one down.
    pub fn pixel(self) -> [f64; 2] {
        match self {
            Ground::Sky(w) => [w.step(), -w.step()],
            Ground::Map(f) => [(f.area.max.x - f.area.min.x) / f.cols as f64, (f.area.max.y - f.area.min.y) / f.rows as f64],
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
            (0..across * down).map(|i| (i % across * 2, i / across * 2)).map(|(c, r)| one([at(c, r), at(c + 1, r), at(c, r + 1), at(c + 1, r + 1)])).collect()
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
        self.at_spot(self.ground.spot(p)?)
    }

    /// The same for a spot on its ground's own axes.
    fn at_spot(&self, spot: [f64; 2]) -> Option<u16> {
        let [x, y] = self.ground.cell(spot);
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

    /// How many pictures an hour of it may have, going by the squares that show something as it starts and ends.
    fn most(&self, times: &[i64]) -> usize {
        (MOST_SQUARES_IN_HOUR / self.squares(times).max(1)).clamp(4, MOST)
    }

    /// The squares each picture of an hour takes.
    fn squares(&self, times: &[i64]) -> usize {
        let ends = [times.first(), times.last()].into_iter().flatten();
        ends.map(|&ms| goes::shown(&self.windows, self.kind, ms)).max().unwrap_or(0)
    }

    /// Whether it's a loop's, of the states where one picture would be of the whole disk.
    fn stands_in_for(&self, live: &Plan) -> bool {
        let of = |plan: &Plan, sector: Sector| plan.windows.first().is_some_and(|w| w.sector == sector);
        self.kind == live.kind && of(self, Sector::States) && of(live, Sector::Disk)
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

    fn is_rough(&self) -> bool {
        self.rough
    }

    /// The code at a place, or [`NO_DATA`].
    pub fn at(&self, p: Point) -> u16 {
        self.layer(Layer::Main, p)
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

/// The clouds on show: a picture, or somewhere on the way from one to the next.
#[derive(Clone, Copy)]
pub struct Shown<'a> {
    pub picture: &'a Arc<Picture>,
    pub onward: Option<Onward<'a>>,
}

/// The time between two that clouds are at, some seconds after they left the one for the other.
fn eased(from: i64, to: i64, seconds: f64) -> i64 {
    let t = (seconds / REST_SECONDS).clamp(0.0, 1.0);
    from + ((to - from) as f64 * t * t * (3.0 - 2.0 * t)) as i64
}

/// How much of the next picture shows some share of the way to it. Each has the clouds to itself for most of the way, since a
/// blend is softer than either.
fn faded(share: f32) -> f32 {
    let t = ((share - 0.3) / 0.4).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The way from a picture to the one after it.
#[derive(Clone, Copy)]
pub struct Onward<'a> {
    pub to: &'a Arc<Picture>,
    pub drift: &'a Arc<Drift>,
    /// How far along it is, from 0 to 1.
    pub share: f32,
}

impl Shown<'_> {
    /// The code at a place, or [`NO_DATA`]. On the way between two pictures it's a blend of the cloud each has that would be
    /// over the place by then, as the shader draws it, but for the sun's going down meanwhile.
    fn layer(&self, layer: Layer, p: Point) -> u16 {
        let Some(Onward { to, drift, share }) = self.onward else { return self.picture.layer(layer, p) };
        let part = |(i, flow): (usize, &drift::Flow)| {
            let spot = flow.ground.spot(p)?;
            let moved = flow.at(spot);
            let code = |picture: &Picture, along: f64| {
                let sheet = picture.sheets.iter().filter(|s| s.layer == layer).nth(i)?;
                sheet.at_spot([spot[0] + moved[0] * along, spot[1] + moved[1] * along])
            };
            match (code(self.picture, -share as f64), code(to, 1.0 - share as f64)) {
                (Some(a), Some(b)) if a > DARK && b > DARK => Some((a as f32 + (b as f32 - a as f32) * faded(share)).round() as u16),
                (a, b) => a.max(b),
            }
        };
        drift.flows.iter().enumerate().find_map(part).unwrap_or(NO_DATA)
    }

    /// The code at a place in the scale of the kind's key, or [`NO_DATA`].
    fn on_key(&self, p: Point) -> u16 {
        self.layer(if self.picture.plan.kind == Kind::StormTops { Layer::Tops } else { Layer::Main }, p)
    }
}

#[derive(Default)]
pub struct Satellite {
    pictures: Vec<Arc<Picture>>,
    /// How the clouds moved between those next to each other.
    drifts: Vec<Arc<Drift>>,
    /// What the feed has finished fetching.
    done: Option<Want>,
    failing: bool,
    /// Someone looked at the clouds' own past hour, so it's kept up.
    looks_back: bool,
    /// The past hour isn't fetched unasked where the network is paid for by use.
    saves: bool,
    /// Someone saw how much the past hour is and wants it anyway.
    allowed: bool,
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
    /// The time a loop last showed the clouds at, and once it's paused, since when they've been coming to rest.
    rest: Option<(i64, Option<f64>)>,
    /// The time of the clouds on show when the loop began to play, and when that was.
    set_off: Option<(i64, f64)>,
}

impl Satellite {
    pub fn new(saves: bool) -> Self {
        Self { saves, ..Self::default() }
    }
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
        /// It's no one picture, but an estimate of the clouds on their way between two.
        between: bool,
    },
    Loading,
    Offline,
    Failing,
    /// No satellite sees this part of the world.
    Beyond,
    /// Nothing was taken close enough to the scan's time.
    NoneThen,
    /// The past hour waits to be asked for.
    Held,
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

/// The clouds as they'd be at a time: on their way between the pictures before it and after it that go with one of them, or
/// that one itself if it's not known how they moved. Past the last picture nothing is known.
fn on_the_way<'a>(satellite: &'a Satellite, picture: &'a Arc<Picture>, ms: i64) -> Shown<'a> {
    let like = || satellite.pictures.iter().filter(|p| p.plan == picture.plan && p.origin == picture.origin);
    // The two aren't always neighbours: pictures left from a while ago can lie between those that are needed now.
    let joined = |drift: &'a Arc<Drift>| {
        let from = like().filter(|p| p.ms <= ms).find(|p| like().any(|to| to.ms > ms && drift.joins(p, to)))?;
        Some((from, like().find(|p| drift.joins(from, p))?, drift))
    };
    let way = || {
        let (from, to, drift) = satellite.drifts.iter().filter_map(joined).min_by_key(|(from, to, drift)| (to.ms - from.ms, drift.rough))?;
        let share = (ms - from.ms) as f32 / (to.ms - from.ms) as f32;
        Some(Shown { picture: from, onward: (share > 0.0).then_some(Onward { to, drift, share }) })
    };
    way().unwrap_or(Shown { picture, onward: None })
}

impl State {
    /// Shows a kind of picture, turning the clouds on.
    pub fn show_clouds(&mut self, kind: Kind) {
        self.layers.clouds = kind;
        self.layers.satellite |= !self.is_satellite_view();
        self.steer_satellite();
    }

    /// Goes on to the next kind of picture. With the clouds off, it brings back the last one.
    pub fn next_clouds(&mut self) {
        let kind = self.layers.clouds;
        self.show_clouds(if self.layers.satellite || self.is_satellite_view() { kind.next() } else { kind });
    }

    /// The layer is on. Over a forecast it stays hidden: no satellite has seen the hours to come.
    pub fn wants_clouds(&self) -> bool {
        self.is_satellite_view() || self.layers.satellite && !self.forecast.on
    }

    /// The time the clouds should match.
    fn clouds_ms(&self) -> i64 {
        self.shown_ms().or(self.playback.at).unwrap_or_else(now_ms)
    }

    /// The time they say how old they are at: the scan's, or now for the newest by themselves.
    fn clouds_due_ms(&self) -> i64 {
        if self.clouds_lead() && self.is_at_newest() { now_ms() } else { self.clouds_ms() }
    }

    fn satellite_plan(&self) -> Option<&Plan> {
        match &self.satellite.asked {
            Ask::Show(want) => Some(&want.plan),
            _ => None,
        }
    }

    /// The feed can't fetch any more for now, though what it had may still show.
    pub fn are_clouds_failing(&self) -> bool {
        self.satellite.failing
    }

    /// The clouds to draw under what's on show. A playing loop has them glide from picture to picture along with the radar.
    pub fn shown_clouds(&self) -> Option<Shown<'_>> {
        let picture = self.clouds()?;
        let ms = match self.satellite.rest {
            _ if self.is_playing() => self.played_ms(),
            Some((from, since)) => eased(from, picture.ms, since.map_or(0.0, |since| self.now - since)),
            None => return Some(Shown { picture, onward: None }),
        };
        Some(on_the_way(&self.satellite, picture, ms))
    }

    /// The time a playing loop has the clouds at.
    fn played_ms(&self) -> i64 {
        let ms = self.gliding_ms().unwrap_or_else(|| self.clouds_ms());
        match self.satellite.set_off {
            // Unless it starts over from the other end of the hour.
            Some((from, since)) if (ms - from).abs() <= drift::MOST_GAP_MS => eased(from, ms, self.now - since),
            _ => ms,
        }
    }

    /// Has the clouds of a loop that's about to play set off from the picture on show, with no jump.
    pub fn set_off_clouds(&mut self) {
        self.satellite.set_off = self.clouds().map(|picture| (picture.ms, self.now));
    }

    /// Has the clouds of a loop that was just paused come to rest on the nearest picture. Says whether they're moving.
    pub fn rest_clouds(&mut self) -> bool {
        if self.is_playing() {
            self.satellite.set_off = self.satellite.set_off.filter(|(_, since)| self.now - since < REST_SECONDS);
            self.satellite.rest = Some((self.played_ms(), None));
            // With the radar, they move on with its scans.
            return (self.gliding_ms().is_some() || self.satellite.set_off.is_some()) && self.is_in_sight();
        }
        let Some((from, since)) = self.satellite.rest else { return false };
        let since = since.unwrap_or(self.now);
        // The frame on show may have been left for one long before or after.
        let near = self.clouds().is_some_and(|p| (p.ms - from).abs() <= drift::MOST_GAP_MS);
        self.satellite.rest = (near && self.now - since < REST_SECONDS).then_some((from, Some(since)));
        true
    }

    /// The real picture nearest to what's on show.
    fn clouds(&self) -> Option<&Arc<Picture>> {
        if !self.wants_clouds() {
            return None;
        }
        choose(&self.satellite.pictures, self.layers.clouds, self.clouds_ms(), Area::of(self.camera, self.size), self.satellite_plan())
    }

    /// How cloudy it is at the pointer, as a code, if it's over a picture.
    pub fn cloud_at_pointer(&self) -> Option<u16> {
        let at = self.camera.unproject(self.pointer?, self.size);
        Some(self.shown_clouds()?.on_key(at)).filter(|&code| code != NO_DATA)
    }

    pub fn satellite_status(&self) -> Option<Status> {
        /// While more may come, a picture can miss some of the view. Once all has, a gap is there to
        /// stay, and looks like clear sky.
        const MOST_MISSING: [f32; 2] = [0.15, 0.02];
        if !self.wants_clouds() {
            return None;
        }
        let view = Area::of(self.camera, self.size);
        let done = matches!(&self.satellite.asked, Ask::Show(want) if self.satellite.done.as_ref() == Some(want));
        if let Some(picture) = self.clouds() {
            let behind = self.clouds_due_ms() - picture.ms;
            let [missing, dark] = picture.gaps(view);
            return Some(Status::Shown {
                ms: picture.ms,
                behind_ms: (behind.abs() >= NOTABLE_MS).then_some(behind),
                partial: missing > MOST_MISSING[done as usize],
                dark: if dark == 0.0 {
                    Dark::None
                } else if dark + missing > 0.97 {
                    Dark::All
                } else {
                    Dark::Some
                },
                origin: picture.origin,
                between: self.shown_clouds().is_some_and(|c| c.onward.is_some()),
            });
        }
        Some(match () {
            _ if view.meet(*COVERAGE).is_none() && !goes::sees(view) => Status::Beyond,
            _ if !self.is_online() => Status::Offline,
            _ if self.satellite.failing => Status::Failing,
            _ if self.holds_cloud_hour() && !self.is_at_newest() => Status::Held,
            _ if done => Status::NoneThen,
            _ => Status::Loading,
        })
    }

    /// There's nothing more to wait for, for a snapshot.
    pub fn is_satellite_settled(&self) -> bool {
        // A box may have a fresher picture, once it's known where they are.
        let looked = self.satellite.boxes.is_some() || !self.is_at_newest();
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
        self.satellite.showing.store(self.clouds_due_ms(), Ordering::Relaxed);
        let (camera, size, now) = (self.camera, self.size, self.now);
        if self.satellite.view.is_none_or(|(c, s, _)| (c, s) != (camera, size)) {
            self.satellite.view = Some((camera, size, now));
            // An hour of every view on the way would be a lot to ask for.
            self.satellite.looks_back &= !self.is_at_newest() || self.is_playing();
            // Another view is another hour to fetch, but not in the middle of a loop.
            self.satellite.allowed &= self.satellite.looks_back || !self.is_at_newest() || self.is_playing();
        }
        let ask = self.satellite_ask();
        if ask == self.satellite.asked {
            return;
        }
        if ask == Ask::Off {
            (self.satellite.pictures, self.satellite.drifts, self.satellite.done, self.satellite.failing) = (Vec::new(), Vec::new(), None, false);
            (self.satellite.boxes, self.satellite.served, self.satellite.looks_back, self.satellite.allowed) = (None, None, false, false);
        }
        self.satellite.asked = ask.clone();
        self.tell_satellite(ask);
    }

    fn satellite_ask(&mut self) -> Ask {
        if !self.wants_clouds() {
            // Behind rainfall or a forecast they wait, to be back at once.
            return if self.layers.radar { Ask::Off } else { Ask::Paused };
        }
        if self.is_resting() || !self.is_online() || self.size[0] == 0.0 {
            return Ask::Paused;
        }
        let settled = self.satellite.view.is_some_and(|(.., since)| self.now - since >= SETTLE_SECONDS);
        // The past is fetched once someone looks at it.
        let looping = !self.is_at_newest() || self.is_playing() || self.satellite.looks_back;
        if looping && self.holds_cloud_hour() && !self.is_at_newest() {
            return Ask::Paused;
        }
        let looping = looping && !self.holds_cloud_hour();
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
        let times = if self.clouds_lead() {
            Self::cloud_hour(looping)
        } else if looping {
            self.times()
        } else {
            self.shown_ms().into_iter().collect()
        };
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
        if !(self.layers.satellite || self.clouds_lead()) || self.staged {
            return;
        }
        match update {
            Update::Pictures(pictures, done) => (self.satellite.pictures, self.satellite.done, self.satellite.failing) = (pictures, done, false),
            Update::Drifts(drifts) => self.satellite.drifts = drifts,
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
pub mod tests {
    use super::*;
    use goes::Bird;
    use rune::{NetworkKind, NetworkStatus, Tx};

    const SIZE: [f32; 2] = [1280.0, 820.0];
    pub const MINUTE: i64 = 60_000;

    pub fn over(lat: f64, lon: f64, zoom: f64) -> Camera {
        Camera { center: Point::from_lat_lon(lat, lon), zoom }
    }

    fn norman() -> Camera {
        over(35.3, -97.3, 16.0)
    }

    pub fn plan(camera: Camera) -> Plan {
        Plan::around(camera, SIZE, Kind::Infrared, false, &[]).unwrap()
    }

    /// The same code everywhere the satellites' part of a plan reaches.
    pub fn filled(minute: i64, plan: &Plan, code: u16) -> Arc<Picture> {
        let sheet = |w: &Window| Sheet::new(Layer::Main, Ground::Sky(*w), Codes::Deep(vec![code; w.cols * w.rows]));
        Arc::new(Picture { ms: minute * MINUTE, plan: plan.clone(), origin: Origin::Files, rough: false, sheets: plan.windows.iter().map(sheet).collect() })
    }

    fn picture(minute: i64, plan: &Plan) -> Arc<Picture> {
        filled(minute, plan, 100)
    }

    /// Sets the clouds halfway between two pictures ten minutes apart beside the real picture from then, by day, at dusk and by
    /// night: `KIND=true_color cargo test satellite_halfway -- --ignored --nocapture`.
    #[test]
    #[ignore = "asks NOAA's buckets"]
    fn satellite_halfway() {
        const HOUR: i64 = 60 * MINUTE;
        let client = crate::net::Client::patient();
        let kind: Kind = serde_json::from_value(std::env::var("KIND").expect("KIND is set").into()).unwrap();
        let day = (now_ms() - 23 * HOUR).div_euclid(24 * HOUR) * 24 * HOUR;
        let views = [("Tampa", over(27.7, -82.4, 16.6)), ("country", crate::geo::country(SIZE))];
        for (name, camera) in views {
            for (when, ms) in [("night", day + 6 * HOUR), ("day", day + 17 * HOUR), ("dusk", day + 22 * HOUR + 30 * MINUTE)] {
                let plan = Plan::around(camera, SIZE, kind, true, &[]).unwrap();
                let taken = |back: usize| {
                    let sheets = plan.windows.iter().flat_map(|w| {
                        let lists: Vec<_> = goes::sources(kind, w.grain)
                            .into_iter()
                            .map(|s| goes::entries(&String::from_utf8(client.answer(&goes::listing(*w, s, ms).unwrap(), 1 << 20).unwrap().1).unwrap()).unwrap())
                            .collect();
                        let first = lists[0].iter().min_by_key(|e| (e.start_ms - ms - (5 * back as i64 + 6) * MINUTE).abs()).unwrap();
                        let scan: Vec<_> = lists.iter().map(|l| goes::alongside(l, first).unwrap()).collect();
                        goes::fetch(&client, &scan, *w, kind, &goes::Squares::default(), &|| true).unwrap().unwrap()
                    });
                    Arc::new(Picture { ms: ms + 5 * back as i64 * MINUTE, plan: plan.clone(), origin: Origin::Files, rough: false, sheets: sheets.collect() })
                };
                let pictures = crate::feed::parallel(&[0, 1, 2], |&back| Ok(taken(back)));
                let [from, middle, to] = <[_; 3]>::try_from(pictures.into_iter().map(|p| p.unwrap()).collect::<Vec<_>>()).ok().unwrap();
                let start = std::time::Instant::now();
                let drift = Arc::new(Drift::between(&from, &to).unwrap());
                let took = start.elapsed().as_millis();
                let half = Shown { picture: &from, onward: Some(Onward { to: &to, drift: &drift, share: 0.5 }) };
                for layer in [Layer::Main, Layer::Tops] {
                    let (mut off, mut count) = ([0.0f64; 3], 0);
                    for p in Area::of(camera, SIZE).sample(400) {
                        let [real, a, b, glide] = [middle.layer(layer, p), from.layer(layer, p), to.layer(layer, p), half.layer(layer, p)].map(f64::from);
                        if [real, a, b, glide].iter().all(|c| *c > DARK as f64) {
                            count += 1;
                            for (off, guess) in off.iter_mut().zip([glide, (a + b) / 2.0, a]) {
                                *off += (guess - real).powi(2);
                            }
                        }
                    }
                    if count > 0 {
                        let [glide, fade, hold] = off.map(|o| (o / count as f64).sqrt());
                        println!(
                            "{:<11} {name:<8} {when:<6} {layer:?}: off by {glide:.1} gliding, {fade:.1} fading, {hold:.1} standing still; {:.0}% seen, worked out in {took} ms",
                            kind.name(),
                            count as f64 / 1600.0
                        );
                    }
                }
            }
        }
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

    /// Over a radar with a scan at minute 100, the layer on and the map still.
    fn watching() -> State {
        let mut s = State::new();
        (s.size, s.camera, s.now) = (SIZE, norman(), 10.0);
        let mut scan = crate::rotation::example(crate::rotation::Spot { ground_m: 62_000.0, bearing: 228.0 }, 100 * MINUTE);
        scan.start_ms = 100 * MINUTE;
        s.show_example(scan, norman());
        s.product = crate::Product::Velocity;
        assert_eq!(s.shown_ms(), Some(100 * MINUTE));
        s.toggle_layer(crate::layers::Layer::Satellite);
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
        s.toggle_layer(crate::layers::Layer::Satellite);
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
        s.toggle_layer(crate::layers::Layer::Satellite);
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
            let shown = Status::Shown { ms: minute * MINUTE, behind_ms, partial: false, dark: Dark::None, origin: Origin::Files, between: false };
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
    fn a_loop_too_big_for_the_whole_disk_keeps_to_the_states_and_knows_the_live_picture_it_stands_in_for() {
        let of = |zoom: f64, kind: Kind, looping: bool| Plan::around(over(38.0, -97.0, zoom), [1280.0, 820.0], kind, looping, &[]).unwrap();
        let (live, hour) = (of(11.0, Kind::TrueColor, false), of(11.0, Kind::TrueColor, true));
        assert!(hour.stands_in_for(&live) && !live.stands_in_for(&hour) && !hour.stands_in_for(&hour));
        assert!(!hour.stands_in_for(&of(11.0, Kind::Infrared, false)), "never one of another kind");
        assert!(!of(16.0, Kind::TrueColor, true).stands_in_for(&of(16.0, Kind::TrueColor, false)));
    }

    #[test]
    fn clouds_are_carried_only_between_two_pictures_and_never_past_the_newest() {
        let plan = plan(norman());
        let pictures = vec![picture(0, &plan), picture(10, &plan)];
        let drifts = vec![Arc::new(Drift::between(&pictures[0], &pictures[1]).unwrap())];
        let satellite = Satellite { pictures, drifts, ..Satellite::default() };
        let shown = |minute: i64| {
            let shown = on_the_way(&satellite, &satellite.pictures[if minute < 5 { 0 } else { 1 }], minute * MINUTE);
            (shown.picture.ms / MINUTE, shown.onward.map(|on| (on.to.ms / MINUTE, on.share)))
        };
        assert_eq!(shown(6), (0, Some((10, 0.6))));
        assert_eq!([-2, 0, 10, 14].map(shown), [(0, None), (0, None), (10, None), (10, None)]);
        // As when an hour was thinned out after this one had come.
        let left = Satellite {
            pictures: vec![satellite.pictures[0].clone(), picture(5, &plan), satellite.pictures[1].clone()],
            drifts: satellite.drifts.clone(),
            ..Satellite::default()
        };
        for minute in [3, 6] {
            let way = on_the_way(&left, &left.pictures[1], minute * MINUTE).onward.expect("one between them doesn't stop them");
            assert!(way.to.ms == 10 * MINUTE && (way.share - minute as f32 / 10.0).abs() < 1e-6);
        }
        let unknown = Satellite { pictures: satellite.pictures.clone(), ..Satellite::default() };
        assert!(on_the_way(&unknown, &unknown.pictures[1], 6 * MINUTE).onward.is_none(), "the nearest one, if it's not known how they moved");
    }

    #[test]
    fn a_paused_loop_comes_to_rest_on_a_real_picture_with_its_own_time() {
        let mut s = watching();
        let plan = wanted(&s).unwrap().plan;
        let pictures = vec![picture(94, &plan), picture(104, &plan)];
        s.satellite.drifts = vec![Arc::new(Drift::between(&pictures[0], &pictures[1]).unwrap())];
        s.satellite.pictures = pictures;
        s.set_off_clouds();
        s.playback.next_frame = Some(s.now + 1.0);
        assert!(s.rest_clouds() && s.shown_clouds().unwrap().onward.is_none(), "they set off from the real picture");
        s.now += REST_SECONDS * 1.01;
        assert!(!s.rest_clouds(), "they move on with the radar's scans");
        assert!((s.shown_clouds().unwrap().onward.unwrap().share - 0.6).abs() < 1e-6);
        s.playback.next_frame = None;
        assert!(s.rest_clouds() && (s.shown_clouds().unwrap().onward.unwrap().share - 0.6).abs() < 1e-6, "with no jump");
        s.now += REST_SECONDS / 2.0;
        assert!(s.rest_clouds() && (0.7..0.9).contains(&s.shown_clouds().unwrap().onward.unwrap().share));
        s.now += REST_SECONDS;
        s.rest_clouds();
        assert!(!s.rest_clouds() && s.shown_clouds().unwrap().onward.is_none());
        assert!(matches!(s.satellite_status(), Some(Status::Shown { ms, between: false, .. }) if ms == 104 * MINUTE));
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
        assert!(matches!(s.satellite_status(), Some(Status::Shown { .. })) && !s.is_satellite_settled());
        s.hear_satellite(Update::Pictures(vec![filled(98, &plan, 90)], None));
        assert!(s.is_satellite_settled());
        assert!(plan.starts_rough(13), "an hour's worth");
        assert!(!self::plan(norman()).starts_rough(13), "infrared has no finer pixels to wait for");
    }

    #[test]
    fn a_box_over_the_view_is_used_once_found_and_let_go_when_it_moves() {
        let mut s = watching();
        s.satellite.pictures = vec![picture(98, &wanted(&s).unwrap().plan)];
        assert!(!s.is_satellite_settled(), "there may be a fresher one");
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
        s.toggle_layer(crate::layers::Layer::Satellite);
        assert_eq!(s.satellite.boxes, None, "they're looked for again next time");
    }

    #[test]
    fn by_night_infrared_fills_in_for_the_kinds_that_have_it() {
        let mut s = watching();
        s.show_clouds(Kind::TrueColor);
        let plan = wanted(&s).unwrap().plan;
        let mut night = Arc::into_inner(filled(98, &plan, DARK)).unwrap();
        let tops: Vec<Sheet> = plan
            .windows
            .iter()
            .map(|w| w.at_grain(goes::COARSE))
            .map(|w| Sheet::new(Layer::Tops, Ground::Sky(w), Codes::Deep(vec![900; w.cols * w.rows])))
            .collect();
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
