//! The GOES satellites' own files, in NOAA's public buckets, and where each pixel lies on the ground.
//!
//! A satellite keeps still above the equator and sees the Earth as a ball, so its pictures bend. The
//! bend is fixed and published, in the GOES-R Product Definition and User's Guide, volume 5. The
//! shader undoes it for each pixel on the screen, and this does the same sums to choose what to fetch.
//! Pixels are kept as the satellite took them, so nothing is blurred on the way.

use std::collections::{BTreeSet, HashMap};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use crate::feed::{parallel, tags};
use crate::geo::Point;
use crate::net::{Client, Result};

use super::hdf5;
use super::kind::{DARK, Kind, NO_DATA, Scale};
use super::sunlight::{self, Sunlight, even};
use super::{Area, Codes, Ground, Layer, Sheet};

/// The Earth's radius at the equator and the poles, and the satellites' distance from its centre, in metres.
const EQUATOR_M: f64 = 6_378_137.0;
const POLE_M: f64 = 6_356_752.314_14;
const ORBIT_M: f64 = 42_164_160.0;
/// The height the files say the satellites are at, above the equator.
pub const HEIGHT_M: f64 = 35_786_023.0;
/// The lowest a satellite may be in the sky, as the sine of its angle up. Below this, pixels are
/// smeared over 10 km and tall clouds hide what's behind them. The shader has the same.
const LOWEST: f64 = 0.17;

/// The finest pixel, in radians. Channel 2 has these. Channels 1 and 3 have pixels twice as wide, and
/// the rest four times.
const FINE: f64 = 14e-6;
pub const COARSE: usize = 4;
/// The same on the ground under the satellite, in metres.
const FINE_M: f64 = 500.0;

/// How far into the west GOES-West takes over from GOES-East, as an angle from GOES-West: all its own
/// up to the first, mixed up to the second. Its picture of the lower 48 states ends just past there.
/// The shader has the same.
const WEST_ENDS: [f64; 2] = [0.058, 0.066];

/// Squares fetched for one picture, at about 75 KB each whatever they measure, and for each of an hour's.
/// Past this a view gets pixels twice as wide.
const MOST_SQUARES: usize = 640;
const MOST_SQUARES_IN_LOOP: usize = crate::limits::HERE.squares_in_loop;
/// The most for each of an hour's pictures of all a satellite sees, which has no wider pixels to turn to. Past this a
/// loop shows only what comes every five minutes: the lower 48 states and the ocean to Hawaii.
const MOST_OF_DISK_IN_LOOP: usize = crate::limits::HERE.squares_of_disk_in_loop;
/// The most pixels across or down that every Mac's graphics can hold.
const MOST_SIDE: usize = 8192;
/// How far a picture reaches, against the view, and at most how far past it, and at least how far from
/// its centre.
const REACH: f64 = 1.2;
const MOST_PAST_M: f64 = 150_000.0;
const LEAST_REACH_M: f64 = 90_000.0;

/// The most to ask for at once, and the largest gap worth fetching to save asking twice.
const MOST_RUN: usize = 1 << 20;
const MOST_GAP: u64 = 24 << 10;
/// How many pieces of a file to ask for at a time.
const ASKERS: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bird {
    East,
    West,
}

/// How much of the Earth a file covers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sector {
    /// The lower 48 states from the east, and the Pacific to Hawaii from the west, every five minutes.
    States,
    /// All a satellite sees, every ten.
    Disk,
    /// One of the two boxes about 1000 km across that each satellite scans every minute, wherever
    /// forecasters point it. `at` counts the finest pixels east and south from the disk's corner.
    Storm { number: u8, at: [u16; 2] },
}

/// A box a satellite is scanning now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StormBox {
    pub bird: Bird,
    pub number: u8,
    pub at: [u16; 2],
}

impl Bird {
    pub const ALL: [Bird; 2] = [Bird::East, Bird::West];

    pub fn lon(self) -> f64 {
        match self {
            Bird::East => -75.0,
            Bird::West => -137.0,
        }
    }

    fn number(self) -> u8 {
        match self {
            Bird::East => 19,
            Bird::West => 18,
        }
    }

    /// The angles east and north, in radians, at which the satellite sees a place.
    pub fn sees(self, p: Point) -> Option<[f64; 2]> {
        let (lat, east) = (p.lat().to_radians(), (p.lon() - self.lon()).to_radians());
        let inner = ((POLE_M / EQUATOR_M).powi(2) * lat.tan()).atan();
        let radius = POLE_M / (1.0 - (1.0 - (POLE_M / EQUATOR_M).powi(2)) * inner.cos().powi(2)).sqrt();
        let [x, y, z] = [ORBIT_M - radius * inner.cos() * east.cos(), radius * inner.cos() * east.sin(), radius * inner.sin()];
        let away = (x * x + y * y + z * z).sqrt();
        let up = (x * lat.cos() * east.cos() - y * lat.cos() * east.sin() - z * lat.sin()) / away;
        (up > LOWEST).then(|| [(y / away).asin(), (z / x).atan()])
    }

    /// The place at an angle, as latitude and longitude in degrees.
    fn ground([x, y]: [f64; 2], lon: f64) -> Option<[f64; 2]> {
        let flat = (EQUATOR_M / POLE_M).powi(2);
        let a = x.sin().powi(2) + x.cos().powi(2) * (y.cos().powi(2) + flat * y.sin().powi(2));
        let b = -2.0 * ORBIT_M * x.cos() * y.cos();
        let c = ORBIT_M * ORBIT_M - EQUATOR_M * EQUATOR_M;
        let under = b * b - 4.0 * a * c;
        if under < 0.0 {
            return None;
        }
        let away = (-b - under.sqrt()) / (2.0 * a);
        let [px, py, pz] = [ORBIT_M - away * x.cos() * y.cos(), away * x.sin(), away * x.cos() * y.sin()];
        Some([(flat * pz / px.hypot(py)).atan().to_degrees(), lon + py.atan2(px).to_degrees()])
    }

    /// This satellite's share of the picture at a place.
    fn share(self, p: Point) -> f64 {
        if self == Bird::West { west(p) } else { 1.0 - west(p) }
    }
}

/// The place on the ground at some pixels right and down from a window's corner.
#[cfg(test)]
pub fn place_at(window: Window, [x, y]: [f64; 2]) -> Point {
    let [left, top] = window.corner();
    let [lat, lon] = Bird::ground([left + x * window.step(), top - y * window.step()], window.bird.lon()).expect("on the Earth");
    Point::from_lat_lon(lat, lon)
}

/// GOES-West's share of the picture at a place.
fn west(p: Point) -> f64 {
    let Some([x, _]) = Bird::West.sees(p) else { return 0.0 };
    let t = ((WEST_ENDS[1] - x) / (WEST_ENDS[1] - WEST_ENDS[0])).clamp(0.0, 1.0);
    if Bird::East.sees(p).is_none() { 1.0 } else { t * t * (3.0 - 2.0 * t) }
}

/// The finest pixels across and down a sector, the pixels in each square of a file, whatever their size,
/// and the angles at the sector's north-west corner.
struct Shape {
    size: [usize; 2],
    square: usize,
    corner: [f64; 2],
}

const DISK_CORNER: [f64; 2] = [-0.151_872, 0.151_872];

fn shape(bird: Bird, sector: Sector) -> Shape {
    match (sector, bird) {
        (Sector::States, Bird::East) => Shape { size: [10_000, 6_000], square: 250, corner: [-0.101_36, 0.128_24] },
        (Sector::States, Bird::West) => Shape { size: [10_000, 6_000], square: 250, corner: [-0.07, 0.128_24] },
        (Sector::Disk, _) => Shape { size: [21_696, 21_696], square: 226, corner: DISK_CORNER },
        (Sector::Storm { at, .. }, _) => {
            Shape { size: [2_000, 2_000], square: 250, corner: [DISK_CORNER[0] + at[0] as f64 * FINE, DISK_CORNER[1] - at[1] as f64 * FINE] }
        }
    }
}

/// The part of one satellite's picture to fetch: whole squares, counted in its own pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Window {
    pub bird: Bird,
    pub sector: Sector,
    /// How many of the finest pixels go across one of its own: 1, 2 or 4.
    pub grain: usize,
    pub col: usize,
    pub row: usize,
    pub cols: usize,
    pub rows: usize,
}

impl Window {
    /// The angle across one pixel.
    pub fn step(self) -> f64 {
        FINE * self.grain as f64
    }

    /// The angles at its north-west corner.
    pub fn corner(self) -> [f64; 2] {
        let [x, y] = shape(self.bird, self.sector).corner;
        [x + self.col as f64 * self.step(), y - self.row as f64 * self.step()]
    }

    /// Where a place is in it, in pixels right and down from its corner, even if that's outside.
    pub fn cell(self, p: Point) -> Option<[f64; 2]> {
        let ([x, y], [left, top]) = (self.bird.sees(p)?, self.corner());
        Some([(x - left) / self.step(), (top - y) / self.step()])
    }

    fn square(self) -> usize {
        shape(self.bird, self.sector).square
    }

    pub fn squares(self) -> usize {
        self.cols * self.rows / self.square().pow(2)
    }

    /// The squares in it, by row and column in the whole sector.
    fn places(self) -> impl Iterator<Item = (usize, usize)> {
        let side = self.square();
        (self.row / side..(self.row + self.rows) / side).flat_map(move |r| (self.col / side..(self.col + self.cols) / side).map(move |c| (r, c)))
    }

    /// Whether it has the ground of another, in pixels of any size.
    pub fn covers(self, inner: Self) -> bool {
        let edges = |w: Self| [w.col, w.row, w.col + w.cols, w.row + w.rows].map(|v| v * w.grain);
        let (a, b) = (edges(self), edges(inner));
        (self.bird, self.sector) == (inner.bird, inner.sector) && a[0] <= b[0] && a[1] <= b[1] && a[2] >= b[2] && a[3] >= b[3]
    }

    /// The whole squares of wider pixels that have all its ground.
    pub fn at_grain(self, grain: usize) -> Self {
        let Shape { size, square, .. } = shape(self.bird, self.sector);
        let widen = |from: usize, count: usize, most: usize| {
            let wide = square * grain;
            let (first, end) = (from * self.grain / wide, ((from + count) * self.grain).div_ceil(wide).min(most / wide));
            (first * square, (end - first) * square)
        };
        let ((col, cols), (row, rows)) = (widen(self.col, self.cols, size[0]), widen(self.row, self.rows, size[1]));
        Self { grain, col, row, cols, rows, ..self }
    }

    /// How far down the whole sector its middle is, which is how far through the scan it was taken.
    fn down(self) -> f64 {
        let whole = shape(self.bird, self.sector).size[1] / self.grain;
        (self.row as f64 + self.rows as f64 / 2.0) / whole as f64
    }

    /// The whole squares around some places, those of them its satellite gives.
    fn around(bird: Bird, sector: Sector, grain: usize, points: &[Point]) -> Option<Self> {
        let Shape { size, square, .. } = shape(bird, sector);
        let all = size.map(|s| s / grain);
        let whole = Self { bird, sector, grain, col: 0, row: 0, cols: all[0], rows: all[1] };
        // A box is only used where it has the whole view.
        let gives = |p: &&Point| matches!(sector, Sector::Storm { .. }) || bird.share(**p) > 0.0;
        let cells: Vec<[f64; 2]> = points.iter().filter(gives).filter_map(|p| whole.cell(*p)).collect();
        let inside = |c: &[f64; 2]| (0..2).all(|i| (0.0..all[i] as f64).contains(&c[i]));
        if !cells.iter().any(inside) {
            return None;
        }
        let [across, down] = [0, 1].map(|i| {
            // Room for the smoothing between pixels.
            let low = cells.iter().map(|c| c[i]).fold(f64::MAX, f64::min) - 3.0;
            let high = cells.iter().map(|c| c[i]).fold(f64::MIN, f64::max) + 3.0;
            let [first, last] = [low, high].map(|v| v.clamp(0.0, all[i] as f64 - 1.0) as usize / square);
            (first * square, (last + 1 - first) * square)
        });
        Some(Self { col: across.0, cols: across.1, row: down.0, rows: down.1, ..whole })
    }

    /// The squares of a source that have something to show at a time.
    fn needed(self, source: Source, kind: Kind, ms: i64) -> BTreeSet<(usize, usize)> {
        // By night only infrared has anything to show, and by day a true colour picture doesn't need it.
        let shows = |at: &(usize, usize)| match kind {
            Kind::Infrared | Kind::WaterVapor => true,
            _ if source.is_light() => self.light(ms, *at).range()[1] >= sunlight::LOWEST,
            Kind::StormTops => true,
            _ => self.light(ms, *at).range()[0] < sunlight::DIMS * 1.1,
        };
        self.places().filter(|at| self.gives(*at) && shows(at)).collect()
    }

    /// Whether any of a square is on show. Where the other satellite has all of the picture, this one's isn't.
    fn gives(self, (row, col): (usize, usize)) -> bool {
        const ACROSS: usize = 4;
        if matches!(self.sector, Sector::Storm { .. }) {
            return true;
        }
        let ([left, top], step) = (shape(self.bird, self.sector).corner, self.step() * self.square() as f64);
        let along = |at: usize, i: usize| (at as f64 + i as f64 / ACROSS as f64) * step;
        let mut places = (0..(ACROSS + 1) * (ACROSS + 1))
            .filter_map(|i| Bird::ground([left + along(col, i % (ACROSS + 1)), top - along(row, i / (ACROSS + 1))], self.bird.lon()));
        places.any(|[lat, lon]| self.bird.share(Point::from_lat_lon(lat, lon)) > 0.0)
    }

    /// The sun over one of its squares, and the air's own light there.
    fn light(self, ms: i64, (row, col): (usize, usize)) -> Sunlight {
        let ([left, top], step) = (shape(self.bird, self.sector).corner, self.step() * self.square() as f64);
        Sunlight::hazy(ms, self.bird.lon(), |across, down| {
            Bird::ground([left + (col as f64 + across) * step, top - (row as f64 + down) * step], self.bird.lon())
        })
    }
}

/// Places spread evenly over an area, out to its edges.
fn spread(area: Area) -> Vec<Point> {
    const ACROSS: usize = 16;
    let along = |from: f64, to: f64, i: usize| from + (to - from) * i as f64 / ACROSS as f64;
    let rows = (0..=ACROSS).map(|r| along(area.min.y, area.max.y, r));
    rows.flat_map(|y| (0..=ACROSS).map(move |c| Point { x: along(area.min.x, area.max.x, c), y })).collect()
}

/// The sector to use for a view: the one that comes oftener, unless it misses most of what could be seen.
fn sector(points: &[Point]) -> Option<Sector> {
    let covered = |sector: Sector| {
        let within = |bird: Bird, p: Point| {
            let ([x, y], Shape { size, corner, .. }) = (bird.sees(p)?, shape(bird, sector));
            let inside = (0.0..size[0] as f64).contains(&((x - corner[0]) / FINE)) && (0.0..size[1] as f64).contains(&((corner[1] - y) / FINE));
            inside.then_some(())
        };
        points.iter().filter(|p| Bird::ALL.iter().any(|b| within(*b, **p).is_some())).count()
    };
    let (states, disk) = (covered(Sector::States), covered(Sector::Disk));
    match disk {
        0 => None,
        _ if states * 2 >= disk => Some(Sector::States),
        _ => Some(Sector::Disk),
    }
}

/// What a view asks of a picture.
#[derive(Clone, Copy, Debug)]
pub struct Look<'a> {
    pub view: Area,
    pub kind: Kind,
    /// How much ground a pixel of the screen covers, in metres.
    pub pixel_m: f64,
    /// An hour's pictures are wanted, which may each have less detail than one alone.
    pub looping: bool,
    /// The boxes scanned every minute, as far as is known.
    pub boxes: &'a [StormBox],
}

/// The files that suit a view, and how wide their pixels should be.
fn suited(look: &Look<'_>, around: &[Point]) -> Option<(Option<StormBox>, Sector, usize)> {
    let sector = sector(around)?;
    let storm = look.boxes.iter().copied().find(|b| b.holds(look.view));
    let coarse = |sector: Sector| windows_over(around, None, sector, COARSE);
    let too_much =
        look.looping && sector == Sector::Disk && cost(&coarse(Sector::Disk), look.kind) > MOST_OF_DISK_IN_LOOP && !coarse(Sector::States).is_empty();
    let sector = storm.map_or(if too_much { Sector::States } else { sector }, |b| b.sector());
    if !look.kind.needs_sun() {
        return Some((storm, sector, COARSE));
    }
    // As fine as the screen's own pixels. Seen from the side they cover more ground: 2.3 km by 3 over the
    // middle of the states, for those of 2.
    let wide = look.pixel_m / (FINE_M * 1.15);
    let mut grain = if wide < 2.0 {
        1
    } else if wide < 4.0 {
        2
    } else {
        COARSE
    };
    let most = if look.looping { MOST_SQUARES_IN_LOOP } else { MOST_SQUARES };
    let fits = |grain: usize| {
        let windows = windows_over(around, storm, sector, grain);
        cost(&windows, look.kind) <= most && windows.iter().all(|w| w.cols.max(w.rows) <= MOST_SIDE)
    };
    while grain < COARSE && !fits(grain) {
        grain *= 2;
    }
    Some((storm, sector, grain))
}

/// The squares some windows of a picture take, from every file it's made from. By day it can be fewer.
pub fn cost(windows: &[Window], kind: Kind) -> usize {
    windows.iter().flat_map(|w| sources(kind, w.grain).into_iter().map(|s| w.at_grain(s.grain).squares())).sum()
}

/// The squares of them that have something to show at a time.
pub fn shown(windows: &[Window], kind: Kind, ms: i64) -> usize {
    windows.iter().flat_map(|w| sources(kind, w.grain).into_iter().map(move |s| w.at_grain(s.grain).needed(s, kind, ms).len())).sum()
}

fn windows_over(points: &[Point], storm: Option<StormBox>, sector: Sector, grain: usize) -> Vec<Window> {
    Bird::ALL.into_iter().filter(|b| storm.is_none_or(|s| s.bird == *b)).filter_map(|b| Window::around(b, sector, grain, points)).collect()
}

/// A view with some ground around it.
fn beyond(view: Area) -> Area {
    let center = Point { x: (view.min.x + view.max.x) / 2.0, y: (view.min.y + view.max.y) / 2.0 };
    let [least, past] = [LEAST_REACH_M, MOST_PAST_M].map(|m| m * center.per_metre());
    let [w, h] = [view.max.x - view.min.x, view.max.y - view.min.y].map(|across| (across / 2.0 * REACH).min(across / 2.0 + past).max(least));
    Area { min: Point { x: center.x - w, y: center.y - h }, max: Point { x: center.x + w, y: center.y + h } }
}

/// What to fetch for a view: nothing if no satellite sees it, one part, or one from each satellite.
pub fn windows(look: &Look<'_>) -> Vec<Window> {
    let points = spread(beyond(look.view));
    suited(look, &points).map_or(Vec::new(), |(storm, sector, grain)| windows_over(&points, storm, sector, grain))
}

/// Whether some windows still do for a view, or others should be fetched.
pub fn serve(held: &[Window], look: &Look<'_>) -> bool {
    let Some((storm, sector, grain)) = suited(look, &spread(beyond(look.view))) else { return held.is_empty() };
    // Finer ones than it needs do too, but an hour of them could be too many.
    let fine_enough = |h: &Window| h.grain == grain || h.grain < grain && !look.looping;
    windows_over(&spread(look.view), storm, sector, grain).into_iter().all(|w| held.iter().any(|h| fine_enough(h) && h.covers(w)))
}

/// Whether a satellite sees any of an area.
pub fn sees(view: Area) -> bool {
    sector(&spread(view)).is_some()
}

impl StormBox {
    fn sector(self) -> Sector {
        Sector::Storm { number: self.number, at: self.at }
    }

    /// Whether it has all of a view, from a satellite that sees it well.
    fn holds(self, view: Area) -> bool {
        const EDGE: f64 = 8.0;
        const LEAST_SHARE: f64 = 0.3;
        let Shape { size, .. } = shape(self.bird, self.sector());
        let whole = Window { bird: self.bird, sector: self.sector(), grain: 1, col: 0, row: 0, cols: size[0], rows: size[1] };
        let inside = |v: f64| (EDGE..2_000.0 - EDGE).contains(&v);
        spread(view).into_iter().all(|p| self.bird.share(p) >= LEAST_SHARE && whole.cell(p).is_some_and(|c| c.into_iter().all(inside)))
    }
}

/// Finds where some satellites' boxes are now. One that's gone quiet is left out.
pub fn storm_boxes(client: &Client, birds: &[Bird], now_ms: i64) -> Result<Vec<StormBox>> {
    const HOUR_MS: i64 = 3_600_000;
    const QUIET_MS: i64 = 5 * 60_000;
    let asks: Vec<(Bird, u8)> = birds.iter().flat_map(|b| [(*b, 1), (*b, 2)]).collect();
    let found = parallel(&asks, |&(bird, number)| {
        let window = Window { bird, sector: Sector::Storm { number, at: [0; 2] }, grain: COARSE, col: 0, row: 0, cols: 500, rows: 500 };
        let mut newest = None;
        // A new hour has none for its first minute or two.
        for hour in [now_ms, now_ms - QUIET_MS].map(|ms| ms.div_euclid(HOUR_MS)) {
            if newest.is_none() {
                let (_, body) = client.answer(&listing(window, Source::TOPS, hour * HOUR_MS)?, 1 << 20)?;
                newest = entries(&String::from_utf8(body)?)?.pop();
            }
        }
        let Some(newest) = newest.filter(|e| now_ms - e.start_ms < QUIET_MS) else { return Ok(None) };
        let url = format!("{}{}", bucket(bird), newest.key);
        let mut file = hdf5::File::open(|from, len| client.range(&url, from, len))?;
        Ok(place(&mut file)?.map(|at| StormBox { bird, number, at }))
    });
    Ok(found.into_iter().collect::<Result<Vec<_>>>()?.into_iter().flatten().collect())
}

/// Where a file's picture starts, in the finest pixels from the disk's corner, if it's in step with them.
fn place<F: Fn(u64, usize) -> Result<Vec<u8>>>(file: &mut hdf5::File<F>) -> Result<Option<[u16; 2]>> {
    let mut at = [0; 2];
    for (i, (name, way)) in [("x", 1.0), ("y", -1.0)].into_iter().enumerate() {
        let [step, first] = file.attributes(name, ["scale_factor", "add_offset"])?;
        let pixels = (first - step / 2.0 - DISK_CORNER[i]) * way / FINE;
        if !(0.0..=21_696.0 - 2_000.0).contains(&pixels.round()) || (pixels - pixels.round()).abs() > 0.1 {
            return Ok(None);
        }
        at[i] = pixels.round() as u16;
    }
    Ok(Some(at))
}

/// One channel's pixels, and the kind of file they're in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Source {
    channel: u8,
    grain: usize,
    /// It's in the file with every channel, each averaged to the widest pixels.
    many: bool,
}

impl Source {
    const TOPS: Self = Self::one(13, COARSE);

    const fn one(channel: u8, grain: usize) -> Self {
        Self { channel, grain, many: false }
    }

    const fn many(channel: u8) -> Self {
        Self { channel, grain: COARSE, many: true }
    }

    fn is_light(self) -> bool {
        self.channel < 7
    }

    fn name(self) -> String {
        if self.many { format!("CMI_C{:02}", self.channel) } else { "CMI".to_owned() }
    }
}

/// What a picture is made from. Red, channel 2, or what's as good comes first: the times are its own.
///
/// It comes only at 0.5 km, and at 2 km in the file with every channel. Between them, channel 3's detail at
/// 1 km goes on the 2 km red. Set beside true red over the whole country, that's more than twice as near as the
/// 2 km red alone, for a quarter of the download.
pub fn sources(kind: Kind, grain: usize) -> Vec<Source> {
    let red: &[Source] = match grain {
        1 => &[Source::one(2, 1)],
        2 => &[Source::one(3, 2), Source::many(2)],
        _ => &[Source::many(2)],
    };
    let tops = if grain == 1 { Source::TOPS } else { Source::many(13) };
    match kind {
        Kind::Infrared => vec![Source::TOPS],
        Kind::WaterVapor => vec![Source::one(9, COARSE)],
        Kind::Visible => red.to_vec(),
        Kind::StormTops => [red, &[tops]].concat(),
        Kind::TrueColor if grain == COARSE => vec![Source::many(2), Source::many(1), Source::many(3), tops],
        // Eyes see less detail in colour than in light and shade.
        Kind::TrueColor if grain == 2 => [red, &[Source::many(1), tops]].concat(),
        Kind::TrueColor => vec![Source::one(2, 1), Source::one(1, 2), Source::one(3, 2), tops],
    }
}

/// One file in a bucket.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub key: String,
    pub start_ms: i64,
    pub end_ms: i64,
}

impl Entry {
    /// When the satellite took the ground in a window. It scans from north to south.
    pub fn ms(&self, window: Window) -> i64 {
        self.start_ms + ((self.end_ms - self.start_ms) as f64 * window.down()) as i64
    }

    /// Reads a name such as `..._s20263601636175_e20263601638549_c20263601639004.nc`: the start, the
    /// end, and when the file was made, each to a tenth of a second.
    fn read(key: &str) -> Option<Self> {
        let safe = |c: u8| c.is_ascii_alphanumeric() || b"/_-.".contains(&c);
        if !key.bytes().all(safe) || key.contains("..") || !key.ends_with(".nc") {
            return None;
        }
        let name = key.rsplit('/').next()?;
        let time = |mark: &str| {
            let digits = name.split(mark).nth(1)?.get(..14).filter(|d| d.bytes().all(|b| b.is_ascii_digit()))?;
            let date = jiff::civil::Date::strptime("%Y%j", &digits[..7]).ok()?;
            let part = |from: usize, to: usize| digits[from..to].parse::<i8>().ok();
            let hour = jiff::civil::Time::new(part(7, 9)?, 0, 0, 0).ok()?;
            let at = date.to_datetime(hour).to_zoned(jiff::tz::TimeZone::UTC).ok()?.timestamp().as_millisecond();
            Some(at + digits[9..11].parse::<i64>().ok()? * 60_000 + digits[11..].parse::<i64>().ok()? * 100)
        };
        let (start_ms, end_ms) = (time("_s")?, time("_e")?);
        // The longest scan takes ten minutes.
        (0..=20 * 60_000).contains(&(end_ms - start_ms)).then(|| Self { key: key.to_owned(), start_ms, end_ms })
    }
}

fn bucket(bird: Bird) -> String {
    format!("https://noaa-goes{}.s3.amazonaws.com/", bird.number())
}

/// Files are listed by the hour: where to ask for one hour's of a source that a window can come from.
pub fn listing(window: Window, source: Source, hour_ms: i64) -> Result<String> {
    let hour = jiff::Timestamp::from_millisecond(hour_ms)?.strftime("%Y/%j/%H");
    let (folder, part) = match window.sector {
        Sector::States => ("C", String::new()),
        Sector::Disk => ("F", String::new()),
        Sector::Storm { number, .. } => ("M", number.to_string()),
    };
    let (product, channel) = if source.many { ("MCMIP", String::new()) } else { ("CMIP", format!("C{:02}", source.channel)) };
    let number = window.bird.number();
    Ok(format!(
        "{}?list-type=2&max-keys=100&prefix=ABI-L2-{product}{folder}/{hour}/OR_ABI-L2-{product}{folder}{part}-M6{channel}_G{number}_",
        bucket(window.bird)
    ))
}

/// The file of another source from the same scan. They start within a second of each other.
pub fn alongside<'a>(files: &'a [Entry], scan: &Entry) -> Option<&'a Entry> {
    const APART_MS: i64 = 15_000;
    files.iter().find(|e| (e.start_ms - scan.start_ms).abs() < APART_MS)
}

/// The files in a listing, oldest first.
pub fn entries(xml: &str) -> Result<Vec<Entry>> {
    if !xml.contains("<ListBucketResult") {
        return Err("no list of satellite files".into());
    }
    let mut entries: Vec<Entry> = tags(xml, "Key").filter_map(Entry::read).collect();
    entries.sort_by_key(|e| e.start_ms);
    Ok(entries)
}

/// The ranges to ask for to get some squares: neighbours together, but never too much at once.
fn runs(chunks: &[hdf5::Chunk]) -> Vec<&[hdf5::Chunk]> {
    let end = |c: &hdf5::Chunk| c.from + c.len as u64;
    let (mut runs, mut first) = (Vec::new(), 0);
    for i in 1..=chunks.len() {
        let apart =
            i == chunks.len() || chunks[i].from.saturating_sub(end(&chunks[i - 1])) > MOST_GAP || end(&chunks[i]) - chunks[first].from > MOST_RUN as u64;
        if apart && first < i {
            runs.push(&chunks[first..i]);
            first = i;
        }
    }
    runs
}

/// Which square of which file, by the file's key, the channel, and the square's row and column.
type Spot = (String, u8, (usize, usize));

/// A square as it came, still compressed, and how to read it.
#[derive(Clone)]
struct Packed {
    grid: hdf5::Grid,
    bytes: Arc<Vec<u8>>,
}

/// The squares fetched lately, so that moving the map, or choosing another kind of picture, fetches only
/// what's new. They're kept compressed, which takes about half the room.
#[derive(Default)]
pub struct Squares(Mutex<Kept>);

#[derive(Default)]
struct Kept {
    squares: HashMap<Spot, Packed>,
    /// Oldest first.
    order: std::collections::VecDeque<Spot>,
    bytes: usize,
}

impl Squares {
    const MOST_BYTES: usize = crate::limits::HERE.cloud_squares;

    fn get(&self, spot: &Spot) -> Option<Packed> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).squares.get(spot).cloned()
    }

    fn keep(&self, spot: Spot, square: Packed) {
        let mut kept = self.0.lock().unwrap_or_else(|e| e.into_inner());
        kept.bytes += square.bytes.len();
        if let Some(old) = kept.squares.insert(spot.clone(), square) {
            kept.bytes -= old.bytes.len();
        } else {
            kept.order.push_back(spot);
        }
        while kept.bytes > Self::MOST_BYTES {
            let Some(oldest) = kept.order.pop_front() else { break };
            kept.bytes -= kept.squares.remove(&oldest).map_or(0, |s| s.bytes.len());
        }
    }

    pub fn clear(&self) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = Kept::default();
    }
}

/// One channel's numbers over a window, as the file has them.
struct Raw {
    window: Window,
    values: Vec<u16>,
    scale: f32,
    offset: f32,
}

/// Raw numbers have 12 bits. Any more marks a gap.
const VALUES: u16 = 1 << 12;

impl Raw {
    /// The measurement at a pixel, counted from the sector's corner.
    fn at(&self, col: usize, row: usize) -> Option<f32> {
        let (c, r) = (col.checked_sub(self.window.col)?, row.checked_sub(self.window.row)?);
        if c >= self.window.cols || r >= self.window.rows {
            return None;
        }
        let v = self.values[r * self.window.cols + c];
        (v < VALUES).then_some(v as f32 * self.scale + self.offset)
    }
}

/// Fetches a window's part of a scan, or `None` if it stops being `wanted`. `scan` has the file of each of
/// the kind's sources.
pub fn fetch(
    client: &Client,
    scan: &[&Entry],
    window: Window,
    kind: Kind,
    squares: &Squares,
    wanted: &(impl Fn() -> bool + Sync),
) -> Result<Option<Vec<Sheet>>> {
    let get = |key: &str, from: u64, len: usize| client.range(&format!("{}{key}", bucket(window.bird)), from, len);
    read(&get, scan, window, kind, squares, wanted)
}

fn read(
    get: &(impl Fn(&str, u64, usize) -> Result<Vec<u8>> + Sync),
    scan: &[&Entry],
    window: Window,
    kind: Kind,
    squares: &Squares,
    wanted: &(impl Fn() -> bool + Sync),
) -> Result<Option<Vec<Sheet>>> {
    let sources = sources(kind, window.grain);
    if scan.len() != sources.len() {
        return Err("a part of the picture is missing".into());
    }
    let ms = scan[0].ms(window);
    let mut raws = Vec::new();
    for (&source, entry) in sources.iter().zip(scan) {
        let part = window.at_grain(source.grain);
        let places = part.needed(source, kind, ms);
        let Some(raw) = raw(|from, len| get(&entry.key, from, len), entry, source, part, &places, squares, wanted)? else { return Ok(None) };
        raws.push((source, raw));
    }
    let of = |channel: u8| raws.iter().find(|r| r.0.channel == channel).map(|r| &r.1).ok_or("a part of the picture is missing");
    if !kind.needs_sun() {
        return Ok(Some(vec![cold(&raws[0].1, kind.scale(), Layer::Main)]));
    }
    let red = Red::of(window.grain, of(if window.grain == 2 { 3 } else { 2 })?, of(2)?);
    let mut sheets = vec![bright(&red, window, ms, kind)?];
    if kind == Kind::TrueColor {
        sheets.push(tints(&red, of(1)?, of(3)?, window, ms)?);
    }
    if kind.has_night() {
        sheets.push(cold(of(13)?, Scale::Tops, Layer::Tops));
    }
    Ok(Some(sheets))
}

/// Gets some squares of a file, or `None` if they stop being wanted.
fn raw(
    get: impl Fn(u64, usize) -> Result<Vec<u8>> + Sync,
    entry: &Entry,
    source: Source,
    window: Window,
    places: &BTreeSet<(usize, usize)>,
    squares: &Squares,
    wanted: &(impl Fn() -> bool + Sync),
) -> Result<Option<Raw>> {
    let spot = |at: (usize, usize)| (entry.key.clone(), source.channel, at);
    let mut have: Vec<((usize, usize), Packed)> = places.iter().filter_map(|&at| Some((at, squares.get(&spot(at))?))).collect();
    let missing: BTreeSet<_> = places.iter().copied().filter(|at| !have.iter().any(|h| h.0 == *at)).collect();
    if !missing.is_empty() {
        if !wanted() {
            return Ok(None);
        }
        let mut file = hdf5::File::open(&get)?;
        let grid = file.grid(&source.name())?;
        check(&mut file, &grid, window, source)?;
        let chunks = file.chunks(&grid, &missing)?;
        let (runs, next) = (runs(&chunks), AtomicUsize::new(0));
        let askers: Vec<usize> = (0..ASKERS.min(runs.len())).collect();
        let got = parallel(&askers, |_| {
            let mut got = Vec::new();
            while let Some(run) = runs.get(next.fetch_add(1, Ordering::Relaxed)) {
                if !wanted() {
                    return Ok(None);
                }
                let (from, last) = (run[0].from, run[run.len() - 1]);
                let bytes = get(from, (last.from - from) as usize + last.len)?;
                for chunk in *run {
                    let packed = bytes.get((chunk.from - from) as usize..).and_then(|b| b.get(..chunk.len)).ok_or("a square of the picture is cut short")?;
                    let square = Packed { grid: grid.clone(), bytes: Arc::new(packed.to_vec()) };
                    // Damage shows here, before it's kept.
                    square.grid.unpack(&square.bytes)?;
                    squares.keep(spot(chunk.at), square.clone());
                    got.push((chunk.at, square));
                }
            }
            Ok(Some(got))
        });
        for got in got {
            let Some(got) = got? else { return Ok(None) };
            have.extend(got);
        }
    }
    let side = window.square();
    let mut values = vec![u16::MAX; window.cols * window.rows];
    let shares: Vec<_> = have.chunks(have.len().div_ceil(ASKERS).max(1)).collect();
    for unpacked in parallel(&shares, |share| share.iter().map(|(at, square)| Ok((*at, square.grid.unpack(&square.bytes)?))).collect::<Result<Vec<_>>>()) {
        for ((row, col), square) in unpacked? {
            for (r, line) in square.chunks_exact(side).enumerate() {
                values[(row * side - window.row + r) * window.cols + col * side - window.col..][..side].copy_from_slice(line);
            }
        }
    }
    // One satellite can have nothing for a while. That mustn't pass for a picture.
    if !places.is_empty() && values.iter().all(|&v| v >= VALUES) {
        return Err("the picture is blank".into());
    }
    let (scale, offset) = have.first().map_or((0.0, 0.0), |h| (h.1.grid.scale as f32, h.1.grid.offset as f32));
    Ok(Some(Raw { window, values, scale, offset }))
}

/// Refuses a file whose pixels aren't where they're expected, or don't measure what they should.
fn check<F: Fn(u64, usize) -> Result<Vec<u8>>>(file: &mut hdf5::File<F>, grid: &hdf5::Grid, window: Window, source: Source) -> Result<()> {
    let Shape { size, square, corner } = shape(window.bird, window.sector);
    let size = size.map(|s| s / window.grain);
    if [grid.cols, grid.rows] != size || grid.chunk != [square; 2] {
        return Err("the picture is the wrong size".into());
    }
    let [lon, height] = file.attributes("goes_imager_projection", ["longitude_of_projection_origin", "perspective_point_height"])?;
    for (name, edge, way) in [("x", corner[0], 1.0), ("y", corner[1], -1.0)] {
        // These are of the first pixel's centre.
        let [step, first] = file.attributes(name, ["scale_factor", "add_offset"])?;
        let last = first + step * size[0] as f64;
        let off = |a: f64, b: f64| (a - b).abs() > window.step() / 4.0;
        if off(first, edge + way * window.step() / 2.0) || off(last, edge + way * window.step() * (size[0] as f64 + 0.5)) {
            return Err("the picture is of somewhere else".into());
        }
    }
    if (lon - window.bird.lon()).abs() > 0.01 || (height - HEIGHT_M).abs() > 1000.0 {
        return Err("the satellite has moved".into());
    }
    let sane = match source.is_light() {
        true => (1e-5..1e-2).contains(&grid.scale) && grid.offset.abs() < 0.1,
        false => (1e-3..1.0).contains(&grid.scale) && (0.0..300.0).contains(&grid.offset),
    };
    if sane { Ok(()) } else { Err("the picture's scale makes no sense".into()) }
}

/// Temperatures as codes.
fn cold(raw: &Raw, scale: Scale, layer: Layer) -> Sheet {
    const KELVIN: f32 = 273.15;
    let codes: Vec<u16> = (0..VALUES).map(|v| scale.code(v as f32 * raw.scale + raw.offset - KELVIN)).collect();
    let codes = raw.values.iter().map(|&v| codes.get(v as usize).copied().unwrap_or(NO_DATA)).collect();
    Sheet::new(layer, Ground::Sky(raw.window), Codes::Deep(codes))
}

/// Red light at a window's own pixels, wherever it comes from.
enum Red<'a> {
    Plain(&'a Raw),
    /// Channel 3's detail, and the light in red and in channel 3 at pixels twice as wide.
    Drawn {
        detail: &'a Raw,
        light: Vec<Option<[f32; 2]>>,
    },
}

impl<'a> Red<'a> {
    fn of(grain: usize, finest: &'a Raw, red: &Raw) -> Self {
        if grain != 2 {
            return Red::Plain(finest);
        }
        let Window { col, row, cols, rows, .. } = finest.window;
        let light = (0..rows / 2 * (cols / 2)).map(|i| {
            let (c, r) = (col / 2 + i % (cols / 2), row / 2 + i / (cols / 2));
            let mean = mean(2, |x, y| finest.at(c * 2 + x, r * 2 + y));
            Some([red.at(c, r)?, mean?])
        });
        Red::Drawn { detail: finest, light: light.collect() }
    }

    fn at(&self, col: usize, row: usize) -> Option<f32> {
        let (detail, light) = match self {
            Red::Plain(raw) => return raw.at(col, row),
            Red::Drawn { detail, light } => (detail, light),
        };
        let fine = detail.at(col, row)?;
        let w = detail.window;
        // Blended between the four nearest, by how close each one's middle is.
        let near = |at: usize, count: usize| {
            let (own, odd) = (at / 2, at % 2);
            let other = if odd == 1 { (own + 1).min(count - 1) } else { own.saturating_sub(1) };
            [(own, 0.75), (other, 0.25)]
        };
        let (mut red, mut around, mut weight) = (0.0, 0.0, 0.0);
        for (r, down) in near(row - w.row, w.rows / 2) {
            for (c, across) in near(col - w.col, w.cols / 2) {
                if let Some(v) = light[r * (w.cols / 2) + c] {
                    let share = down * across;
                    (red, around, weight) = (red + v[0] * share, around + v[1] * share, weight + share);
                }
            }
        }
        if weight == 0.0 {
            return None;
        }
        let (red, around) = ((red / weight).max(0.0), around / weight);
        // Leaves are far brighter in channel 3 than in red, so there its light and shade are toned down to suit.
        let toned = if around > red { red / around } else { 1.0 };
        Some((red + (fine - around) * toned).max(0.0))
    }
}

/// The mean of a block of pixels, if there's data for them all.
fn mean(across: usize, at: impl Fn(usize, usize) -> Option<f32>) -> Option<f32> {
    let sum = (0..across * across).try_fold(0.0, |sum, i| Some(sum + at(i % across, i / across)?))?;
    Some(sum / (across * across) as f32)
}

/// Works out each pixel of a window from its column and row in the sector and the light there: the sun's
/// height, and what the air sends back at channels 1, 2 and 3.
fn paint<T: Copy + Default + Send>(window: Window, ms: i64, pixel: impl Fn(usize, usize, [f32; 4]) -> T + Sync) -> Result<Vec<T>> {
    let side = window.square();
    let places: Vec<_> = window.places().collect();
    let shares: Vec<_> = places.chunks(places.len().div_ceil(ASKERS).max(1)).collect();
    let painted = parallel(&shares, |share| {
        let square = |&(row, col): &(usize, usize)| {
            let light = window.light(ms, (row, col));
            let middle = |i: usize| (i as f32 + 0.5) / side as f32;
            (
                (row, col),
                (0..side * side).map(|i| pixel(col * side + i % side, row * side + i / side, light.at(middle(i % side), middle(i / side)))).collect::<Vec<T>>(),
            )
        };
        Ok(share.iter().map(square).collect::<Vec<_>>())
    });
    let mut all = vec![T::default(); window.cols * window.rows];
    for share in painted {
        for ((row, col), square) in share? {
            for (r, line) in square.chunks_exact(side).enumerate() {
                all[(row * side - window.row + r) * window.cols + col * side - window.col..][..side].copy_from_slice(line);
            }
        }
    }
    Ok(all)
}

/// How much of the air's own light to take off. Bright cloud is above most of it.
fn beneath(red: f32) -> f32 {
    1.0 - ((red - 0.2) / 0.6).clamp(0.0, 1.0)
}

/// Sunlight as codes: as measured, or for a true colour picture without the air's own light.
fn bright(red: &Red<'_>, window: Window, ms: i64, kind: Kind) -> Result<Sheet> {
    let codes = paint(window, ms, |col, row, [sun, _, air, _]| {
        if sun < sunlight::LOWEST {
            return DARK as u8;
        }
        let Some(light) = red.at(col, row).and_then(|v| even(v, sun)) else { return NO_DATA as u8 };
        Scale::Light.code(if kind == Kind::TrueColor { light - air * beneath(light) } else { light }) as u8
    })?;
    Ok(Sheet::new(Layer::Main, Ground::Sky(window), Codes::Bytes(codes)))
}

/// How green and how blue the ground is against its red, so that colour at half the detail or less can go
/// on red's own. The satellite has no green, so it's mixed from the light on either side of it, and a
/// little of channel 3's, which is what leaves send back.
fn tints(red: &Red<'_>, blue: &Raw, veggie: &Raw, window: Window, ms: i64) -> Result<Sheet> {
    let wide = window.at_grain(window.grain.max(blue.window.grain));
    let across = wide.grain / window.grain;
    let whole = |raw: &Raw, col: usize, row: usize| {
        let across = wide.grain / raw.window.grain;
        mean(across, |x, y| raw.at(col * across + x, row * across + y))
    };
    let codes = paint(wide, ms, |col, row, [sun, blue_air, red_air, veggie_air]| {
        let colors = || {
            let red = even(mean(across, |x, y| red.at(col * across + x, row * across + y))?, sun)?;
            let take = |light: f32, air: f32| (light - air * beneath(red)).max(0.0);
            let [blue, veggie] = [(blue, blue_air), (veggie, veggie_air)].map(|(raw, air)| Some(take(even(whole(raw, col, row)?, sun)?, air)));
            Some([take(red, red_air), blue?, veggie?])
        };
        let Some([red, blue, veggie]) = colors() else { return [NO_DATA as u8; 2] };
        [tint(0.45 * red + 0.1 * veggie + 0.45 * blue, red), tint(blue, red)]
    })?;
    Ok(Sheet::new(Layer::Tint, Ground::Sky(wide), Codes::Pairs(codes)))
}

/// How much brighter one colour is than red, as a code: the logarithm of their ratio, with a little added
/// to both so that dark ground's noise stays grey. The shader undoes it.
fn tint(light: f32, red: f32) -> u8 {
    const LITTLE: f32 = 0.02;
    const MOST: f32 = 1.6;
    let ratio = ((light + LITTLE) / (red + LITTLE)).ln() / MOST;
    (2.0 + (ratio.clamp(-1.0, 1.0) + 1.0) * 126.5).round() as u8
}

#[cfg(test)]
mod tests {
    use std::io::Read;

    use super::*;
    use crate::geo::Camera;

    const SIZE: [f32; 2] = [1280.0, 820.0];
    const KEY: &str = "ABI-L2-CMIPC/2026/360/16/OR_ABI-L2-CMIPC-M6C13_G19_s20263601636175_e20263601638560_c20263601639034.nc";
    const YES: fn() -> bool = || true;

    fn view(lat: f64, lon: f64, zoom: f64) -> Area {
        Area::of(Camera { center: Point::from_lat_lon(lat, lon), zoom }, SIZE)
    }

    fn look(view: Area, kind: Kind, looping: bool) -> Look<'static> {
        // As a Retina screen would show it.
        let pixel_m = (view.max.x - view.min.x) / SIZE[0] as f64 / 2.0 / Point { x: 0.0, y: (view.min.y + view.max.y) / 2.0 }.per_metre();
        Look { view, kind, pixel_m, looping, boxes: &[] }
    }

    fn country() -> Area {
        Area::of(crate::geo::country(SIZE), SIZE)
    }

    /// The square over Iowa and the Missouri valley, in GOES-East's coarse pixels.
    fn iowa() -> Window {
        Window { bird: Bird::East, sector: Sector::States, grain: COARSE, col: 1000, row: 250, cols: 250, rows: 250 }
    }

    /// The parts of a real file, GOES-19's channel 13 over the lower 48 states, that `iowa` needs. Each
    /// is its place in the file, its length and its bytes.
    fn parts() -> Vec<(u64, Vec<u8>)> {
        let mut bytes = Vec::new();
        flate2::read::GzDecoder::new(&include_bytes!("../../assets/example-goes-parts.gz")[..]).read_to_end(&mut bytes).unwrap();
        let (mut parts, mut rest) = (Vec::new(), &bytes[..]);
        while !rest.is_empty() {
            let (head, tail) = rest.split_at(12);
            let len = u32::from_le_bytes(head[8..].try_into().unwrap()) as usize;
            parts.push((u64::from_le_bytes(head[..8].try_into().unwrap()), tail[..len].to_vec()));
            rest = &tail[len..];
        }
        parts
    }

    fn part(parts: &[(u64, Vec<u8>)], from: u64, len: usize) -> Result<Vec<u8>> {
        let (start, bytes) = parts.iter().find(|(start, b)| (*start..start + b.len() as u64).contains(&from)).ok_or("not in the file")?;
        let at = (from - start) as usize;
        Ok(bytes[at..(at + len).min(bytes.len())].to_vec())
    }

    fn entry() -> Entry {
        Entry::read(KEY).unwrap()
    }

    fn whole() -> Sheet {
        infrared(&parts(), &entry(), iowa()).unwrap().unwrap().remove(0)
    }

    fn infrared(parts: &[(u64, Vec<u8>)], entry: &Entry, window: Window) -> Result<Option<Vec<Sheet>>> {
        read(&|_: &str, from, len| part(parts, from, len), &[entry], window, Kind::Infrared, &Squares::default(), &YES)
    }

    #[test]
    fn places_are_where_the_guide_says_the_satellite_sees_them() {
        // The worked example in the product guide, volume 5.
        let [x, y] = Bird::East.sees(Point::from_lat_lon(33.846_162, -84.690_932)).unwrap();
        assert!((x + 0.024_052).abs() < 1e-6 && (y - 0.095_340).abs() < 1e-6, "{x} {y}");
        for bird in [Bird::East, Bird::West] {
            for (lat, lon) in [(25.0, -80.5), (48.0, -124.0), (21.3, -157.8), (61.2, -149.9), (40.0, -100.0)] {
                let Some(angles) = bird.sees(Point::from_lat_lon(lat, lon)) else { continue };
                let [back_lat, back_lon] = Bird::ground(angles, bird.lon()).unwrap();
                assert!((back_lat - lat).abs() < 1e-6 && (back_lon - lon).abs() < 1e-6, "{bird:?} {lat} {lon}");
            }
        }
        assert_eq!(Bird::East.sees(Point::from_lat_lon(21.3, -157.8)), None, "Hawaii is out of its sight");
        assert_eq!(Bird::ground([0.16, 0.0], -75.0), None, "past the edge of the Earth");
    }

    #[test]
    fn each_place_comes_from_the_satellite_that_sees_it_well() {
        let birds = |lat, lon| windows(&look(view(lat, lon, 17.0), Kind::Infrared, false)).iter().map(|w| (w.bird, w.sector)).collect::<Vec<_>>();
        assert_eq!(birds(28.0, -81.0), [(Bird::East, Sector::States)]);
        assert_eq!(birds(41.9, -93.6), [(Bird::East, Sector::States)]);
        assert_eq!(birds(47.6, -122.3), [(Bird::West, Sector::States)]);
        assert_eq!(birds(21.3, -157.8), [(Bird::West, Sector::States)], "Hawaii");
        assert_eq!(birds(61.2, -149.9), [(Bird::West, Sector::Disk)], "Anchorage");
        assert_eq!(birds(18.2, -66.4), [(Bird::East, Sector::States)], "Puerto Rico");
        assert!(birds(75.0, 60.0).is_empty() && !sees(view(75.0, 60.0, 17.0)));
        assert_eq!(west(Point::from_lat_lon(40.0, -80.0)), 0.0);
        assert_eq!(west(Point::from_lat_lon(40.0, -122.0)), 1.0);
    }

    #[test]
    fn a_fetch_is_whole_squares_that_cover_the_view_and_stay_few() {
        let views = [view(35.3, -97.3, 16.0), view(37.8, -122.3, 19.0), view(61.2, -149.9, 15.0), view(40.0, -106.0, 15.0), country()];
        for (view, kind, looping) in views.into_iter().flat_map(|v| Kind::ALL.map(|k| (v, k))).flat_map(|(v, k)| [(v, k, false), (v, k, true)]) {
            let look = look(view, kind, looping);
            let windows = windows(&look);
            assert!(!windows.is_empty() && serve(&windows, &look), "or it would be fetched again and again");
            for w in &windows {
                let square = w.square();
                assert!([w.col, w.row, w.cols, w.rows].iter().all(|n| n % square == 0), "{w:?}");
                assert!([2, 4].iter().filter(|g| **g >= w.grain).all(|g| w.at_grain(*g).covers(*w)), "{w:?}");
            }
            let coarse = windows.iter().all(|w| w.grain == COARSE);
            assert!(cost(&windows, kind) <= if looping && !coarse { MOST_SQUARES_IN_LOOP } else { MOST_SQUARES });
            assert!(!coarse || windows.iter().map(|w| w.squares()).sum::<usize>() <= 100);
            assert!(windows.iter().all(|w| w.grain == COARSE || kind.needs_sun()));
            // Each place in a view over the states has a pixel.
            if windows.iter().all(|w| w.sector == Sector::States) && view.max.y < 0.45 {
                let inside = |w: &Window, p: Point| w.cell(p).is_some_and(|[x, y]| (0.0..w.cols as f64).contains(&x) && (0.0..w.rows as f64).contains(&y));
                let missing = view.sample(20).filter(|p| !windows.iter().any(|w| inside(w, *p))).count();
                assert!(missing <= 20, "{missing} {windows:?}");
            }
        }
        let grain = |view, looping| windows(&look(view, Kind::Visible, looping))[0].grain;
        assert_eq!(grain(views[1], false), 1, "half a kilometre up close");
        assert_eq!([false, true].map(|l| grain(views[0], l)), [1, 1], "a loop around a radar is as sharp");
        assert_eq!(grain(view(38.0, -92.0, 13.5), false), 2, "most of the country");
        assert_eq!([false, true].map(|l| grain(country(), l)), [2, COARSE], "an hour of them would be too many");
        assert_eq!(grain(view(20.0, -100.0, 12.0), false), COARSE, "a screen can't show more from afar");
    }

    #[test]
    fn a_loop_from_afar_keeps_to_the_states_where_the_whole_disk_is_too_much() {
        let far = view(20.0, -100.0, crate::geo::MIN_ZOOM);
        let sector = |kind, looping| {
            let look = look(far, kind, looping);
            let windows = windows(&look);
            assert!(serve(&windows, &look));
            windows[0].sector
        };
        assert_eq!([false, true].map(|l| sector(Kind::TrueColor, l)), [Sector::Disk, Sector::States]);
        assert_eq!([false, true].map(|l| sector(Kind::Infrared, l)), [Sector::Disk; 2], "one channel isn't too much");
    }

    #[test]
    fn a_small_move_keeps_the_picture_and_a_big_one_replaces_it() {
        let ask = |v| look(v, Kind::Visible, false);
        let held = windows(&ask(view(35.3, -97.3, 16.0)));
        assert!(serve(&held, &ask(view(35.35, -97.2, 16.1))));
        assert!(!serve(&held, &ask(view(35.3, -88.0, 16.0))), "out of its reach");
        let far = windows(&ask(country()));
        assert!(!serve(&far, &ask(view(35.3, -97.3, 17.0))), "too coarse up close");
        assert!(!serve(&[], &ask(view(35.3, -97.3, 17.0))));
    }

    #[test]
    fn a_box_scanned_every_minute_is_used_where_it_has_the_whole_view() {
        // Where GOES-19's first was on 26 December 2026.
        let boxes = [StormBox { bird: Bird::East, number: 1, at: [9848, 2288] }];
        let asked = |view, looping| {
            let look = Look { boxes: &boxes, ..look(view, Kind::Visible, looping) };
            let windows = windows(&look);
            assert!(serve(&windows, &look));
            windows.into_iter().map(|w| w.sector).collect::<Vec<_>>()
        };
        let within = Bird::ground([-0.0, 0.106], -75.0).unwrap();
        let near = view(within[0], within[1], 17.5);
        assert_eq!(asked(near, false), [Sector::Storm { number: 1, at: [9848, 2288] }]);
        assert_eq!(asked(near, true), asked(near, false), "in a loop too");
        assert_eq!(asked(view(within[0], within[1], 15.0), false), [Sector::States], "it's too small for the view");
        assert_eq!(asked(view(35.3, -97.3, 17.5), false), [Sector::States], "it's elsewhere");
        let held = windows(&Look { boxes: &boxes, ..look(near, Kind::Visible, false) });
        assert!(!serve(&held, &look(near, Kind::Visible, false)), "the box has moved on");
    }

    #[test]
    fn only_squares_with_something_to_show_are_counted() {
        let at = |s: &str| s.parse::<jiff::Timestamp>().unwrap().as_millisecond();
        let [day, night] = ["2026-12-26T18:00:00Z", "2026-12-26T06:00:00Z"].map(at);
        let windows = windows(&look(country(), Kind::TrueColor, true));
        let [all, by_day, by_night] = [cost(&windows, Kind::TrueColor), shown(&windows, Kind::TrueColor, day), shown(&windows, Kind::TrueColor, night)];
        assert!(by_day <= all * 4 / 5 && by_night <= all / 4 && by_night > 0, "{all} {by_day} {by_night}");
        assert!(shown(&windows, Kind::Visible, night) == 0);
    }

    #[test]
    fn a_files_name_says_when_it_was_taken_and_nothing_else_is_taken_for_one() {
        let entry = entry();
        let at = |s: &str| s.parse::<jiff::Timestamp>().unwrap().as_millisecond();
        assert_eq!([entry.start_ms, entry.end_ms], [at("2026-12-26T16:36:17.5Z"), at("2026-12-26T16:38:56Z")]);
        let ms = |row| entry.ms(Window { row, ..iowa() });
        assert!(entry.start_ms < ms(0) && ms(0) < ms(500) && ms(500) < entry.end_ms, "the north comes first");
        for (from, to) in [
            (".nc", ".txt"),
            ("_s2026", "_s20x6"),
            ("_s2026360", "_s2026999"),
            ("_s2026360", "_s2026000"),
            ("_s202636016", "_s202636031"),
            ("_e2026", "_e2025"),
            ("_e2026360", "_e2026361"),
            ("_e20263601638560", "_e2026"),
            ("ABI-L2-CMIPC/", "../ABI-L2-CMIPC/"),
            ("ABI-L2-CMIPC/", "ABI-L2-CMIPC?x=/"),
            ("ABI-L2-CMIPC/", "ABI L2 é/"),
        ] {
            assert_eq!(Entry::read(&KEY.replacen(from, to, 1)), None, "{to}");
        }
        assert_eq!(Entry::read(""), None);
    }

    #[test]
    fn a_listing_is_asked_for_by_the_hour_and_read_in_order() {
        let hour = "2026-12-26T16:00:00Z".parse::<jiff::Timestamp>().unwrap().as_millisecond();
        let ask = |w: Window, kind| listing(w, sources(kind, w.grain)[0], hour).unwrap();
        assert_eq!(
            ask(iowa(), Kind::Infrared),
            "https://noaa-goes19.s3.amazonaws.com/?list-type=2&max-keys=100&prefix=ABI-L2-CMIPC/2026/360/16/OR_ABI-L2-CMIPC-M6C13_G19_"
        );
        let disk = Window { bird: Bird::West, sector: Sector::Disk, ..iowa() };
        assert!(ask(disk, Kind::WaterVapor).ends_with("/OR_ABI-L2-CMIPF-M6C09_G18_"));
        assert!(ask(iowa(), Kind::Visible).ends_with("/OR_ABI-L2-MCMIPC-M6_G19_"));
        assert!(ask(Window { grain: 1, ..iowa() }, Kind::Visible).ends_with("/OR_ABI-L2-CMIPC-M6C02_G19_"));
        assert!(ask(Window { grain: 2, ..iowa() }, Kind::Visible).ends_with("/OR_ABI-L2-CMIPC-M6C03_G19_"));
        let storm = Window { sector: Sector::Storm { number: 2, at: [0; 2] }, ..iowa() };
        assert!(ask(storm, Kind::Infrared).ends_with("prefix=ABI-L2-CMIPM/2026/360/16/OR_ABI-L2-CMIPM2-M6C13_G19_"));
        let later = KEY.replace("_s202636016", "_s202636017").replace("_e202636016", "_e202636017");
        let list = |keys: &[&str]| {
            format!("<ListBucketResult>{}</ListBucketResult>", keys.iter().map(|k| format!("<Contents><Key>{k}</Key></Contents>")).collect::<String>())
        };
        let found = entries(&list(&[&later, "index.html", KEY])).unwrap();
        assert_eq!(found.iter().map(|e| e.key.as_str()).collect::<Vec<_>>(), [KEY, &later]);
        assert!(entries(&list(&[])).unwrap().is_empty(), "an hour that has just begun");
        assert!(entries("<Error><Code>SlowDown</Code></Error>").is_err());
    }

    #[test]
    fn neighbouring_squares_are_asked_for_together() {
        let chunk = |from: u64, len: usize| hdf5::Chunk { at: (0, 0), from, len };
        let chunks = [chunk(0, 1000), chunk(1000, 1000), chunk(5000, 1000), chunk(500_000, 1000), chunk(501_000, MOST_RUN)];
        assert_eq!(runs(&chunks).iter().map(|r| r.len()).collect::<Vec<_>>(), [3, 1, 1]);
        assert!(runs(&[]).is_empty());
    }

    #[test]
    fn a_real_file_becomes_a_picture_with_each_pixel_in_its_place() {
        let sheet = whole();
        assert_eq!(sheet.ground, Ground::Sky(iowa()));
        // From h5py, in degrees Celsius.
        for (row, col, celsius) in [(0, 0, 0.95), (0, 249, 3.78), (37, 201, -15.82), (125, 125, -13.18), (200, 14, 9.74), (249, 249, -1.32)] {
            assert_eq!(sheet.codes.get(row * 250 + col), Scale::Tops.code(celsius), "{row} {col}");
        }
    }

    #[test]
    fn squares_already_held_are_not_fetched_again() {
        let (parts, held) = (parts(), Squares::default());
        let ask = |entry: &Entry, answers: bool| {
            let get = |_: &str, from, len| if answers { part(&parts, from, len) } else { Err("asked".into()) };
            read(&get, &[entry], iowa(), Kind::Infrared, &held, &YES)
        };
        let first = ask(&entry(), true).unwrap().unwrap();
        assert!(ask(&entry(), false).unwrap().unwrap()[0].codes == first[0].codes);
        let newer = Entry { key: KEY.replace("s2026360163", "s2026360164"), ..entry() };
        assert!(ask(&newer, false).is_err(), "another time's must not pass for it");
        held.clear();
        assert!(ask(&entry(), false).is_err());
    }

    #[test]
    fn only_so_many_squares_are_kept_and_the_oldest_go_first() {
        let squares = Squares::default();
        let grid = hdf5::Grid::plain(4, 4, 2, 1.0, 0.0);
        let spot = |i: usize| (KEY.to_owned(), 13, (i, 0));
        for i in 0..70 {
            squares.keep(spot(i), Packed { grid: grid.clone(), bytes: Arc::new(vec![0; 1 << 20]) });
        }
        assert!(squares.get(&spot(5)).is_none() && squares.get(&spot(6)).is_some() && squares.get(&spot(69)).is_some());
    }

    #[test]
    fn a_picture_no_one_wants_any_more_is_dropped() {
        let (parts, asked) = (parts(), Mutex::new(0));
        let get = |_: &str, from, len| {
            *asked.lock().unwrap() += 1;
            part(&parts, from, len)
        };
        let try_while = |wanted: &(dyn Fn() -> bool + Sync)| read(&get, &[&entry()], iowa(), Kind::Infrared, &Squares::default(), &|| wanted()).unwrap();
        assert!(try_while(&|| false).is_none());
        assert_eq!(*asked.lock().unwrap(), 0);
        assert!(try_while(&|| *asked.lock().unwrap() == 0).is_none(), "the map moved while the file was opened");
    }

    #[test]
    fn a_picture_of_somewhere_else_is_refused() {
        let parts = parts();
        let error = |window: Window, kind| {
            let scan = vec![entry(); sources(kind, window.grain).len()];
            let get = |_: &str, from, len| part(&parts, from, len);
            read(&get, &scan.iter().collect::<Vec<_>>(), window, kind, &Squares::default(), &YES).err().expect("refused").to_string()
        };
        assert_eq!(error(Window { bird: Bird::West, ..iowa() }, Kind::Infrared), "the picture is of somewhere else");
        assert_eq!(
            error(Window { sector: Sector::Disk, col: 2260, row: 2260, cols: 226, rows: 226, ..iowa() }, Kind::Infrared),
            "the picture is the wrong size"
        );
        assert_eq!(error(Window { grain: 1, row: 1000, col: 5000, ..iowa() }, Kind::Visible), "the picture is the wrong size");
    }

    #[test]
    fn a_file_cut_short_is_refused_and_a_damaged_one_does_no_harm() {
        let (parts, whole) = (parts(), whole());
        let try_with = |parts: &[(u64, Vec<u8>)]| infrared(parts, &entry(), iowa());
        for i in 0..parts.len() {
            for keep in [0, 1, parts[i].1.len() / 2] {
                let mut cut = parts.clone();
                cut[i].1.truncate(keep);
                assert!(try_with(&cut).is_err(), "part {i} cut to {keep}");
            }
        }
        for round in 0..400_usize {
            let mut hurt = parts.clone();
            let i = round % hurt.len();
            let at = round.wrapping_mul(2_654_435_761) % hurt[i].1.len();
            hurt[i].1[at] ^= 1 << (round % 8);
            if let Ok(Some(sheets)) = try_with(&hurt) {
                assert_eq!(sheets[0].ground, whole.ground);
            }
        }
    }

    /// A made-up channel over a window, the same everywhere or not.
    fn plain(window: Window, value: impl Fn(usize, usize) -> u16) -> Raw {
        let values = (0..window.cols * window.rows).map(|i| value(i % window.cols, i / window.cols)).collect();
        Raw { window, values, scale: 0.000_25, offset: 0.0 }
    }

    fn at(time: &str) -> i64 {
        time.parse::<jiff::Timestamp>().unwrap().as_millisecond()
    }

    const NOON: &str = "2026-12-26T18:30:00Z";

    #[test]
    fn a_visible_square_is_dark_only_where_the_sun_is_down() {
        let window = Window { grain: 1, row: 1000, col: 5000, ..iowa() };
        let codes = |value: u16, time: &str| {
            let raw = plain(window, |_, _| value);
            let sheet = bright(&Red::Plain(&raw), window, at(time), Kind::Visible).unwrap();
            (0..250 * 250).map(|i| sheet.codes.get(i)).collect::<Vec<_>>()
        };
        assert!(codes(1200, NOON).iter().all(|&c| c > DARK));
        assert!(codes(1200, "2026-12-26T06:00:00Z").iter().all(|&c| c == DARK));
        assert!(codes(u16::MAX, NOON).iter().all(|&c| c == NO_DATA), "a gap isn't night");
    }

    /// Between the two sizes red comes in, channel 3 says where its light is, and red how much there is.
    #[test]
    fn the_step_between_keeps_reds_light_and_takes_the_detail() {
        let window = Window { grain: 2, row: 500, col: 2500, ..iowa() };
        let detail = plain(window, |c, r| 1000 + if (c + r) % 2 == 0 { 100 } else { 0 });
        for (light, swing) in [(1200, 100.0), (105, 10.0)] {
            let coarse = plain(window.at_grain(COARSE), |_, _| light);
            let red = Red::of(2, &detail, &coarse);
            let [bright, dim] = [0, 1].map(|c| red.at(2600 + c, 600).unwrap() / 0.000_25);
            assert!((bright - dim - swing).abs() < 0.05, "the detail is there, toned down where red is darker");
            assert!(((bright + dim) / 2.0 - light as f32).abs() < 0.05, "and the light is red's");
        }
        let red = Red::of(2, &detail, &plain(window.at_grain(COARSE), |_, _| 800));
        assert_eq!(red.at(2499, 600), None, "outside the window");
        let holed = plain(window.at_grain(COARSE), |_, _| u16::MAX);
        assert_eq!(Red::of(2, &detail, &holed).at(2600, 600), None, "a gap in red stays one");
    }

    #[test]
    fn cloud_is_white_and_the_sea_is_blue_in_true_color() {
        let window = Window { grain: 2, row: 500, col: 2500, ..iowa() };
        let tint_of = |[blue, red, veggie]: [u16; 3]| {
            let [blue, red, veggie] = [blue, red, veggie].map(|v| plain(window, |_, _| v));
            let sheet = tints(&Red::Plain(&red), &blue, &veggie, window, at(NOON)).unwrap();
            let Codes::Pairs(pairs) = sheet.codes else { panic!("a pair for each pixel") };
            pairs[31_000]
        };
        let [green, blue] = tint_of([1500; 3]);
        assert!(green.abs_diff(128) < 6 && blue.abs_diff(128) < 6, "cloud: {green} {blue}");
        let [_, blue] = tint_of([360, 90, 30]);
        assert!(blue > 140, "sea: {blue}");
        let [_, blue] = tint_of([330, 300, 420]);
        assert!(blue < 120, "bare ground: {blue}");
        assert_eq!(tint(0.0, 0.0), 129);
        assert!((tint(0.0, 1.0), tint(1.0, 0.0)) == (2, 255), "never the codes for nothing");
    }

    /// Every kind's parts can be put together at every size, from the files that size comes in.
    #[test]
    fn every_kind_has_its_parts_and_red_or_its_like_comes_first() {
        for (kind, grain) in Kind::ALL.into_iter().flat_map(|k| [1, 2, COARSE].map(|g| (k, g))) {
            let sources = sources(kind, grain);
            assert!(sources.iter().all(|s| s.grain >= grain || !kind.needs_sun()), "{kind:?} {grain}");
            assert_eq!(sources[0].is_light(), kind.needs_sun());
            assert_eq!(sources.iter().any(|s| s.channel == 13), kind.has_night() || kind == Kind::Infrared);
            let scan = Entry { start_ms: 60_000, ..entry() };
            assert!(alongside(&[entry(), scan.clone()], &Entry { start_ms: 60_300, ..entry() }) == Some(&scan));
        }
    }
    /// The files a window can come from, a list for each source.
    fn lists(client: &Client, window: Window, kind: Kind, ms: i64) -> Vec<Vec<Entry>> {
        let list = |source: &Source| entries(&String::from_utf8(client.answer(&listing(window, *source, ms).unwrap(), 1 << 20).unwrap().1).unwrap()).unwrap();
        sources(kind, window.grain).iter().map(list).collect()
    }

    /// Writes out a picture's codes, to set beside another reader's of the same files:
    /// `TIME=2026-12-26T18:26:17Z KIND=visible VIEW=35.3,-97.3,16 OUT=/tmp cargo test satellite_dump -- --ignored`.
    #[test]
    #[ignore = "asks NOAA's buckets"]
    fn satellite_dump() {
        let var = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("{name} isn't set"));
        let (ms, client) = (at(&var("TIME")), Client::patient());
        let kind: Kind = serde_json::from_value(var("KIND").into()).unwrap();
        let place: Vec<f64> = var("VIEW").split(',').map(|v| v.parse().unwrap()).collect();
        for (w, window) in windows(&look(view(place[0], place[1], place[2]), kind, false)).into_iter().enumerate() {
            let lists = lists(&client, window, kind, ms);
            let first = lists[0].iter().min_by_key(|e| (e.start_ms - ms).abs()).unwrap();
            let scan: Vec<&Entry> = lists.iter().map(|l| alongside(l, first).unwrap()).collect();
            for sheet in fetch(&client, &scan, window, kind, &Squares::default(), &YES).unwrap().unwrap() {
                let Ground::Sky(g) = sheet.ground else { panic!("a satellite's") };
                let bytes: Vec<u8> = match &sheet.codes {
                    Codes::Bytes(codes) => codes.clone(),
                    Codes::Deep(codes) => bytemuck::cast_slice(codes).to_vec(),
                    Codes::Pairs(codes) => bytemuck::cast_slice(codes).to_vec(),
                };
                let name = format!("{w}-{:?}-{}-{}-{}-{}-{}-{}", sheet.layer, g.grain, g.col, g.row, g.cols, g.rows, scan[0].ms(window));
                std::fs::write(std::path::Path::new(&var("OUT")).join(name), bytes).unwrap();
            }
        }
    }

    /// Whether a scan goes evenly from north to south, as `Entry::ms` has it: finds the one-minute pictures each wider one is
    /// most like. `cargo test satellite_scan_times -- --ignored --nocapture`.
    #[test]
    #[ignore = "asks NOAA's buckets"]
    fn satellite_scan_times() {
        let (client, now) = (Client::patient(), crate::recovery::now_ms() - 12 * 60_000);
        for b in storm_boxes(&client, &Bird::ALL, crate::recovery::now_ms()).unwrap() {
            let small = Window { bird: b.bird, sector: b.sector(), grain: COARSE, col: 0, row: 0, cols: 500, rows: 500 };
            let points: Vec<Point> = (0..150 * 150).map(|i| place_at(small, [60.0 + (i % 150) as f64 * 2.5, 60.0 + (i / 150) as f64 * 2.5])).collect();
            let picture = |window: Window, entry: &Entry| {
                // A box may have moved within the hour.
                let sheets = fetch(&client, &[entry], window, Kind::Infrared, &Squares::default(), &YES).ok()??;
                Some(points.iter().map(|p| sheets[0].at(*p).unwrap_or(NO_DATA) as f64).collect::<Vec<_>>())
            };
            let minutes = &lists(&client, small, Kind::Infrared, now)[0];
            for sector in [Sector::States, Sector::Disk] {
                let Some(window) = Window::around(b.bird, sector, COARSE, &points) else { continue };
                let [across, down] = window.cell(points[points.len() / 2]).unwrap();
                if !(0.0..window.cols as f64).contains(&across) || !(0.0..window.rows as f64).contains(&down) {
                    continue;
                }
                let whole = shape(b.bird, sector).size[1] as f64 / COARSE as f64;
                let far = (window.row as f64 + down) / whole;
                let wide = lists(&client, window, Kind::Infrared, now)[0].iter().rev().find(|e| e.end_ms < now).unwrap().clone();
                let guess = wide.start_ms as f64 + (wide.end_ms - wide.start_ms) as f64 * far;
                let (seen, mut apart) = (picture(window, &wide).unwrap(), Vec::new());
                for e in minutes.iter().filter(|e| (e.ms(small) as f64 - guess).abs() < 270_000.0) {
                    let Some(other) = picture(small, e) else { continue };
                    let differ: f64 =
                        seen.iter().zip(&other).filter(|(a, b)| **a != NO_DATA as f64 && **b != NO_DATA as f64).map(|(a, b)| (a - b).powi(2)).sum();
                    apart.push(((e.ms(small) as f64 - guess) / 1e3, differ / points.len() as f64));
                }
                println!(
                    "{:?} box {} {sector:?} {:.0}% down, {:.0} s scan: {}",
                    b.bird,
                    b.number,
                    far * 100.0,
                    (wide.end_ms - wide.start_ms) as f64 / 1e3,
                    apart.iter().map(|(s, d)| format!("{s:+.0}s {d:.1}")).collect::<Vec<_>>().join("  ")
                );
            }
        }
    }

    /// What an hour of each kind would take to download as things are now, going by the files' own lists of their squares:
    /// `KIND=true_color cargo test satellite_hours -- --ignored --nocapture`.
    #[test]
    #[ignore = "asks NOAA's buckets"]
    fn satellite_hours() {
        let (client, now) = (Client::patient(), crate::recovery::now_ms() - 5 * 60_000);
        let kind: Kind = serde_json::from_value(std::env::var("KIND").expect("KIND is set").into()).unwrap();
        const LARGE: [f32; 2] = [1500.0, 950.0];
        let around = |lat, lon, km: f64| Area::of(Camera::around(Point::from_lat_lon(lat, lon), km * 500.0, LARGE), LARGE);
        let views = [
            ("Tampa, 380 km", around(27.7, -82.4, 380.0)),
            ("1000 km", around(33.0, -84.0, 1000.0)),
            ("1600 km", around(36.0, -88.0, 1600.0)),
            ("2400 km", around(38.0, -92.0, 2400.0)),
            ("country", Area::of(crate::geo::country(LARGE), LARGE)),
            ("5000 km", around(38.0, -95.0, 5000.0)),
            ("farthest", Area::of(Camera { center: Point::from_lat_lon(30.0, -95.0), zoom: crate::geo::MIN_ZOOM }, LARGE)),
            ("far south", Area::of(Camera { center: Point::from_lat_lon(0.0, -95.0), zoom: crate::geo::MIN_ZOOM }, LARGE)),
        ];
        let boxes = storm_boxes(&client, &Bird::ALL, crate::recovery::now_ms()).unwrap();
        let middle = |b: &StormBox| place_at(Window { bird: b.bird, sector: b.sector(), grain: 1, col: 0, row: 0, cols: 2000, rows: 2000 }, [1000.0; 2]);
        boxes.iter().for_each(|b| println!("MB box {:?} {}: {:.1} {:.1}", b.bird, b.number, middle(b).lat(), middle(b).lon()));
        let inside = boxes.iter().map(|b| ("in a box", around(middle(b).lat(), middle(b).lon(), 380.0)));
        for (name, view) in views.into_iter().chain(inside) {
            let pixel_m = (view.max.x - view.min.x) / LARGE[0] as f64 / 2.0 / Point { x: 0.0, y: (view.min.y + view.max.y) / 2.0 }.per_metre();
            let windows = windows(&Look { view, kind, pixel_m, looping: true, boxes: &boxes });
            let mut all = 0;
            for &window in &windows {
                let lists = lists(&client, window, kind, now);
                let first = lists[0].iter().rev().find(|e| lists.iter().all(|l| alongside(l, e).is_some())).unwrap();
                for (source, list) in sources(kind, window.grain).into_iter().zip(&lists) {
                    let (entry, part) = (alongside(list, first).unwrap(), window.at_grain(source.grain));
                    let needed = part.needed(source, kind, first.ms(window));
                    if needed.is_empty() {
                        continue;
                    }
                    let mut file = hdf5::File::open(|from, len| client.range(&format!("{}{}", bucket(window.bird), entry.key), from, len)).unwrap();
                    let grid = file.grid(&source.name()).unwrap();
                    let bytes: usize = file.chunks(&grid, &needed).unwrap().iter().map(|c| c.len).sum();
                    all += bytes;
                }
            }
            let (name_of, every) = match windows[0].sector {
                Sector::States => ("the states", 5),
                Sector::Disk => ("the disk", 10),
                Sector::Storm { .. } => ("a box", 1),
            };
            let past = |minutes: i64| (0..=60 / minutes).rev().map(|i| now - i * minutes * 60_000).collect::<Vec<_>>();
            // A radar scans about every five minutes in rain.
            let (scans, listed) = (past(5), past(every));
            let plan = super::super::Plan { kind, windows: windows.clone(), frame: None };
            let pictures = super::super::feed::needed(&scans, &listed, plan.most(&scans)).len();
            println!(
                "{:<12} {name:<14} {name_of:<10} grain {} {:.1} MB a picture, {pictures} an hour, {:.0} MB",
                kind.name(),
                windows[0].grain,
                all as f64 / 1e6,
                all as f64 * pictures as f64 / 1e6
            );
        }
    }

    /// What each kind of picture takes to download now, over views from the whole country to one county:
    /// `cargo test satellite_costs -- --ignored --nocapture`.
    #[test]
    #[ignore = "asks NOAA's buckets"]
    fn satellite_costs() {
        let (client, now) = (Client::patient(), crate::recovery::now_ms() - 5 * 60_000);
        let views = [("country", country()), ("few states", view(35.5, -93.5, 15.4)), ("county", view(35.3, -97.3, 19.0))];
        for (kind, (name, view), looping) in Kind::ALL.into_iter().flat_map(|k| views.map(|v| (k, v))).flat_map(|(k, v)| [(k, v, false), (k, v, true)]) {
            let took = Mutex::new((0, 0));
            let start = std::time::Instant::now();
            let windows = windows(&look(view, kind, looping));
            // The satellites' files are free, so nothing is asked for twice.
            if looping && windows == self::windows(&look(view, kind, false)) {
                continue;
            }
            let mut held = 0;
            for &window in &windows {
                let lists = lists(&client, window, kind, now);
                let Some(first) = lists[0].iter().rev().find(|e| lists.iter().all(|l| alongside(l, e).is_some())) else { continue };
                let scan: Vec<&Entry> = lists.iter().map(|l| alongside(l, first).unwrap()).collect();
                let get = |key: &str, from: u64, len: usize| {
                    let bytes = client.range(&format!("{}{key}", bucket(window.bird)), from, len)?;
                    let mut took = took.lock().unwrap();
                    *took = (took.0 + bytes.len(), took.1 + 1);
                    Ok(bytes)
                };
                let sheets = read(&get, &scan, window, kind, &Squares::default(), &YES).unwrap().unwrap();
                let size = |c: &Codes| match c {
                    Codes::Bytes(c) => c.len(),
                    Codes::Deep(c) => c.len() * 2,
                    Codes::Pairs(c) => c.len() * 2,
                };
                held += sheets.iter().map(|s| size(&s.codes) + s.smaller.iter().map(size).sum::<usize>()).sum::<usize>();
            }
            let (bytes, asks) = *took.lock().unwrap();
            let grains: Vec<usize> = windows.iter().map(|w| w.grain).collect();
            println!(
                "{:<12} {name:<10} {:<5} grain {grains:?} {:.1} MB in {asks} requests, {:.1} MB held, {:.1} s",
                kind.name(),
                if looping { "loop" } else { "still" },
                bytes as f64 / 1e6,
                held as f64 / 1e6,
                start.elapsed().as_secs_f32()
            );
        }
    }
}
