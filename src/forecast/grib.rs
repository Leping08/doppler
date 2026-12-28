//! Reads GRIB2 messages: each a field on a grid, such as a model's temperatures for one hour.
//!
//! It knows latitude-longitude grids (3.0) and Lambert conformal ones (3.30), with simple packing (5.0),
//! complex packing (5.2), complex packing of differences (5.3) and CCSDS packing (5.42). Files come from the
//! network, so every length is checked and nothing larger than [`MOST_POINTS`] is ever made room for.

use super::grid::Grid;
use super::{HOUR_MS, aec};
use crate::net::Result;

/// More than any model here has: a 0.1 degree grid of the whole world is 6.5 million.
const MOST_POINTS: usize = 8_000_000;
/// A message usually holds one field. Winds may come as two.
const MOST_FIELDS: usize = 4;

#[derive(Clone, Debug)]
pub struct Message {
    pub grid: Grid,
    /// When the run began, in Unix milliseconds.
    pub reference_ms: i64,
    /// The time the values are for, in Unix milliseconds. For a total or an extreme, its period's start and end;
    /// for anything else, the same time twice.
    pub from_ms: i64,
    pub to_ms: i64,
    /// Which forecasts it's from. An average must never pass for one of them.
    pub made: Made,
    /// Winds are along the grid's own rows and columns, not toward true east and north.
    pub winds_follow_grid: bool,
    /// One for each of the grid's cells, in its own order, in the file's units. Missing ones are NaN.
    pub values: Vec<f32>,
}

/// Which forecasts a field's values are from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Made {
    /// One alone, or a blend that's given as one.
    Alone,
    /// So many made side by side, and their average.
    Average(u8),
    /// How far those are apart: their standard deviation.
    Spread(u8),
    /// How many in a hundred of them pass a limit, in the file's units.
    Chance(u8, Limit),
}

impl Made {
    /// What a total is, from two parts of it. The count is what every part has at least, since some of an ensemble may stop sooner.
    pub fn with(self, other: Self) -> Result<Self> {
        match (self, other) {
            (Made::Alone, Made::Alone) => Ok(Made::Alone),
            (Made::Average(a), Made::Average(b)) => Ok(Made::Average(a.min(b))),
            // Spreads and chances don't add up.
            _ => Err("a total from forecasts of different kinds".into()),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Limit {
    Over(f64),
    Under(f64),
}

/// What a field measures and where, by the numbers in GRIB2's own tables.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Label {
    /// Discipline, category and number: 0, 0 and 0 is the air's temperature.
    pub what: [u8; 3],
    /// What it's measured from, such as 103 for metres above the ground, and how far.
    pub level: (u8, f64),
    /// It's for a layer up to another level, not for one alone.
    pub is_layer: bool,
}

/// The messages in a file, one after another. One that's cut short ends it.
pub fn split(bytes: &[u8]) -> impl Iterator<Item = Result<&[u8]>> {
    let mut rest = bytes;
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        let length = rest.get(8..16).and_then(|n| n.try_into().ok()).map(u64::from_be_bytes);
        let message = length.and_then(|n| usize::try_from(n).ok()).filter(|n| *n > 0).and_then(|n| rest.split_at_checked(n));
        rest = message.map_or(&[], |(_, rest)| rest);
        Some(message.map(|(message, _)| message).ok_or_else(|| "a GRIB2 file that's cut short".into()))
    })
}

/// Reads each field of a message, which must be whole.
pub fn read(bytes: &[u8]) -> Result<Vec<Message>> {
    Ok(read_labelled(bytes)?.into_iter().map(|(_, message)| message).collect())
}

/// The same with what each field is, for a file with many.
pub fn read_labelled(bytes: &[u8]) -> Result<Vec<(Label, Message)>> {
    const START: usize = 16;
    if bytes.get(..4) != Some(b"GRIB") || bytes.get(7) != Some(&2) {
        return Err("not a GRIB2 message".into());
    }
    let length = u64::from_be_bytes(bytes.get(8..START).ok_or("cut short")?.try_into()?);
    if length != bytes.len() as u64 {
        return Err(format!("a GRIB2 message of {length} bytes came as {}", bytes.len()).into());
    }
    if !bytes.ends_with(b"7777") {
        return Err("a GRIB2 message without its end".into());
    }
    let mut rest = &bytes[START..bytes.len() - 4];
    let mut sections = Sections::default();
    let mut fields = Vec::new();
    while !rest.is_empty() {
        let length = Section(rest).u32(0)? as usize;
        let section = rest.get(..length).filter(|s| s.len() >= 5).ok_or("a GRIB2 section runs past the end")?;
        rest = &rest[length..];
        let number = section[4] as usize;
        *sections.held.get_mut(number).ok_or("a GRIB2 section with an unknown number")? = Some(Section(section));
        // A second field starts again from its grid or its time, and keeps whatever came before that.
        sections.held[number + 1..].fill(None);
        if number == LAST {
            if fields.len() == MOST_FIELDS {
                return Err("a GRIB2 message with too many fields".into());
            }
            fields.push((sections.label(bytes[6])?, sections.field()?));
        }
    }
    if fields.is_empty() || sections.held[LAST].is_none() { Err("a GRIB2 message without its values".into()) } else { Ok(fields) }
}

/// The section with the values, which ends a field.
const LAST: usize = 7;

#[derive(Default)]
struct Sections<'a> {
    held: [Option<Section<'a>>; LAST + 1],
    /// The last bitmap, which another field may share.
    bitmap: Option<&'a [u8]>,
}

impl Sections<'_> {
    fn label(&self, discipline: u8) -> Result<Label> {
        let section = self.held[4].ok_or("a GRIB2 message without section 4")?;
        // Templates for smoke and dust first say which, and how fine, in two dozen octets.
        let more = if section.u16(7)? == 48 { 24 } else { 0 };
        let level = (section.u8(22 + more)?, section.scaled(23 + more)?);
        Ok(Label { what: [discipline, section.u8(9)?, section.u8(10)?], level, is_layer: section.u8(28 + more)? != 255 })
    }

    fn field(&mut self) -> Result<Message> {
        let section = |n: usize| self.held[n].ok_or_else(|| format!("a GRIB2 message without section {n}"));
        let reference_ms = section(1)?.time(12)?;
        let (from_ms, to_ms) = period(section(4)?, reference_ms)?;
        let made = made(section(4)?)?;
        let Layout { grid, winds_follow_grid, turns } = layout(section(3)?)?;
        let present = match section(6)?.u8(5)? {
            255 => None,
            254 => Some(self.bitmap.ok_or("a GRIB2 field shares a bitmap that isn't there")?),
            0 => Some(section(6)?.after(6)?),
            other => return Err(format!("can't read GRIB2 bitmap {other}").into()),
        };
        let mut values = values(section(5)?, present, section(7)?, grid.len())?;
        if turns {
            values.chunks_exact_mut(grid.cols).skip(1).step_by(2).for_each(<[f32]>::reverse);
        }
        self.bitmap = present.or(self.bitmap);
        Ok(Message { grid, reference_ms, from_ms, to_ms, made, winds_follow_grid, values })
    }
}

/// A section's bytes. Offsets count from nought, one less than the octets in the tables.
#[derive(Clone, Copy)]
struct Section<'a>(&'a [u8]);

impl<'a> Section<'a> {
    fn bytes<const N: usize>(self, at: usize) -> Result<[u8; N]> {
        let bytes = at.checked_add(N).and_then(|end| self.0.get(at..end));
        Ok(bytes.ok_or("a GRIB2 section is cut short")?.try_into()?)
    }

    fn u8(self, at: usize) -> Result<u8> {
        Ok(self.bytes::<1>(at)?[0])
    }

    fn u16(self, at: usize) -> Result<u16> {
        Ok(u16::from_be_bytes(self.bytes(at)?))
    }

    fn u32(self, at: usize) -> Result<u32> {
        Ok(u32::from_be_bytes(self.bytes(at)?))
    }

    /// GRIB2 marks a negative number with its top bit.
    fn i16(self, at: usize) -> Result<i32> {
        let raw = self.u16(at)?;
        let size = (raw & 0x7fff) as i32;
        Ok(if raw & 0x8000 == 0 { size } else { -size })
    }

    fn i32(self, at: usize) -> Result<i64> {
        let raw = self.u32(at)?;
        let size = (raw & 0x7fff_ffff) as i64;
        Ok(if raw & 0x8000_0000 == 0 { size } else { -size })
    }

    /// A number after the power of ten it's to be divided by.
    fn scaled(self, at: usize) -> Result<f64> {
        let (power, value) = (self.u8(at)?, self.i32(at + 1)? as f64);
        let ten = 10f64.powi((power & 0x7f) as i32);
        // Dividing gives 12.7 just as it's written.
        Ok(if power & 0x80 == 0 { value / ten } else { value * ten })
    }

    /// Millionths of a degree.
    fn degrees(self, at: usize) -> Result<f64> {
        Ok(self.i32(at)? as f64 / 1e6)
    }

    /// A year, month, day, hour, minute and second.
    fn time(self, at: usize) -> Result<i64> {
        let year = self.u16(at)?.try_into()?;
        let [month, day, hour, minute, second] = self.bytes::<5>(at + 2)?.map(|n| n.min(100) as i8);
        let time = jiff::civil::DateTime::new(year, month, day, hour, minute, second, 0)?;
        Ok(time.to_zoned(jiff::tz::TimeZone::UTC)?.timestamp().as_millisecond())
    }

    fn after(self, at: usize) -> Result<&'a [u8]> {
        self.0.get(at..).ok_or_else(|| "a GRIB2 section is cut short".into())
    }
}

/// The time a field is for, or the period.
fn period(section: Section<'_>, reference_ms: i64) -> Result<(i64, i64)> {
    // Ensembles' templates have a few more octets before their period's end, and those for chances have their limits there.
    // Those for smoke and dust first say which, and how fine, in two dozen octets.
    let (end, more) = match section.u16(7)? {
        0 | 1 | 2 | 5 => (None, 0),
        8 => (Some(34), 0),
        9 => (Some(47), 0),
        11 => (Some(37), 0),
        12 => (Some(36), 0),
        48 => (None, 24),
        other => return Err(format!("can't read GRIB2 product template 4.{other}").into()),
    };
    let unit = match section.u8(17 + more)? {
        0 => 60_000,
        1 => HOUR_MS,
        2 => 24 * HOUR_MS,
        10 => 3 * HOUR_MS,
        11 => 6 * HOUR_MS,
        12 => 12 * HOUR_MS,
        13 => 1000,
        other => return Err(format!("can't read GRIB2 time unit {other}").into()),
    };
    let from = reference_ms + section.i32(18 + more)? * unit;
    let to = end.map_or(Ok(from), |at| section.time(at))?;
    if to < from { Err("a GRIB2 period ends before it begins".into()) } else { Ok((from, to)) }
}

/// Which forecasts a field is from. Statistics of a kind this doesn't know are refused, since any could pass for another.
fn made(section: Section<'_>) -> Result<Made> {
    match section.u16(7)? {
        2 | 12 => match (section.u8(34)?, section.u8(35)?) {
            // Weighted or not.
            (0 | 1, of) => Ok(Made::Average(of)),
            // NOAA's global ensemble and ECMWF's call it the spread around a cluster's average, and all are in the one cluster.
            (2 | 4, of) => Ok(Made::Spread(of)),
            (other, _) => Err(format!("can't read GRIB2 derived forecast {other}").into()),
        },
        5 | 9 => {
            let of = section.u8(35)?;
            let limit = match section.u8(36)? {
                0 => Limit::Under(section.scaled(37)?),
                1 => Limit::Over(section.scaled(42)?),
                3 => Limit::Over(section.scaled(37)?),
                4 => Limit::Under(section.scaled(42)?),
                other => return Err(format!("can't read GRIB2 probability type {other}").into()),
            };
            Ok(Made::Chance(of, limit))
        }
        _ => Ok(Made::Alone),
    }
}

/// The grid, and how the file's values lie on it.
struct Layout {
    grid: Grid,
    winds_follow_grid: bool,
    /// Every second row runs back the other way.
    turns: bool,
}

/// In flags that also say something else of the grid: winds follow it.
const ALONG_GRID: u8 = 0b1000;

fn layout(section: Section<'_>) -> Result<Layout> {
    let template = section.u16(12)?;
    if section.u8(5)? != 0 || section.u8(10)? != 0 {
        return Err("a GRIB2 grid whose rows differ in length".into());
    }
    let (cols, rows) = (section.u32(30)? as usize, section.u32(34)? as usize);
    if cols < 2 || rows < 2 || cols.checked_mul(rows).is_none_or(|n| n > MOST_POINTS || n != section.u32(6).map_or(0, |n| n as usize)) {
        return Err(format!("a GRIB2 grid of {cols} by {rows}").into());
    }
    match template {
        0 | 40 => lat_lon(section, cols, rows, template == 40),
        30 => lambert(section, cols, rows),
        other => Err(format!("can't read GRIB2 grid template 3.{other}").into()),
    }
}

fn lat_lon(section: Section<'_>, cols: usize, rows: usize, is_gaussian: bool) -> Result<Layout> {
    if !matches!(section.u32(38)?, 0 | u32::MAX) {
        return Err("a GRIB2 grid in units of its own".into());
    }
    let Scan { west, turns, .. } = scan(section, 71)?;
    let from = [section.degrees(46)?, section.degrees(50)?];
    let to = [section.degrees(55)?, section.degrees(59)?];
    // A Gaussian grid's rows are a hair off even steps, which suits the sums of the model it's from. Placed evenly, none is
    // more than a fiftieth of a cell out, so long as they're all there from pole to pole.
    if is_gaussian && (section.u32(67)? as usize * 2 != rows || (from[0] + to[0]).abs() > 1e-3 || 90.0 - from[0].abs() > 180.0 / rows as f64) {
        return Err(format!("a Gaussian GRIB2 grid of {rows} rows from {} to {}", from[0], to[0]).into());
    }
    Ok(Layout { grid: Grid::lat_lon(cols, rows, from, to, west)?, winds_follow_grid: section.u8(54)? & ALONG_GRID != 0, turns })
}

fn lambert(section: Section<'_>, cols: usize, rows: usize) -> Result<Layout> {
    if section.u8(63)? & 0x80 != 0 {
        return Err("a GRIB2 grid seen from the south pole".into());
    }
    let Scan { west, north, turns } = scan(section, 64)?;
    let cell_m = [section.u32(55)? as f64 / 1000.0 * if west { -1.0 } else { 1.0 }, section.u32(59)? as f64 / 1000.0 * if north { 1.0 } else { -1.0 }];
    let from = [section.degrees(38)?, section.degrees(42)?];
    let true_lats = [section.degrees(65)?, section.degrees(69)?];
    let grid = Grid::lambert(cols, rows, from, cell_m, section.degrees(51)?, true_lats, earth_m(section)?)?;
    Ok(Layout { grid, winds_follow_grid: section.u8(46)? & ALONG_GRID != 0, turns })
}

/// Which way columns and rows run, and whether every second row turns back.
struct Scan {
    west: bool,
    north: bool,
    turns: bool,
}

/// Rows have to run one after another.
fn scan(section: Section<'_>, at: usize) -> Result<Scan> {
    /// Columns before rows, or rows set off from one another.
    const UNREADABLE: u8 = 0b0010_1111;
    let flags = section.u8(at)?;
    if flags & UNREADABLE != 0 {
        return Err(format!("can't read GRIB2 scanning mode {flags}").into());
    }
    Ok(Scan { west: flags & 0x80 != 0, north: flags & 0x40 != 0, turns: flags & 0x10 != 0 })
}

/// The earth's radius. A projection onto anything but a sphere would need other sums.
fn earth_m(section: Section<'_>) -> Result<f64> {
    match section.u8(14)? {
        0 => Ok(6_367_470.0),
        1 => {
            let radius = section.u32(16)? as f64 / 10f64.powi(section.u8(15)? as i32);
            if (6.3e6..6.5e6).contains(&radius) { Ok(radius) } else { Err("a GRIB2 grid on another planet".into()) }
        }
        6 => Ok(6_371_229.0),
        8 => Ok(6_371_200.0),
        other => Err(format!("can't read GRIB2 earth shape {other}").into()),
    }
}

// ---- values

/// A value is `(reference + raw * 2^binary) / 10^decimal`.
struct Scaling {
    reference: f64,
    step: f64,
    decimal: f64,
}

impl Scaling {
    /// NaN for anything past belief.
    fn value(&self, raw: f64) -> f32 {
        let value = ((self.reference + raw * self.step) * self.decimal) as f32;
        if value.is_finite() { value } else { f32::NAN }
    }
}

/// `present` has a bit for each cell, set where there's a value.
fn values(packing: Section<'_>, present: Option<&[u8]>, data: Section<'_>, cells: usize) -> Result<Vec<f32>> {
    let count = packing.u32(5)? as usize;
    let fits = match present {
        Some(map) => map.len() == cells.div_ceil(8) && map.iter().map(|b| b.count_ones() as usize).sum::<usize>() >= count,
        None => count == cells,
    };
    if !fits || count > cells {
        return Err(format!("{count} GRIB2 values for {cells} cells").into());
    }
    let scaling =
        Scaling { reference: f32::from_be_bytes(packing.bytes(11)?) as f64, step: 2f64.powi(packing.i16(15)?), decimal: 10f64.powi(-packing.i16(17)?) };
    let (bits, data) = (packing.u8(19)? as u32, data.after(5)?);
    if bits > 32 {
        return Err(format!("GRIB2 values of {bits} bits").into());
    }
    let template = packing.u16(9)?;
    let packed: Vec<f32> = match template {
        // The same everywhere, whatever the packing.
        0 | 42 if bits == 0 => vec![scaling.value(0.0); count],
        2 | 3 if packing.u32(31)? == 0 => vec![scaling.value(0.0); count],
        0 => {
            let mut from = Bits::new(data);
            from.check(count, bits)?;
            (0..count).map(|_| Ok(scaling.value(from.take(bits)? as f64))).collect::<Result<_>>()?
        }
        2 => complex(packing, data, count, &scaling, None)?,
        3 => complex(packing, data, count, &scaling, Some((packing.u8(47)?, packing.u8(48)?)))?,
        42 => {
            let raw = aec::unpack(data, bits as u8, packing.u8(21)?, packing.u8(22)?, packing.u16(23)?, count)?;
            raw.into_iter().map(|raw| scaling.value(raw as f64)).collect()
        }
        other => return Err(format!("can't read GRIB2 packing 5.{other}").into()),
    };
    let Some(map) = present else { return Ok(packed) };
    let mut packed = packed.into_iter();
    Ok((0..cells).map(|i| if map[i / 8] & (0x80 >> (i % 8)) == 0 { f32::NAN } else { packed.next().unwrap_or(f32::NAN) }).collect())
}

/// Reads numbers of any width up to 32 bits, one after another.
struct Bits<'a> {
    bytes: &'a [u8],
    /// The next bits, at the bottom, and how many.
    held: u64,
    count: u32,
}

impl<'a> Bits<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, held: 0, count: 0 }
    }

    /// Whether there are enough bits left, before making room for what they hold.
    fn check(&self, numbers: usize, bits: u32) -> Result<()> {
        let left = self.bytes.len() as u64 * 8 + self.count as u64;
        if numbers as u64 * bits as u64 > left { Err("GRIB2 data is cut short".into()) } else { Ok(()) }
    }

    fn take(&mut self, bits: u32) -> Result<u32> {
        while self.count < bits {
            let (&next, rest) = self.bytes.split_first().ok_or("GRIB2 data is cut short")?;
            (self.held, self.count, self.bytes) = (self.held << 8 | next as u64, self.count + 8, rest);
        }
        self.count -= bits;
        let mask = (1u64 << bits) - 1;
        Ok((self.held >> self.count & mask) as u32)
    }

    /// Skips to the next whole byte, where each list starts.
    fn align(&mut self) {
        self.count -= self.count % 8;
    }

    fn list(&mut self, numbers: usize, bits: u32) -> Result<Vec<u32>> {
        self.check(numbers, bits)?;
        let list = (0..numbers).map(|_| self.take(bits)).collect();
        self.align();
        list
    }
}

/// Unpacks groups of values, each with its own reference, width and length. `differences` is how many times the
/// values were taken from their neighbours, and how many octets hold what that needs to be undone.
fn complex(packing: Section<'_>, data: &[u8], count: usize, scaling: &Scaling, differences: Option<(u8, u8)>) -> Result<Vec<f32>> {
    let bits = packing.u8(19)? as u32;
    let missing = packing.u8(22)?;
    if missing > 2 {
        return Err(format!("can't read GRIB2 missing values {missing}").into());
    }
    let groups = packing.u32(31)? as usize;
    let (least_width, width_bits) = (packing.u8(35)? as u32, packing.u8(36)? as u32);
    let (least_length, length_step, last_length, length_bits) =
        (packing.u32(37)? as u64, packing.u8(41)? as u64, packing.u32(42)? as u64, packing.u8(46)? as u32);
    if groups > count || width_bits > 32 || length_bits > 32 {
        return Err(format!("{groups} GRIB2 groups for {count} values").into());
    }
    let (mut undo, data) = Undo::start(differences, data)?;
    let mut from = Bits::new(data);
    let references = from.list(groups, bits)?;
    let widths = from.list(groups, width_bits)?;
    let lengths = from.list(groups, length_bits)?;
    let mut out: Vec<f32> = Vec::with_capacity(count);
    let mut keep = |raw: Option<i64>| raw.map_or(f32::NAN, |raw| scaling.value(undo.next(raw) as f64));
    for (i, (reference, width)) in references.into_iter().zip(widths).enumerate() {
        let length = if i + 1 == groups { last_length } else { least_length + lengths[i] as u64 * length_step };
        let width = width.checked_add(least_width).filter(|w| *w <= 32).ok_or("a GRIB2 group is too wide")?;
        if length > (count - out.len()) as u64 {
            return Err("GRIB2 groups hold too many values".into());
        }
        from.check(length as usize, width)?;
        // All ones stands for a missing value, and one less for a second kind of missing.
        let absent = |raw: u32, bits: u32| {
            let ones = ((1u64 << bits) - 1) as u32;
            missing > 0 && bits > 0 && raw == ones || missing > 1 && bits > 1 && raw == ones - 1
        };
        if width == 0 {
            let value = (!absent(reference, bits)).then_some(reference as i64);
            out.extend((0..length).map(|_| keep(value)));
            continue;
        }
        for _ in 0..length {
            let raw = from.take(width)?;
            out.push(keep((!absent(raw, width)).then_some(reference as i64 + raw as i64)));
        }
    }
    if out.len() != count {
        return Err(format!("{} GRIB2 values where there should be {count}", out.len()).into());
    }
    Ok(out)
}

/// Turns differences back into values, one after another. Missing ones take no part. Sums wrap, since a damaged file
/// can hold any numbers.
#[derive(Default)]
struct Undo {
    /// How many times differences were taken.
    order: u8,
    /// The first values, which aren't differences.
    firsts: [Option<i64>; 2],
    /// The least of the differences, which was taken from them all.
    least: i64,
    before: i64,
    last: i64,
}

impl Undo {
    /// Reads what comes before the groups: the first values and the least difference, in so many octets each. Gives the rest too.
    fn start(differences: Option<(u8, u8)>, data: &[u8]) -> Result<(Self, &[u8])> {
        let Some((order, octets)) = differences else { return Ok((Self::default(), data)) };
        if !matches!((order, octets), (1 | 2, 1..=4)) {
            return Err(format!("can't read GRIB2 differences of order {order} in {octets} octets").into());
        }
        let (start, data) = data.split_at_checked((order as usize + 1) * octets as usize).ok_or("GRIB2 data is cut short")?;
        let signed = |bytes: &[u8]| {
            let raw = bytes.iter().fold(0i64, |n, &byte| n << 8 | byte as i64);
            let top = 1i64 << (bytes.len() * 8 - 1);
            if raw & top == 0 { raw } else { -(raw ^ top) }
        };
        let mut starts = start.chunks(octets as usize).map(signed);
        let firsts = [starts.next(), starts.next().filter(|_| order == 2)];
        let least = signed(&start[order as usize * octets as usize..]);
        Ok((Self { order, firsts, least, ..Self::default() }, data))
    }

    fn next(&mut self, raw: i64) -> i64 {
        let next = match (self.order, self.firsts[0].take().or_else(|| self.firsts[1].take())) {
            (0, _) => return raw,
            (_, Some(first)) => first,
            (order, None) => {
                let slope = if order == 2 { self.last.wrapping_sub(self.before) } else { 0 };
                raw.wrapping_add(self.least).wrapping_add(self.last).wrapping_add(slope)
            }
        };
        (self.before, self.last) = (self.last, next);
        next
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2026-12-26 15:00 UTC.
    const RUN_MS: i64 = 1_798_297_200_000;

    /// Writes numbers of any width.
    #[derive(Default)]
    struct Writer {
        bytes: Vec<u8>,
        used: u32,
    }

    impl Writer {
        fn put(&mut self, value: u32, bits: u32) {
            for bit in (0..bits).rev() {
                if self.used.is_multiple_of(8) {
                    self.bytes.push(0);
                }
                *self.bytes.last_mut().unwrap() |= ((value >> bit & 1) as u8) << (7 - self.used % 8);
                self.used += 1;
            }
        }

        fn list(mut self, values: impl IntoIterator<Item = u32>, bits: u32) -> Self {
            values.into_iter().for_each(|v| self.put(v, bits));
            self.used = self.used.next_multiple_of(8);
            self
        }
    }

    fn section(number: u8, body: &[u8]) -> Vec<u8> {
        [&(body.len() as u32 + 5).to_be_bytes()[..], &[number], body].concat()
    }

    fn message(sections: &[Vec<u8>]) -> Vec<u8> {
        let length = 20 + sections.iter().map(Vec::len).sum::<usize>() as u64;
        [b"GRIB\0\0\0\x02", &length.to_be_bytes()[..], &sections.concat(), b"7777"].concat()
    }

    fn start() -> Vec<u8> {
        section(1, &[&[0, 7, 0, 0, 2, 1, 1][..], &2026u16.to_be_bytes(), &[12, 26, 15, 0, 0, 0, 1]].concat())
    }

    /// 4 columns by 3 rows from 40 N 100 W, a degree apart, southward.
    fn small_grid() -> Vec<u8> {
        let mut body = vec![0; 67];
        let mut put = |octet: usize, value: u32| body[octet - 6..octet - 2].copy_from_slice(&value.to_be_bytes());
        for (octet, value) in
            [(7, 12), (31, 4), (35, 3), (47, 40_000_000), (51, 260_000_000), (56, 38_000_000), (60, 263_000_000), (64, 1_000_000), (68, 1_000_000)]
        {
            put(octet, value);
        }
        section(3, &body)
    }

    fn six_hours_on() -> Vec<u8> {
        let mut body = vec![0; 29];
        body[12] = 1;
        body[13..17].copy_from_slice(&6u32.to_be_bytes());
        section(4, &body)
    }

    fn no_bitmap() -> Vec<u8> {
        section(6, &[255])
    }

    /// Reference 100, in steps of 0.2: twice a value, over ten.
    fn packing(template: u16, count: u32, bits: u8, rest: &[u8]) -> Vec<u8> {
        let head = [&count.to_be_bytes()[..], &template.to_be_bytes(), &1000f32.to_be_bytes(), &1u16.to_be_bytes(), &1u16.to_be_bytes(), &[bits, 0]].concat();
        section(5, &[&head, rest].concat())
    }

    fn plain(count: u32) -> [Vec<u8>; 2] {
        [packing(0, count, 5, &[]), section(7, &Writer::default().list(0..count, 5).bytes)]
    }

    #[test]
    fn a_file_of_many_messages_says_what_each_one_is() {
        let [five, seven] = plain(12);
        // Relative humidity 2 m up, then the wind on a level of 92,500 Pa, given as 925 with a scale of -2.
        let level = |what: [u8; 2], level: [u8; 6]| {
            let mut body = vec![0; 29];
            body[4..6].copy_from_slice(&what);
            body[12] = 1;
            body[17..23].copy_from_slice(&level);
            body[23] = 255;
            section(4, &body)
        };
        let whole = |four: Vec<u8>| message(&[start(), small_grid(), four, five.clone(), no_bitmap(), seven.clone()]);
        let file = [whole(level([1, 1], [103, 0, 0, 0, 0, 2])), whole(level([2, 2], [100, 0x82, 0, 0, 3, 157]))].concat();
        let labels: Vec<Label> = split(&file).map(|m| read_labelled(m.unwrap()).unwrap()[0].0).collect();
        assert_eq!(labels[0], Label { what: [0, 1, 1], level: (103, 2.0), is_layer: false });
        assert_eq!(labels[1], Label { what: [0, 2, 2], level: (100, 92_500.0), is_layer: false });
        let cut: Vec<bool> = split(&file[..file.len() - 1]).map(|m| m.is_ok()).collect();
        assert_eq!(cut, [true, false], "a file cut short says so");
        assert_eq!(split(b"<html>no such file</html>").map(|m| m.is_ok()).collect::<Vec<_>>(), [false]);
    }

    fn one(sections: &[Vec<u8>]) -> Result<Message> {
        Ok(read(&message(&[&[start()], sections].concat()))?.remove(0))
    }

    fn close(values: &[f32], wanted: &[Option<f32>]) -> bool {
        values.len() == wanted.len() && values.iter().zip(wanted).all(|(v, w)| w.map_or(v.is_nan(), |w| (v - w).abs() < 1e-3))
    }

    #[test]
    fn simple_packing() {
        let [five, seven] = plain(12);
        let read = one(&[small_grid(), six_hours_on(), five, no_bitmap(), seven]).unwrap();
        assert!(close(&read.values, &std::array::from_fn::<_, 12, _>(|i| Some(100.0 + 0.2 * i as f32))), "{:?}", read.values);
        assert_eq!((read.reference_ms, read.from_ms, read.to_ms), (RUN_MS, RUN_MS + 6 * HOUR_MS, RUN_MS + 6 * HOUR_MS));
        assert_eq!((read.grid.cols, read.grid.rows, read.winds_follow_grid), (4, 3, false));
        let place = crate::geo::Point::from_lat_lon(39.0, -98.0);
        assert_eq!(read.grid.cell(place), Some(6));
        let same = one(&[small_grid(), six_hours_on(), packing(0, 12, 0, &[]), no_bitmap(), section(7, &[])]).unwrap();
        assert!(close(&same.values, &[Some(100.0); 12]), "no bits means one value everywhere");
    }

    #[test]
    fn rows_may_run_back_and_forth() {
        let [five, seven] = plain(12);
        let turned = |flags: u8| {
            let mut grid = small_grid();
            grid[71] = flags;
            one(&[grid, six_hours_on(), five.clone(), no_bitmap(), seven.clone()])
        };
        let wanted = [0, 1, 2, 3, 7, 6, 5, 4, 8, 9, 10, 11].map(|raw| Some(100.0 + 0.2 * raw as f32));
        assert!(close(&turned(0x10).unwrap().values, &wanted));
        assert!(turned(0x20).is_err() && turned(0x01).is_err());
    }

    #[test]
    fn a_gaussian_grid_needs_all_its_rows() {
        let gaussian = |count: u32, from: i32, to: i32| {
            let mut body = vec![0; 67];
            let mut put = |octet: usize, value: u32| body[octet - 6..octet - 2].copy_from_slice(&value.to_be_bytes());
            // Eight columns by four rows, and how many rows there are to each side of the equator.
            for (octet, value) in [(7, 32), (31, 8), (35, 4), (47, from as u32), (51, 0), (56, to as u32), (60, 315_000_000), (64, 45_000_000), (68, count)] {
                put(octet, value);
            }
            body[7..9].copy_from_slice(&40u16.to_be_bytes());
            let [five, seven] = plain(32);
            one(&[section(3, &body), six_hours_on(), five, no_bitmap(), seven])
        };
        // South of the equator is a sign bit, not a two's complement.
        let south = |millionths: i32| (millionths as u32 | 1 << 31) as i32;
        let grid = gaussian(2, 59_444_408, south(59_444_408)).unwrap().grid;
        assert_eq!((grid.cols, grid.rows), (8, 4));
        assert_eq!(grid.cell(crate::geo::Point::from_lat_lon(19.9, 90.0)), Some(10));
        assert!(gaussian(3, 59_444_408, south(59_444_408)).is_err(), "rows missing");
        assert!(gaussian(2, 59_444_408, south(19_875_719)).is_err(), "part of the world");
        assert!(gaussian(2, 19_875_719, south(19_875_719)).is_err(), "far from the poles");
    }

    #[test]
    fn a_bitmap_says_which_cells_have_values() {
        let [five, seven] = plain(3);
        let sections = [small_grid(), six_hours_on(), five, section(6, &[0, 0b0100_0001, 0b1000_0000]), seven];
        let mut wanted = [None; 12];
        (wanted[1], wanted[7], wanted[8]) = (Some(100.0), Some(100.2), Some(100.4));
        assert!(close(&one(&sections).unwrap().values, &wanted));
        for bad in [&[0, 0b0100_0001][..], &[0, 0b0100_0000, 0b1000_0000], &[7, 0, 0]] {
            let mut sections = sections.clone();
            sections[3] = section(6, bad);
            assert!(one(&sections).is_err());
        }
    }

    #[test]
    fn two_fields_may_share_a_message_and_a_bitmap() {
        let [five, seven] = plain(3);
        let both = [
            start(),
            small_grid(),
            six_hours_on(),
            five.clone(),
            section(6, &[0, 0b0100_0001, 0b1000_0000]),
            seven.clone(),
            six_hours_on(),
            five,
            section(6, &[254]),
            seven,
        ];
        let fields = read(&message(&both)).unwrap();
        assert_eq!((fields.len(), fields[0].values.len()), (2, 12));
        assert!(fields[0].values.iter().zip(&fields[1].values).all(|(a, b)| a.to_bits() == b.to_bits()));
        assert!(read(&message(&both[..8])).is_err(), "a field without its values");
        assert!(read(&message(&[start()])).is_err());
    }

    /// Groups of 3, 4 and 5 values, in 3 bits, none and 4, from references of 3, 9 and 1.
    fn groups(template: u16, missing: u8, differences: &[u8], start: &[u8], lists: [&[u32]; 2]) -> [Vec<u8>; 2] {
        let rest = [&[1, missing][..], &[0; 8], &3u32.to_be_bytes(), &[0, 4], &2u32.to_be_bytes(), &[1], &5u32.to_be_bytes(), &[3], differences].concat();
        let data = Writer { bytes: start.to_vec(), used: start.len() as u32 * 8 };
        let mut data = data.list([3, 9, 1], 5).list([3, 0, 4], 4).list([1, 2, 0], 3);
        // The groups' own values run on without a break.
        lists[0].iter().for_each(|v| data.put(*v, 3));
        lists[1].iter().for_each(|v| data.put(*v, 4));
        [packing(template, 12, 5, &rest), section(7, &data.bytes)]
    }

    #[test]
    fn complex_packing_with_missing_values() {
        let lists = |missing: u8| groups(2, missing, &[], &[], [&[0, 7, 2], &[1, 15, 14, 0, 6]]);
        let raw = |missing: u8| {
            let [five, seven] = lists(missing);
            one(&[small_grid(), six_hours_on(), five, no_bitmap(), seven]).unwrap().values
        };
        let value = |raw: u32| Some(100.0 + 0.2 * raw as f32);
        let all = [3, 10, 5, 9, 9, 9, 9, 2, 16, 15, 1, 7].map(value);
        assert!(close(&raw(0), &all), "{:?}", raw(0));
        let mut one_kind = all;
        (one_kind[1], one_kind[8]) = (None, None);
        assert!(close(&raw(1), &one_kind));
        one_kind[9] = None;
        assert!(close(&raw(2), &one_kind));
    }

    #[test]
    fn differences_are_undone() {
        // Groups hold 3 10 5, 9 9 9 9 and 2 16 15 1 7. Firsts and the least difference come in two octets each.
        let differences = [3i64, 10, 5, 9, 9, 9, 9, 2, 16, 15, 1, 7];
        let least = -8;
        for order in [1usize, 2] {
            let mut wanted = vec![50i64, 47];
            wanted.truncate(order);
            for difference in &differences[order..] {
                let last = wanted[wanted.len() - 1];
                let slope = if order == 2 { last - wanted[wanted.len() - 2] } else { 0 };
                wanted.push(difference + least + last + slope);
            }
            let start: Vec<u8> = [&[0u8, 50, 0, 47][..order * 2], &[0x80, 8]].concat();
            let [five, seven] = groups(3, 0, &[order as u8, 2], &start, [&[0, 7, 2], &[1, 15, 14, 0, 6]]);
            let values = one(&[small_grid(), six_hours_on(), five, no_bitmap(), seven]).unwrap().values;
            let wanted: Vec<_> = wanted.iter().map(|raw| Some(100.0 + 0.2 * *raw as f32)).collect();
            assert!(close(&values, &wanted), "order {order}: {values:?}");
        }
    }

    #[test]
    fn a_period_ends_when_it_says() {
        let mut body = vec![0; 53];
        body[..4].copy_from_slice(&[0, 0, 0, 8]);
        body[12] = 1;
        body[13..17].copy_from_slice(&5u32.to_be_bytes());
        body[29..36].copy_from_slice(&[0x07, 0xea, 12, 26, 21, 0, 0]);
        let [five, seven] = plain(12);
        let read = one(&[small_grid(), section(4, &body), five.clone(), no_bitmap(), seven.clone()]).unwrap();
        assert_eq!((read.from_ms, read.to_ms), (RUN_MS + 5 * HOUR_MS, RUN_MS + 6 * HOUR_MS));
        body[33] = 19;
        assert!(one(&[small_grid(), section(4, &body), five, no_bitmap(), seven]).is_err(), "it ends before it begins");
    }

    /// The section that says what a message is, from files of NOAA's and ECMWF's of 26 and 27 December 2026.
    const EAS_RAIN: &str =
        "0000004704000000090108c500880000000100000024010000000000ff00000000000006010000000000030000319c07ea0c1d0c00000100000000010201000000180100000000";
    const EURO_GUSTS: &str =
        "000000470400000009021605ffa1000000010000000067000000000affffffffffff000003000000000fffffffffff07ea0c1b0c00000100000000020201000000180d000001c2";
    const EURO_SPREAD: &str = "000000240400000002030004ffa1000000010000001865ffffffffffffffffffffff0233";
    const REFS_SPREAD: &str = "0000002404000000020201040088000000010000003c67000000000aff00000000000406";
    const REFS_AVERAGE: &str = "0000002404000000020000040088000000010000003c670000000002ff00000000000106";
    const GEFS_RAIN: &str = "0000003c040000000c010804006b0000000100000012010000000000ff0000000000001e07ea0c1b120000010000000001020100000006ff00000000";
    const FREEZING: &str = "0000002f040000000500000400880000000100000018670000000002ff0000000000000e000300042afe0300000000";

    /// Reads a small message with that section in it.
    fn of(section_4: &[u8]) -> Result<Message> {
        let [five, seven] = plain(12);
        one(&[small_grid(), section_4.to_vec(), five, no_bitmap(), seven])
    }

    fn bytes(hex: &str) -> Vec<u8> {
        (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap()).collect()
    }

    #[test]
    fn averages_spreads_and_chances_say_so_and_of_how_many() {
        let made = |hex| of(&bytes(hex)).unwrap().made;
        assert_eq!(made(REFS_AVERAGE), Made::Average(6));
        assert_eq!(made(GEFS_RAIN), Made::Average(30));
        assert_eq!(made(REFS_SPREAD), Made::Spread(6));
        assert_eq!(made(EURO_SPREAD), Made::Spread(51));
        assert_eq!(made(EAS_RAIN), Made::Chance(6, Limit::Over(12.7)));
        assert_eq!(made(FREEZING), Made::Chance(14, Limit::Under(273.15)));
        // ECMWF gives the same kind of limit in the other place, and doesn't count its forecasts.
        assert_eq!(made(EURO_GUSTS), Made::Chance(0, Limit::Over(15.0)));
        assert_eq!(one(&[small_grid(), six_hours_on(), packing(0, 12, 0, &[]), no_bitmap(), section(7, &[])]).unwrap().made, Made::Alone);
    }

    #[test]
    fn a_period_of_many_forecasts_ends_when_it_says() {
        let ends = |hex| of(&bytes(hex)).unwrap().to_ms - RUN_MS;
        assert_eq!(ends(GEFS_RAIN), 27 * HOUR_MS);
        assert_eq!(ends(EAS_RAIN), 69 * HOUR_MS);
        assert_eq!(ends(EURO_GUSTS), 21 * HOUR_MS);
    }

    #[test]
    fn statistics_of_other_kinds_are_refused() {
        let with = |hex, at: usize, value| {
            let mut section = bytes(hex);
            section[at] = value;
            of(&section)
        };
        for kind in [3, 5, 6, 7, 200, 255] {
            assert!(with(REFS_AVERAGE, 34, kind).is_err(), "derived forecast {kind}");
        }
        for kind in [2, 5, 255] {
            assert!(with(EAS_RAIN, 36, kind).is_err(), "probability type {kind}");
        }
        // The largest and smallest of many, a percentile, and one that's for a circle rather than a place.
        for template in [3, 4, 6, 10, 13, 43] {
            assert!(with(REFS_AVERAGE, 8, template).is_err(), "template 4.{template}");
        }
        assert!(of(&bytes(REFS_AVERAGE)[..34]).is_err() && of(&bytes(EAS_RAIN)[..40]).is_err(), "cut short");
    }

    #[test]
    fn a_total_is_of_as_many_as_its_smallest_part_and_never_of_two_kinds() {
        assert_eq!(Made::Average(14).with(Made::Average(6)).unwrap(), Made::Average(6));
        assert_eq!(Made::Alone.with(Made::Alone).unwrap(), Made::Alone);
        for (a, b) in [(Made::Alone, Made::Average(14)), (Made::Spread(6), Made::Spread(6)), (Made::Average(6), Made::Spread(6))] {
            assert!(a.with(b).is_err() && b.with(a).is_err());
        }
    }

    /// Where HRRR has freezing rain, cut from its file for 6 hours after 15 UTC on 2026-12-26.
    const FREEZING_RAIN: &[u8] = include_bytes!("../../assets/example-forecast.grib2");

    #[test]
    fn a_real_message_reads_as_eccodes_has_it() {
        let read = read(FREEZING_RAIN).unwrap().remove(0);
        assert_eq!((read.grid.cols, read.grid.rows, read.winds_follow_grid), (1799, 1059, true));
        assert_eq!((read.reference_ms, read.to_ms), (RUN_MS, RUN_MS + 6 * HOUR_MS));
        let icy: Vec<usize> = read.values.iter().enumerate().filter(|v| *v.1 == 1.0).map(|v| v.0).collect();
        assert!(read.values.iter().all(|v| *v == 0.0 || *v == 1.0));
        assert_eq!((icy.len(), icy[0], icy[icy.len() - 1], icy.iter().sum::<usize>()), ECCODES);
    }

    const ECCODES: (usize, usize, usize, usize) = (2128, 1_187_525, 1_894_572, 3_610_690_967);

    /// A damaged file may read wrong, but must never panic or ask for memory without end.
    #[test]
    fn damaged_and_cut_off_files_do_no_harm() {
        let [five, seven] = plain(3);
        let bitmapped = message(&[start(), small_grid(), six_hours_on(), five, section(6, &[0, 0b0100_0001, 0b1000_0000]), seven]);
        let [five, seven] = groups(3, 2, &[2, 2], &[0, 50, 0, 47, 0x80, 8], [&[0, 7, 2], &[1, 15, 14, 0, 6]]);
        let differenced = message(&[start(), small_grid(), six_hours_on(), five, no_bitmap(), seven]);
        for good in [bitmapped, differenced] {
            read(&good).unwrap();
            for end in 0..good.len() {
                assert!(read(&good[..end]).is_err(), "cut off after {end} bytes");
                // The same, but claiming to be whole.
                let mut short = [&good[..end], b"7777"].concat();
                if end >= 16 {
                    short[8..16].copy_from_slice(&(end as u64 + 4).to_be_bytes());
                    read(&short).ok();
                }
            }
            for at in 0..good.len() {
                for value in [0, 1, 0x7f, 0x80, 0xff, good[at].wrapping_add(1), good[at] ^ 0x10] {
                    let mut bad = good.clone();
                    bad[at] = value;
                    read(&bad).ok();
                }
            }
        }
        // The real one takes too long to try every byte of.
        for at in (0..FREEZING_RAIN.len()).step_by(23) {
            let mut bad = FREEZING_RAIN.to_vec();
            bad[at] ^= 0x55;
            read(&bad).ok();
        }
    }

    /// Writes what Doppler makes of `$GRIB`, for comparing with another decoder: 32-bit floats to `$GRIB.f32`.
    #[test]
    #[ignore = "needs a file"]
    fn forecast_dump() {
        let path = std::env::var("GRIB").expect("GRIB names a file with one message");
        let start = std::time::Instant::now();
        let fields = read(&std::fs::read(&path).unwrap()).unwrap();
        println!("read in {:?}: {:?}", start.elapsed(), fields.iter().map(|f| (f.grid, f.from_ms, f.to_ms, f.winds_follow_grid)).collect::<Vec<_>>());
        let values: Vec<u8> = fields.iter().flat_map(|f| &f.values).flat_map(|v| v.to_le_bytes()).collect();
        std::fs::write(path + ".f32", values).unwrap();
    }
}
