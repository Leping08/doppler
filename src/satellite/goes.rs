//! The GOES satellites' own files, in NOAA's public buckets, and where each pixel lies on the ground.
//!
//! A satellite keeps still above the equator and sees the Earth as a ball, so its pictures bend. The
//! bend is fixed and published, in the GOES-R Product Definition and User's Guide, volume 5. The
//! shader undoes it for each pixel on the screen, and this does the same sums to choose what to fetch.
//! Pixels are kept as the satellite took them, so nothing is blurred on the way.

use std::collections::BTreeSet;

use crate::feed::{parallel, tags};
use crate::geo::Point;
use crate::net::{Client, Result};

use super::hdf5;
use super::kind::{DARK, Kind, NO_DATA};
use super::sunlight::Sunlight;
use super::{Area, Ground, Sheet, WORKERS};

/// The Earth's radius at the equator and the poles, and the satellites' distance from its centre, in metres.
const EQUATOR_M: f64 = 6_378_137.0;
const POLE_M: f64 = 6_356_752.314_14;
const ORBIT_M: f64 = 42_164_160.0;
/// The height the files say the satellites are at, above the equator.
const HEIGHT_M: f64 = 35_786_023.0;
/// The lowest a satellite may be in the sky, as the sine of its angle up. Below this, pixels are
/// smeared over 10 km and tall clouds hide what's behind them. The shader has the same.
const LOWEST: f64 = 0.17;

/// The finest pixel, in radians. Channel 2 has these. The rest have pixels four times as wide.
const FINE: f64 = 14e-6;
const COARSE_STEPS: usize = 4;

/// How far into the west GOES-West takes over from GOES-East, as an angle from GOES-West: all its own
/// up to the first, mixed up to the second. Its picture of the lower 48 states ends just past there.
/// The shader has the same.
const WEST_ENDS: [f64; 2] = [0.058, 0.066];

/// Squares fetched for one picture at the finest detail, at about 70 KB each, and for each of an hour's.
const MOST_SQUARES: usize = 120;
const MOST_SQUARES_IN_LOOP: usize = 48;
/// How far a picture reaches, against the view, and at most how far past it, and at least how far from
/// its centre.
const REACH: f64 = 1.2;
const MOST_PAST_M: f64 = 150_000.0;
const LEAST_REACH_M: f64 = 90_000.0;

/// The most to ask for at once, and the largest gap worth fetching to save asking twice.
const MOST_RUN: usize = 1 << 20;
const MOST_GAP: u64 = 24 << 10;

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
}

impl Bird {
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
}

/// GOES-West's share of the picture at a place.
fn west(p: Point) -> f64 {
    let Some([x, _]) = Bird::West.sees(p) else { return 0.0 };
    let t = ((WEST_ENDS[1] - x) / (WEST_ENDS[1] - WEST_ENDS[0])).clamp(0.0, 1.0);
    if Bird::East.sees(p).is_none() { 1.0 } else { t * t * (3.0 - 2.0 * t) }
}

/// The finest pixels across and down a sector, those in each square, and the angles at its north-west corner.
struct Shape {
    size: [usize; 2],
    square: usize,
    corner: [f64; 2],
}

fn shape(bird: Bird, sector: Sector) -> Shape {
    match (sector, bird) {
        (Sector::States, Bird::East) => Shape { size: [10_000, 6_000], square: 250, corner: [-0.101_36, 0.128_24] },
        (Sector::States, Bird::West) => Shape { size: [10_000, 6_000], square: 250, corner: [-0.07, 0.128_24] },
        (Sector::Disk, _) => Shape { size: [21_696, 21_696], square: 226, corner: [-0.151_872, 0.151_872] },
    }
}

/// The part of one satellite's picture to fetch: whole squares, counted in its own pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Window {
    pub bird: Bird,
    pub sector: Sector,
    /// In the finest pixels, or ones four times as wide.
    pub fine: bool,
    pub col: usize,
    pub row: usize,
    pub cols: usize,
    pub rows: usize,
}

impl Window {
    /// The angle across one pixel.
    pub fn step(self) -> f64 {
        if self.fine { FINE } else { FINE * COARSE_STEPS as f64 }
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

    fn squares(self) -> usize {
        self.cols * self.rows / self.square().pow(2)
    }

    fn holds(self, inner: Self) -> bool {
        (self.bird, self.sector, self.fine) == (inner.bird, inner.sector, inner.fine)
            && self.col <= inner.col && self.row <= inner.row
            && self.col + self.cols >= inner.col + inner.cols && self.row + self.rows >= inner.row + inner.rows
    }

    /// How far down the whole sector its middle is, which is how far through the scan it was taken.
    fn down(self) -> f64 {
        let whole = shape(self.bird, self.sector).size[1] / if self.fine { 1 } else { COARSE_STEPS };
        (self.row as f64 + self.rows as f64 / 2.0) / whole as f64
    }

    /// The whole squares around some places, those of them its satellite gives.
    fn around(bird: Bird, sector: Sector, fine: bool, points: &[Point]) -> Option<Self> {
        let Shape { size, square, .. } = shape(bird, sector);
        let all = size.map(|s| if fine { s } else { s / COARSE_STEPS });
        let whole = Self { bird, sector, fine, col: 0, row: 0, cols: all[0], rows: all[1] };
        let share = |p: Point| if bird == Bird::West { west(p) } else { 1.0 - west(p) };
        let cells: Vec<[f64; 2]> = points.iter().filter(|p| share(**p) > 0.0).filter_map(|p| whole.cell(*p)).collect();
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
        points.iter().filter(|p| [Bird::East, Bird::West].iter().any(|b| within(*b, **p).is_some())).count()
    };
    let (states, disk) = (covered(Sector::States), covered(Sector::Disk));
    match disk {
        0 => None,
        _ if states * 2 >= disk => Some(Sector::States),
        _ => Some(Sector::Disk),
    }
}

/// Which files and pixels suit an area.
fn suited(points: &[Point], kind: Kind, looping: bool) -> Option<(Sector, bool)> {
    let sector = sector(points)?;
    let most = if looping { MOST_SQUARES_IN_LOOP } else { MOST_SQUARES };
    let squares = || windows_over(points, sector, true).iter().map(|w| w.squares()).sum::<usize>();
    Some((sector, kind == Kind::Visible && squares() <= most))
}

fn windows_over(points: &[Point], sector: Sector, fine: bool) -> Vec<Window> {
    [Bird::East, Bird::West].into_iter().filter_map(|b| Window::around(b, sector, fine, points)).collect()
}

/// A view with some ground around it.
fn beyond(view: Area) -> Area {
    let center = Point { x: (view.min.x + view.max.x) / 2.0, y: (view.min.y + view.max.y) / 2.0 };
    let [least, past] = [LEAST_REACH_M, MOST_PAST_M].map(|m| m * center.per_metre());
    let [w, h] = [view.max.x - view.min.x, view.max.y - view.min.y].map(|across| (across / 2.0 * REACH).min(across / 2.0 + past).max(least));
    Area { min: Point { x: center.x - w, y: center.y - h }, max: Point { x: center.x + w, y: center.y + h } }
}

/// What to fetch for a view: nothing if no satellite sees it, one part, or one from each satellite. An
/// hour's pictures may each have less detail than one alone.
pub fn windows(view: Area, kind: Kind, looping: bool) -> Vec<Window> {
    let points = spread(beyond(view));
    suited(&points, kind, looping).map_or(Vec::new(), |(sector, fine)| windows_over(&points, sector, fine))
}

/// Whether some windows still do for a view, or others should be fetched.
pub fn serve(held: &[Window], view: Area, kind: Kind, looping: bool) -> bool {
    let Some((sector, fine)) = suited(&spread(beyond(view)), kind, looping) else { return held.is_empty() };
    windows_over(&spread(view), sector, fine).into_iter().all(|w| held.iter().any(|h| h.holds(w)))
}

/// Whether a satellite sees any of an area.
pub fn sees(view: Area) -> bool {
    sector(&spread(view)).is_some()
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

/// The files a window can come from are listed by the hour: where to ask for one hour's.
pub fn listing(window: Window, kind: Kind, hour_ms: i64) -> Result<String> {
    let hour = jiff::Timestamp::from_millisecond(hour_ms)?.strftime("%Y/%j/%H");
    let (sector, number) = (if window.sector == Sector::States { "C" } else { "F" }, window.bird.number());
    let prefix = match kind {
        // Channel 2 comes in coarse pixels only in the file that has every channel.
        Kind::Visible if !window.fine => format!("ABI-L2-MCMIP{sector}/{hour}/OR_ABI-L2-MCMIP{sector}-M6_G{number}_"),
        _ => format!("ABI-L2-CMIP{sector}/{hour}/OR_ABI-L2-CMIP{sector}-M6C{:02}_G{number}_", kind.channel()),
    };
    Ok(format!("{}?list-type=2&max-keys=100&prefix={prefix}", bucket(window.bird)))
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
        let apart = i == chunks.len() || chunks[i].from.saturating_sub(end(&chunks[i - 1])) > MOST_GAP || end(&chunks[i]) - chunks[first].from > MOST_RUN as u64;
        if apart && first < i {
            runs.push(&chunks[first..i]);
            first = i;
        }
    }
    runs
}

/// Fetches a window's part of a file, or `None` if it stops being `wanted`. Squares already in a sheet
/// from the same file are taken from there.
pub fn fetch(client: &Client, entry: &Entry, window: Window, kind: Kind, held: &[&Sheet], wanted: &(impl Fn() -> bool + Sync)) -> Result<Option<Sheet>> {
    let url = format!("{}{}", bucket(window.bird), entry.key);
    let get = |from: u64, len: usize| client.range(&url, from, len);
    read(get, entry, window, kind, held, wanted)
}

fn read(get: impl Fn(u64, usize) -> Result<Vec<u8>> + Sync, entry: &Entry, window: Window, kind: Kind, held: &[&Sheet], wanted: &(impl Fn() -> bool + Sync)) -> Result<Option<Sheet>> {
    let side = window.square();
    let (first_row, first_col) = (window.row / side, window.col / side);
    let mut codes = vec![NO_DATA; window.cols * window.rows];
    let mut put = |(row, col): (usize, usize), square: &dyn Fn(usize) -> Vec<u8>| {
        let (top, left) = ((row - first_row) * side, (col - first_col) * side);
        for r in 0..side {
            codes[(top + r) * window.cols + left..][..side].copy_from_slice(&square(r));
        }
    };
    let mut missing = BTreeSet::new();
    for at in (0..window.rows / side).flat_map(|r| (0..window.cols / side).map(move |c| (first_row + r, first_col + c))) {
        let same = |s: &&&Sheet| {
            let Ground::Sky(w) = s.ground else { return false };
            let square = Window { row: at.0 * side, col: at.1 * side, rows: side, cols: side, ..window };
            s.file == entry.key && w.holds(square)
        };
        match held.iter().find(same) {
            Some(Sheet { ground: Ground::Sky(w), codes, .. }) => {
                put(at, &|r| codes[(at.0 * side + r - w.row) * w.cols + at.1 * side - w.col..][..side].to_vec());
            }
            _ => _ = missing.insert(at),
        }
    }
    let sheet = |codes| Sheet { ground: Ground::Sky(window), file: entry.key.clone(), codes };
    if missing.is_empty() {
        return Ok(Some(sheet(codes)));
    }
    if !wanted() {
        return Ok(None);
    }
    let mut file = hdf5::File::open(&get)?;
    let grid = file.grid(&if kind == Kind::Visible && !window.fine { format!("CMI_C{:02}", kind.channel()) } else { "CMI".to_owned() })?;
    check(&mut file, &grid, window, kind)?;
    let chunks = file.chunks(&grid, &missing)?;
    for batch in runs(&chunks).chunks(WORKERS) {
        if !wanted() {
            return Ok(None);
        }
        let squares = parallel(batch, |run| {
            let (from, last) = (run[0].from, run[run.len() - 1]);
            let bytes = get(from, (last.from - from) as usize + last.len)?;
            run.iter()
                .map(|chunk| {
                    let packed = bytes.get((chunk.from - from) as usize..).and_then(|b| b.get(..chunk.len)).ok_or("a square of the picture is cut short")?;
                    Ok((chunk.at, measure(&grid.unpack(packed)?, &grid, entry, window, kind, chunk.at)))
                })
                .collect::<Result<Vec<_>>>()
        });
        for square in squares {
            for (at, square) in square? {
                put(at, &|r| square[r * side..][..side].to_vec());
            }
        }
    }
    // One satellite can have nothing for a while. That mustn't pass for a picture.
    if codes.iter().all(|&c| c == NO_DATA) { Err("the picture is blank".into()) } else { Ok(Some(sheet(codes))) }
}

/// Refuses a file whose pixels aren't where they're expected, or don't measure what they should.
fn check<F: Fn(u64, usize) -> Result<Vec<u8>>>(file: &mut hdf5::File<F>, grid: &hdf5::Grid, window: Window, kind: Kind) -> Result<()> {
    let Shape { size, square, corner } = shape(window.bird, window.sector);
    let size = size.map(|s| if window.fine { s } else { s / COARSE_STEPS });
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
    let sane = match kind {
        Kind::Visible => (1e-5..1e-2).contains(&grid.scale) && grid.offset.abs() < 0.1,
        _ => (1e-3..1.0).contains(&grid.scale) && (0.0..300.0).contains(&grid.offset),
    };
    if sane { Ok(()) } else { Err("the picture's scale makes no sense".into()) }
}

/// Turns a square's raw numbers into codes.
fn measure(raw: &[u16], grid: &hdf5::Grid, entry: &Entry, window: Window, kind: Kind, (row, col): (usize, usize)) -> Vec<u8> {
    const KELVIN: f64 = 273.15;
    /// Raw numbers have 12 bits. Any more marks a gap.
    const VALUES: usize = 1 << 12;
    let side = window.square();
    let value = |v: usize| v as f64 * grid.scale + grid.offset;
    if kind != Kind::Visible {
        let codes: Vec<u8> = (0..VALUES).map(|v| kind.code((value(v) - KELVIN) as f32)).collect();
        return raw.iter().map(|&v| codes.get(v as usize).copied().unwrap_or(NO_DATA)).collect();
    }
    let whole = Window { col: 0, row: 0, ..window };
    let ([left, top], step) = (whole.corner(), window.step() * side as f64);
    let light = Sunlight::over(entry.ms(window), |across, down| {
        Bird::ground([left + (col as f64 + across) * step, top - (row as f64 + down) * step], window.bird.lon())
    });
    let at = |i: usize| (i as f32 + 0.5) / side as f32;
    raw.iter()
        .enumerate()
        .map(|(i, &v)| if v as usize >= VALUES { NO_DATA } else { light.code(value(v as usize) as f32, at(i % side), at(i / side)).unwrap_or(DARK) })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::io::Read;
    use std::sync::Mutex;

    use super::*;
    use crate::geo::Camera;
    use crate::satellite::kind::DARK;

    const SIZE: [f32; 2] = [1280.0, 820.0];
    const KEY: &str = "ABI-L2-CMIPC/2026/360/16/OR_ABI-L2-CMIPC-M6C13_G19_s20263601636175_e20263601638560_c20263601639034.nc";
    const YES: fn() -> bool = || true;

    fn view(lat: f64, lon: f64, zoom: f64) -> Area {
        Area::of(Camera { center: Point::from_lat_lon(lat, lon), zoom }, SIZE)
    }

    fn country() -> Area {
        Area::of(crate::geo::country(SIZE), SIZE)
    }

    /// The square over Iowa and the Missouri valley, in GOES-East's coarse pixels.
    fn iowa() -> Window {
        Window { bird: Bird::East, sector: Sector::States, fine: false, col: 1000, row: 250, cols: 250, rows: 250 }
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
        let parts = parts();
        read(|from, len| part(&parts, from, len), &entry(), iowa(), Kind::Infrared, &[], &YES).unwrap().unwrap()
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
        let birds = |lat, lon| windows(view(lat, lon, 17.0), Kind::Infrared, false).iter().map(|w| (w.bird, w.sector)).collect::<Vec<_>>();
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
            let windows = windows(view, kind, looping);
            assert!(!windows.is_empty() && serve(&windows, view, kind, looping), "or it would be fetched again and again");
            for w in &windows {
                let square = w.square();
                assert!([w.col, w.row, w.cols, w.rows].iter().all(|n| n % square == 0), "{w:?}");
            }
            let fine: usize = windows.iter().filter(|w| w.fine).map(|w| w.squares()).sum();
            assert!(fine <= if looping { MOST_SQUARES_IN_LOOP } else { MOST_SQUARES });
            let coarse: usize = windows.iter().filter(|w| !w.fine).map(|w| w.squares()).sum();
            assert!(coarse <= 100, "{coarse}");
            assert!(windows.iter().all(|w| !w.fine || kind == Kind::Visible));
            // Each place in a view over the states has a pixel.
            if windows.iter().all(|w| w.sector == Sector::States) && view.max.y < 0.45 {
                let inside = |w: &Window, p: Point| w.cell(p).is_some_and(|[x, y]| (0.0..w.cols as f64).contains(&x) && (0.0..w.rows as f64).contains(&y));
                let missing = view.sample(20).filter(|p| !windows.iter().any(|w| inside(w, *p))).count();
                assert!(missing <= 20, "{missing} {windows:?}");
            }
        }
        assert!(windows(views[1], Kind::Visible, false).iter().all(|w| w.fine), "half a kilometre up close");
        assert!(windows(country(), Kind::Visible, false).iter().all(|w| !w.fine), "a screen can't show it from afar");
    }

    #[test]
    fn a_small_move_keeps_the_picture_and_a_big_one_replaces_it() {
        let held = windows(view(35.3, -97.3, 16.0), Kind::Visible, false);
        assert!(serve(&held, view(35.35, -97.2, 16.1), Kind::Visible, false));
        assert!(!serve(&held, view(35.3, -88.0, 16.0), Kind::Visible, false), "out of its reach");
        let far = windows(country(), Kind::Visible, false);
        assert!(!serve(&far, view(35.3, -97.3, 17.0), Kind::Visible, false), "too coarse up close");
        assert!(!serve(&[], view(35.3, -97.3, 17.0), Kind::Visible, false));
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
        let ask = |w: Window, kind| listing(w, kind, hour).unwrap();
        assert_eq!(
            ask(iowa(), Kind::Infrared),
            "https://noaa-goes19.s3.amazonaws.com/?list-type=2&max-keys=100&prefix=ABI-L2-CMIPC/2026/360/16/OR_ABI-L2-CMIPC-M6C13_G19_"
        );
        let disk = Window { bird: Bird::West, sector: Sector::Disk, ..iowa() };
        assert!(ask(disk, Kind::WaterVapor).ends_with("/OR_ABI-L2-CMIPF-M6C09_G18_"));
        assert!(ask(iowa(), Kind::Visible).ends_with("/OR_ABI-L2-MCMIPC-M6_G19_"));
        assert!(ask(Window { fine: true, ..iowa() }, Kind::Visible).ends_with("/OR_ABI-L2-CMIPC-M6C02_G19_"));
        let later = KEY.replace("_s202636016", "_s202636017").replace("_e202636016", "_e202636017");
        let list = |keys: &[&str]| format!("<ListBucketResult>{}</ListBucketResult>", keys.iter().map(|k| format!("<Contents><Key>{k}</Key></Contents>")).collect::<String>());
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
        assert_eq!((sheet.codes.len(), sheet.ground), (250 * 250, Ground::Sky(iowa())));
        // From h5py, in degrees Celsius.
        for (row, col, celsius) in [(0, 0, 0.95), (0, 249, 3.78), (37, 201, -15.82), (125, 125, -13.18), (200, 14, 9.74), (249, 249, -1.32)] {
            assert_eq!(sheet.codes[row * 250 + col], Kind::Infrared.code(celsius), "{row} {col}");
        }
    }

    #[test]
    fn squares_already_held_are_not_fetched_again() {
        let held = whole();
        let none = |_: u64, _: usize| -> Result<Vec<u8>> { panic!("it was fetched again") };
        let again = read(none, &entry(), iowa(), Kind::Infrared, &[&held], &YES).unwrap().unwrap();
        assert!(again.codes == held.codes);
        let newer = Entry { key: KEY.replace("s2026360163", "s2026360164"), ..entry() };
        let refused = |_: u64, _: usize| -> Result<Vec<u8>> { Err("asked".into()) };
        assert!(read(refused, &newer, iowa(), Kind::Infrared, &[&held], &YES).is_err(), "another time's must not pass for it");
    }

    #[test]
    fn a_picture_no_one_wants_any_more_is_dropped() {
        let (parts, asked) = (parts(), Mutex::new(0));
        let get = |from, len| {
            *asked.lock().unwrap() += 1;
            part(&parts, from, len)
        };
        assert!(read(get, &entry(), iowa(), Kind::Infrared, &[], &|| false).unwrap().is_none());
        assert_eq!(*asked.lock().unwrap(), 0);
        let moved = || *asked.lock().unwrap() == 0;
        assert!(read(get, &entry(), iowa(), Kind::Infrared, &[], &moved).unwrap().is_none(), "the map moved while the file was opened");
    }

    #[test]
    fn a_picture_of_somewhere_else_is_refused() {
        let parts = parts();
        let error = |window: Window, kind| read(|from, len| part(&parts, from, len), &entry(), window, kind, &[], &YES).err().expect("refused").to_string();
        assert_eq!(error(Window { bird: Bird::West, ..iowa() }, Kind::Infrared), "the picture is of somewhere else");
        assert_eq!(error(Window { sector: Sector::Disk, col: 226, row: 226, cols: 226, rows: 226, ..iowa() }, Kind::Infrared), "the picture is the wrong size");
        assert_eq!(error(Window { fine: true, ..iowa() }, Kind::Visible), "the picture is the wrong size");
    }

    #[test]
    fn a_file_cut_short_is_refused_and_a_damaged_one_does_no_harm() {
        let (parts, whole) = (parts(), whole());
        let try_with = |parts: &[(u64, Vec<u8>)]| read(|from, len| part(parts, from, len), &entry(), iowa(), Kind::Infrared, &[], &YES);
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
            if let Ok(Some(sheet)) = try_with(&hurt) {
                assert_eq!(sheet.codes.len(), whole.codes.len());
            }
        }
    }

    #[test]
    fn a_visible_square_is_dark_only_where_the_sun_is_down() {
        let window = Window { fine: true, ..iowa() };
        let grid = hdf5::Grid::plain(10_000, 6_000, 250, 0.000_244_2, 0.0);
        let (raw, noon) = (vec![1200_u16; 250 * 250], "2026-12-26T18:30:00Z");
        let at = |time: &str| {
            let ms = time.parse::<jiff::Timestamp>().unwrap().as_millisecond();
            measure(&raw, &grid, &Entry { key: String::new(), start_ms: ms, end_ms: ms }, window, Kind::Visible, (4, 20))
        };
        assert!(at(noon).iter().all(|&c| c > DARK));
        assert!(at("2026-12-26T06:00:00Z").iter().all(|&c| c == DARK));
        let gap = measure(&vec![u16::MAX; 250 * 250], &grid, &entry(), window, Kind::Visible, (4, 20));
        assert!(gap.iter().all(|&c| c == NO_DATA), "a gap isn't night");
    }
}
