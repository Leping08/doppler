//! The national picture: NOAA's MRMS mosaic of every radar's lowest tilt, every two minutes.
//!
//! Each file is a gzipped GRIB2 message holding one 16-bit greyscale PNG of a latitude-longitude
//! grid. The past hour is kept too, one for each few minutes, all at full detail.

use std::io::{BufReader, Read};
use std::ops::Range;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender};
use std::time::Duration;

use crate::feed::{HISTORY_SECONDS, parallel, tags};
use crate::geo::Point;
use crate::net::{Client, Result};
use crate::polling::Show;
use crate::recovery::{Connection, Woke, now_ms};
use crate::threads;

pub const BUCKET: &str = "https://noaa-mrms-pds.s3.amazonaws.com";
const PRODUCT: &str = "MergedBaseReflectivityQC_00.50";
const POLL: Duration = Duration::from_secs(15);
/// How long pictures are kept after the view leaves them.
const LINGER: Duration = Duration::from_secs(5 * 60);
/// A loop keeps one picture from each of these.
const SLOT_MS: i64 = 4 * 60 * 1000;
const WORKERS: usize = 3;

pub const WEST: f64 = -130.0;
pub const NORTH: f64 = 55.0;
const COLS: usize = 7000;
const ROWS: usize = 3500;
const CELL_DEG: f64 = 0.01;
/// More than the largest grid takes unpacked, so that a bad file can't fill the memory.
const MOST_BYTES: u64 = 64 << 20;

/// Codes are half-decibels, as in a radar's own reflectivity. 0 is no echo.
pub const SCALE: f32 = 2.0;
pub const OFFSET: f32 = 66.0;

/// Cells along each side of a tile.
pub const TILE: usize = 32;
/// Tiles across a sheet. The most there can be then fit in the height GPUs allow.
pub const SHEET_TILES: usize = 128;
/// Below this, the index holds the one code a whole tile has. From it up, the tile's place in the sheet.
pub const IN_SHEET: i16 = 256;

/// Codes on a latitude-longitude grid. Most of the map is empty, so only tiles with more than one code in them are
/// kept, in a sheet the GPU takes as it is.
pub struct Grid {
    pub cols: usize,
    pub rows: usize,
    pub cell_deg: f64,
    /// An entry per tile, row by row.
    pub index: Vec<i16>,
    pub sheet: Vec<u8>,
}

#[derive(Clone)]
pub struct Mosaic {
    /// When it was made, in Unix milliseconds.
    pub ms: i64,
    pub full: Arc<Grid>,
    /// Cells twice as wide, for a view too wide to tell them apart.
    pub half: Arc<Grid>,
}

pub enum Update {
    /// Every picture held, oldest first, and whether the past hour is all there.
    Pictures(Vec<Mosaic>, bool),
    Offline,
}

/// The mosaic covers the lower 48 states and their surroundings.
pub fn covers(p: Point) -> bool {
    (WEST..WEST + COLS as f64 * CELL_DEG).contains(&p.lon()) && (NORTH - ROWS as f64 * CELL_DEG..NORTH).contains(&p.lat())
}

impl Grid {
    /// The reflectivity at a point, if there is an echo there.
    pub fn sample(&self, p: Point) -> Option<f32> {
        self.code_at(p).filter(|&code| code > 1).map(|code| (code as f32 - OFFSET) / SCALE)
    }

    /// The code of the cell a point lies in.
    pub fn code_at(&self, p: Point) -> Option<u8> {
        let (col, row) = ((p.lon() - WEST) / self.cell_deg, (NORTH - p.lat()) / self.cell_deg);
        if col < 0.0 || row < 0.0 || col >= self.cols as f64 || row >= self.rows as f64 {
            return None;
        }
        Some(self.span(row as usize, col as usize)[0])
    }

    /// Packs codes given row by row.
    pub fn pack(cols: usize, cell_deg: f64, codes: &[u8]) -> Self {
        let rows = codes.len() / cols;
        let slices = |down: usize, across: usize| {
            let cells = across * TILE..((across + 1) * TILE).min(cols);
            (down * TILE..((down + 1) * TILE).min(rows)).map(move |row| &codes[row * cols..][cells.clone()])
        };
        let (mut index, mut kept) = (Vec::new(), Vec::new());
        for (down, across) in (0..rows.div_ceil(TILE)).flat_map(|down| (0..cols.div_ceil(TILE)).map(move |across| (down, across))) {
            let first = codes[down * TILE * cols + across * TILE];
            if slices(down, across).all(|cells| cells.iter().all(|&code| code == first)) {
                index.push(first as i16);
            } else {
                index.push(IN_SHEET + i16::try_from(kept.len()).expect("a grid of fewer tiles"));
                kept.push((down, across));
            }
        }
        // The GPU wants a sheet even when there's nothing on it.
        let mut sheet = vec![0; kept.len().div_ceil(SHEET_TILES).max(1) * SHEET_TILES * TILE * TILE];
        for (place, &(down, across)) in kept.iter().enumerate() {
            for (row, cells) in slices(down, across).enumerate() {
                sheet[Self::in_sheet(place, row, 0)..][..cells.len()].copy_from_slice(cells);
            }
        }
        Self { cols, rows, cell_deg, index, sheet }
    }

    /// Where a cell of a tile is in the sheet.
    fn in_sheet(place: usize, row: usize, col: usize) -> usize {
        (place / SHEET_TILES * TILE + row) * SHEET_TILES * TILE + place % SHEET_TILES * TILE + col
    }

    /// The codes from a cell to the edge of its tile, or just one where they're all the same.
    fn span(&self, row: usize, col: usize) -> &[u8] {
        static SAME: [u8; 256] = {
            let mut same = [0; 256];
            let mut code = 0;
            while code < 256 {
                same[code] = code as u8;
                code += 1;
            }
            same
        };
        let entry = self.index[row / TILE * self.cols.div_ceil(TILE) + col / TILE];
        match usize::try_from(entry - IN_SHEET) {
            Ok(place) => &self.sheet[Self::in_sheet(place, row % TILE, col % TILE)..][..TILE - col % TILE],
            Err(_) => std::slice::from_ref(&SAME[entry as usize]),
        }
    }

    /// The codes in part of a row, in runs that leave out repeats.
    pub fn runs(&self, row: usize, cols: Range<usize>) -> impl Iterator<Item = &[u8]> {
        let starts = std::iter::successors(Some(cols.start), |col| Some((col / TILE + 1) * TILE));
        starts.take_while(move |&col| col < cols.end).map(move |col| {
            let run = self.span(row, col);
            &run[..run.len().min(cols.end - col)]
        })
    }
}

/// Averages the echoes in each two-by-two block that is at least half echo.
fn halved(codes: &[u8], cols: usize) -> Vec<u8> {
    let mut half = Vec::with_capacity(codes.len() / 4);
    for pair in codes.chunks_exact(cols * 2) {
        let (upper, lower) = pair.split_at(cols);
        half.extend(upper.as_chunks::<2>().0.iter().zip(lower.as_chunks::<2>().0).map(|(a, b)| {
            let block = [a[0], a[1], b[0], b[1]];
            let echoes = block.iter().filter(|c| **c > 1).count() as u32;
            let sum: u32 = block.iter().map(|&c| c as u32).sum();
            if echoes < 2 { 0 } else { ((sum + echoes / 2) / echoes) as u8 }
        }));
    }
    half
}

// ---- the feed

/// Starts the thread. Tell it when the national view is on show, and when it isn't.
pub fn start(publish: impl Fn(Update) + Send + 'static) -> Sender<Show> {
    threads::listen("mosaic", move |asks| Feed::new(asks).run(&publish))
}

struct Feed {
    asks: Receiver<Show>,
    connection: Connection,
    show: Show,
    /// Oldest first.
    held: Vec<Mosaic>,
}

impl Feed {
    fn new(asks: Receiver<Show>) -> Self {
        Self { asks, connection: Connection::new(), show: Show::Off, held: Vec::new() }
    }

    fn run(mut self, publish: &impl Fn(Update)) {
        loop {
            let Some(pause) = self.step(publish) else { continue };
            match self.connection.wait(&self.asks, pause) {
                Woke::Asked(asked) => asked.into_iter().for_each(|ask| self.hear(ask)),
                Woke::Due => self.drop_unwatched(publish),
                Woke::Slept => {}
                Woke::Quit => return,
            }
        }
    }

    /// Catches up if it's on show, and says how long to wait before the next step: `None` if it was told something else
    /// meanwhile, which can't wait.
    fn step(&mut self, publish: &impl Fn(Update)) -> Option<Duration> {
        if self.show != Show::On {
            return Some(LINGER);
        }
        match self.refresh(publish) {
            Ok(false) => None,
            Ok(true) => {
                self.connection.worked();
                Some(POLL)
            }
            Err(error) => {
                eprintln!("mosaic: {error}");
                publish(Update::Offline);
                Some(self.connection.failed())
            }
        }
    }

    fn hear(&mut self, ask: Show) {
        if ask == Show::Again {
            self.connection.reconnect();
        }
        self.show.hear(ask);
    }

    fn drop_unwatched(&mut self, publish: &impl Fn(Update)) {
        if self.show == Show::Off && !self.held.is_empty() {
            self.held.clear();
            publish(Update::Pictures(Vec::new(), false));
        }
    }

    /// Fetches what the past hour lacks, the newest picture first. Says whether it got to the end, rather than being
    /// told to stop or to start again.
    fn refresh(&mut self, publish: &impl Fn(Update)) -> Result<bool> {
        let url = listing(PRODUCT, now_ms() - HISTORY_SECONDS * 1000)?;
        let files: Vec<File> = files(&self.connection.client.text(&url)?).collect();
        let times: Vec<i64> = files.iter().map(|file| file.0).collect();
        let newest = *times.last().ok_or("no recent national picture")?;
        let keep = kept(&times);
        self.held.retain(|m| keep.contains(&m.ms));

        let missing: Vec<&File> = files.iter().rev().filter(|file| keep.contains(&file.0) && self.held.iter().all(|m| m.ms != file.0)).collect();
        // The newest goes alone, so that it shows at once.
        let (first, rest) = missing.split_at(missing.first().is_some_and(|file| file.0 == newest) as usize);
        for batch in first.chunks(1).chain(rest.chunks(WORKERS)) {
            if !self.fetch(batch, newest)? {
                // None came: is the network still there?
                self.connection.client.text(&url)?;
            }
            publish(Update::Pictures(self.held.clone(), false));
            if !self.is_still_wanted() {
                return Ok(false);
            }
        }
        publish(Update::Pictures(self.held.clone(), true));
        Ok(true)
    }

    /// Fetches a few pictures at once. Says whether any came, and fails if the newest was among them and didn't.
    fn fetch(&mut self, batch: &[&File], newest: i64) -> Result<bool> {
        let before = self.held.len();
        for ((ms, key), picture) in batch.iter().zip(parallel(batch, |file| picture(&self.connection.client, file))) {
            match picture {
                Ok(picture) => self.held.push(picture),
                Err(error) if *ms == newest => return Err(error),
                // One bad past picture leaves a gap in the loop. The next refresh tries it again.
                Err(error) => eprintln!("{key}: {error}"),
            }
        }
        self.held.sort_by_key(|m| m.ms);
        Ok(self.held.len() > before)
    }

    /// Takes what it has been told meanwhile.
    fn is_still_wanted(&mut self) -> bool {
        let asked: Vec<Show> = self.asks.try_iter().collect();
        asked.iter().for_each(|ask| self.hear(*ask));
        self.show == Show::On && !asked.contains(&Show::Again)
    }
}

fn picture(client: &Client, (ms, key): &File) -> Result<Mosaic> {
    let codes = codes(&client.bytes(&format!("{BUCKET}/{key}"))?, code)?;
    let half = Grid::pack(COLS / 2, CELL_DEG * 2.0, &halved(&codes, COLS));
    Ok(Mosaic { ms: *ms, full: Arc::new(Grid::pack(COLS, CELL_DEG, &codes)), half: Arc::new(half) })
}

/// The newest time, and the first in each slot. Slots follow the clock, so a new picture never
/// changes which past ones are wanted.
fn kept(times: &[i64]) -> Vec<i64> {
    let mut kept: Vec<i64> = Vec::new();
    for &t in times {
        if kept.last().is_none_or(|k| k / SLOT_MS != t / SLOT_MS) {
            kept.push(t);
        }
    }
    kept.extend(times.last().filter(|t| kept.last() != Some(t)));
    kept
}

/// A file's time, in Unix milliseconds, and its key.
pub type File = (i64, String);

/// Where to list a product's files from some time on.
pub fn listing(product: &str, since_ms: i64) -> Result<String> {
    let since = jiff::Timestamp::from_millisecond(since_ms)?;
    let (day, time) = (since.strftime("%Y%m%d"), since.strftime("%Y%m%d-%H%M%S"));
    Ok(format!("{BUCKET}/?list-type=2&prefix=CONUS/{product}/&start-after=CONUS/{product}/{day}/MRMS_{product}_{time}"))
}

/// The files in a listing, without what isn't one.
pub fn files(listing: &str) -> impl Iterator<Item = File> {
    tags(listing, "Key").filter_map(|key| Some((time_of(key)?, key.to_owned())))
}

/// The time in `…_20261223-222201.grib2.gz`, in Unix milliseconds.
fn time_of(key: &str) -> Option<i64> {
    let time = key.strip_suffix(".grib2.gz")?.rsplit('_').next()?;
    let time = jiff::civil::DateTime::strptime("%Y%m%d-%H%M%S", time).ok()?;
    Some(time.to_zoned(jiff::tz::TimeZone::UTC).ok()?.timestamp().as_millisecond())
}

/// Reads the one PNG-packed grid in a gzipped GRIB2 file, giving each value the code `code` does.
pub fn decode(gz: &[u8], code: fn(f32) -> u8) -> Result<Grid> {
    Ok(Grid::pack(COLS, CELL_DEG, &codes(gz, code)?))
}

fn codes(gz: &[u8], code: fn(f32) -> u8) -> Result<Vec<u8>> {
    let mut grib = Vec::new();
    flate2::read::GzDecoder::new(gz).take(MOST_BYTES).read_to_end(&mut grib)?;
    let packed = packed(&grib).ok_or("not a GRIB2 grid this can read")?;
    let mut png = png::Decoder::new(BufReader::new(std::io::Cursor::new(packed.png))).read_info()?;
    let info = png.info();
    if (info.width as usize, info.height as usize) != (COLS, ROWS) || info.bit_depth != png::BitDepth::Sixteen || info.color_type != png::ColorType::Grayscale {
        return Err("the national grid changed shape".into());
    }
    let table: Vec<u8> = (0..=u16::MAX).map(|raw| code((packed.reference + raw as f32 * packed.binary) * packed.decimal)).collect();
    let mut codes = Vec::with_capacity(COLS * ROWS);
    while let Some(row) = png.next_row()? {
        codes.extend(row.data().as_chunks::<2>().0.iter().map(|&b| table[u16::from_be_bytes(b) as usize]));
    }
    Ok(codes)
}

/// A reflectivity as a code. The mosaic marks no echo with -99 and no coverage with -999.
fn code(dbz: f32) -> u8 {
    if dbz < -32.0 { 0 } else { (dbz * SCALE + OFFSET).round().clamp(2.0, 255.0) as u8 }
}

/// A value is `(reference + raw * binary) * decimal`.
struct Packed<'a> {
    reference: f32,
    binary: f32,
    decimal: f32,
    png: &'a [u8],
}

/// Walks the sections after GRIB2's 16-byte start: a length, a number, then the content.
fn packed(grib: &[u8]) -> Option<Packed<'_>> {
    const PNG_PACKING: [u8; 2] = [0, 41];
    // GRIB2 marks a negative number with its top bit.
    let signed = |b: &[u8]| {
        let raw = i16::from_be_bytes([b[0] & 0x7f, b[1]]) as i32;
        if b[0] & 0x80 == 0 { raw } else { -raw }
    };
    let (mut rest, mut scales) = (grib.strip_prefix(b"GRIB")?.get(12..)?, None);
    loop {
        let length = u32::from_be_bytes(rest.get(..4)?.try_into().ok()?) as usize;
        let section = rest.get(..length)?;
        match section.get(4)? {
            5 => {
                // Some encoders number PNG packing 40010.
                let template: [u8; 2] = section.get(9..11)?.try_into().ok()?;
                if template != PNG_PACKING && template != 40010u16.to_be_bytes() {
                    return None;
                }
                let reference = f32::from_be_bytes(section.get(11..15)?.try_into().ok()?);
                scales = Some((reference, 2f32.powi(signed(section.get(15..17)?)), 10f32.powi(-signed(section.get(17..19)?))));
            }
            7 => return scales.map(|(reference, binary, decimal)| Packed { reference, binary, decimal, png: &section[5..] }),
            _ => {}
        }
        rest = &rest[length..];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_picture_leaves_the_past_ones_kept_alone() {
        let minute = |m: i64| m * 60_000;
        let times: Vec<i64> = [1, 3, 5, 7, 9].map(minute).into();
        assert_eq!(kept(&times), [1, 5, 9].map(minute));
        assert_eq!(kept(&[times, vec![minute(11)]].concat()), [1, 5, 9, 11].map(minute), "the newest is always kept");
        assert!(kept(&[]).is_empty());
    }

    #[test]
    fn halving_averages_echoes_and_drops_specks() {
        assert_eq!(halved(&[100, 0, 90, 0, 110, 0, 0, 0], 4), [105, 0]);
    }

    #[test]
    fn packing_loses_nothing_and_keeps_only_what_varies() {
        // Not a whole number of tiles either way.
        let (cols, rows) = (5 * TILE + 7, 3 * TILE + 5);
        let codes: Vec<u8> = (0..cols * rows)
            .map(|at| match (at / cols, at % cols) {
                (row, col) if row >= 3 * TILE && col >= 5 * TILE => (row * 7 + col * 13) as u8,
                (row, col) if row == TILE && col == 2 * TILE + 3 => 255,
                (_, col) if col < TILE => 1,
                _ => 0,
            })
            .collect();
        let grid = Grid::pack(cols, 0.01, &codes);
        assert_eq!(grid.index.iter().filter(|&&entry| entry >= IN_SHEET).count(), 2);
        assert_eq!(grid.rows, rows);
        for (at, &code) in codes.iter().enumerate() {
            let p = Point::from_lat_lon(NORTH - ((at / cols) as f64 + 0.5) * 0.01, WEST + ((at % cols) as f64 + 0.5) * 0.01);
            assert_eq!(grid.code_at(p), Some(code), "cell {at}");
        }
        let seen: Vec<u8> = grid.runs(TILE, TILE + 3..cols).flatten().copied().collect();
        assert_eq!(seen.iter().filter(|&&code| code != 0).collect::<Vec<_>>(), [&255]);
        assert_eq!(grid.runs(rows - 1, cols - 7..cols).flatten().copied().collect::<Vec<_>>(), codes[codes.len() - 7..]);
    }

    #[test]
    fn a_point_reads_the_cell_it_lies_in() {
        let mut codes = [0; 12];
        codes[4 + 2] = code(40.0);
        let grid = Grid::pack(4, 0.01, &codes);
        assert_eq!(grid.sample(Point::from_lat_lon(54.985, -129.975)), Some(40.0));
        assert_eq!(grid.sample(Point::from_lat_lon(54.975, -129.975)), None);
        assert_eq!(grid.sample(Point::from_lat_lon(54.985, -130.005)), None);
        assert_eq!((code(-99.0), code(-999.0)), (0, 0));
    }

    #[test]
    fn times_come_from_file_names() {
        let key = "CONUS/MergedBaseReflectivityQC_00.50/20261223/MRMS_MergedBaseReflectivityQC_00.50_20261223-222201.grib2.gz";
        let expected: jiff::Timestamp = "2026-12-23T22:22:01Z".parse().unwrap();
        assert_eq!(time_of(key), Some(expected.as_millisecond()));
    }
}
