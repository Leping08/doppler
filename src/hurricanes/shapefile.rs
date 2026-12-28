//! Opens the zipped shapefiles the Hurricane Center publishes: just enough of three old formats to read them.
//!
//! A file from the internet may be damaged or worse, so every length is checked against the bytes at hand, and nothing
//! is unpacked past a limit.

use std::collections::HashMap;
use std::io::Read;

use crate::net::Result;

/// The largest file in a zip here is about a megabyte.
const MOST_BYTES: u64 = 8 << 20;
const MOST_FILES: usize = 200;
const MOST_ROWS: usize = 5000;
const CUT_OFF: &str = "a file that was cut off";

/// The first file in a zip whose name ends this way, or `None` if there isn't one.
pub fn unzip(zip: &[u8], ending: &str) -> Result<Option<Vec<u8>>> {
    const END: &[u8] = b"PK\x05\x06";
    const LISTED: &[u8] = b"PK\x01\x02";
    let end = zip.windows(END.len()).rposition(|w| w == END).ok_or("not a zip file")?;
    let mut at = long(zip, end + 16)?;
    for _ in 0..short(zip, end + 10)?.min(MOST_FILES) {
        if part(zip, at, LISTED.len())? != LISTED {
            return Err("a zip file with a damaged list".into());
        }
        let (name, extra, comment) = (short(zip, at + 28)?, short(zip, at + 30)?, short(zip, at + 32)?);
        if part(zip, at + 46, name)?.ends_with(ending.as_bytes()) {
            return unpack(zip, at).map(Some);
        }
        at += 46 + name + extra + comment;
    }
    Ok(None)
}

/// Unpacks the file whose place in a zip's list is here.
fn unpack(zip: &[u8], listed: usize) -> Result<Vec<u8>> {
    const FILE: &[u8] = b"PK\x03\x04";
    let (method, packed, from) = (short(zip, listed + 10)?, long(zip, listed + 20)?, long(zip, listed + 42)?);
    if part(zip, from, FILE.len())? != FILE {
        return Err("a zip file with a damaged part".into());
    }
    let body = part(zip, from + 30 + short(zip, from + 26)? + short(zip, from + 28)?, packed)?;
    let mut file = Vec::new();
    match method {
        0 => file.extend_from_slice(body),
        8 => _ = flate2::read::DeflateDecoder::new(body).take(MOST_BYTES + 1).read_to_end(&mut file)?,
        _ => return Err("a zip file packed in another way".into()),
    }
    if file.len() as u64 > MOST_BYTES {
        return Err("a file too large to be right".into());
    }
    Ok(file)
}

/// A row of a shapefile's table, by column.
pub struct Row(HashMap<String, String>);

impl Row {
    pub fn text(&self, column: &str) -> &str {
        self.0.get(column).map_or("", String::as_str)
    }

    /// A number, unless it's the 9999 that stands for none.
    pub fn number(&self, column: &str) -> Option<f64> {
        self.text(column).parse::<f64>().ok().filter(|n| n.is_finite() && *n != 9999.0)
    }
}

/// Reads a table in dBASE's format.
pub fn table(bytes: &[u8]) -> Result<Vec<Row>> {
    const COLUMN: usize = 32;
    let (count, body, width) = (long(bytes, 4)?.min(MOST_ROWS), short(bytes, 8)?, short(bytes, 10)?);
    // Each row starts with a mark that says whether it was deleted.
    let (mut columns, mut from) = (Vec::new(), 1);
    for column in part(bytes, COLUMN, body.saturating_sub(COLUMN))?.as_chunks::<COLUMN>().0.iter().take_while(|c| c[0] != b'\r') {
        let name = column[..11].split(|b| *b == 0).next().unwrap_or_default();
        columns.push((String::from_utf8_lossy(name).into_owned(), from));
        from += column[16] as usize;
    }
    if columns.is_empty() || from != width {
        return Err("a table whose columns don't add up".into());
    }
    let ends = columns.iter().skip(1).map(|c| c.1).chain([width]);
    let columns: Vec<(String, usize, usize)> = columns.iter().zip(ends).map(|((name, from), to)| (name.clone(), *from, to)).collect();
    (0..count)
        .map(|i| {
            let row = part(bytes, body + i * width, width)?;
            Ok(Row(columns.iter().map(|(name, from, to)| (name.clone(), String::from_utf8_lossy(&row[*from..*to]).trim().to_owned())).collect()))
        })
        .collect()
}

/// Reads lines or areas: for each one in the table its parts, and for each part its longitudes and latitudes.
pub fn shapes(bytes: &[u8]) -> Result<Vec<Vec<Vec<[f64; 2]>>>> {
    const HEADER: usize = 100;
    const LINE: usize = 3;
    const AREA: usize = 5;
    const POINT: usize = 16;
    let (mut shapes, mut at) = (Vec::new(), HEADER);
    while at < bytes.len() && shapes.len() < MOST_ROWS {
        // This one length is in the other byte order, and counts pairs of bytes.
        let len = u32::from_be_bytes(array(bytes, at + 4)?) as usize * 2;
        let shape = part(bytes, at + 8, len)?;
        at += 8 + len;
        if !matches!(long(shape, 0)?, LINE | AREA) {
            shapes.push(Vec::new());
            continue;
        }
        let (parts, count) = (long(shape, 36)?, long(shape, 40)?);
        let starts = part(shape, 44, parts.checked_mul(4).ok_or(CUT_OFF)?)?;
        let points = part(shape, 44 + starts.len(), count.checked_mul(POINT).ok_or(CUT_OFF)?)?;
        let points: Vec<[f64; 2]> =
            points.as_chunks::<POINT>().0.iter().map(|p| [0, 8].map(|i| f64::from_le_bytes(std::array::from_fn(|b| p[i + b])))).collect();
        let mut starts: Vec<usize> = starts.as_chunks::<4>().0.iter().map(|b| u32::from_le_bytes(*b) as usize).collect();
        starts.push(count);
        shapes.push(starts.windows(2).map(|w| points.get(w[0]..w[1]).map(<[_]>::to_vec).ok_or(CUT_OFF.into())).collect::<Result<_>>()?);
    }
    Ok(shapes)
}

// ---- numbers and pieces of a file

fn part(bytes: &[u8], from: usize, len: usize) -> Result<&[u8]> {
    Ok(from.checked_add(len).and_then(|to| bytes.get(from..to)).ok_or(CUT_OFF)?)
}

fn array<const N: usize>(bytes: &[u8], from: usize) -> Result<[u8; N]> {
    Ok(part(bytes, from, N)?.try_into()?)
}

fn short(bytes: &[u8], from: usize) -> Result<usize> {
    Ok(u16::from_le_bytes(array(bytes, from)?) as usize)
}

fn long(bytes: &[u8], from: usize) -> Result<usize> {
    Ok(u32::from_le_bytes(array(bytes, from)?) as usize)
}

#[cfg(test)]
mod tests {
    use super::super::advisory;
    use super::*;

    const MILTON: &[u8] = include_bytes!("../../assets/example-hurricanes/al142024-012.zip");
    const PAST: &[u8] = include_bytes!("../../assets/example-hurricanes/al142024-past.zip");

    /// The same numbers every time.
    fn dice(seed: &mut u64) -> usize {
        *seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (*seed >> 33) as usize
    }

    fn damaged(file: &[u8], seed: &mut u64) -> Vec<u8> {
        let mut file = file.to_vec();
        for _ in 0..=dice(seed) % 6 {
            let at = dice(seed) % file.len();
            // Extremes find more than any byte does.
            file[at] = [0, 0xff, 0x7f, 0x80, dice(seed) as u8][dice(seed) % 5];
        }
        if dice(seed).is_multiple_of(4) {
            file.truncate(dice(seed) % file.len());
        }
        file
    }

    #[test]
    fn damaged_files_are_refused_or_read_but_never_crash() {
        let mut seed = 7;
        let table_file = unzip(MILTON, "_5day_pts.dbf").unwrap().unwrap();
        let coasts = unzip(MILTON, "_ww_wwlin.shp").unwrap().unwrap();
        for _ in 0..4000 {
            _ = table(&damaged(&table_file, &mut seed));
            _ = shapes(&damaged(&coasts, &mut seed));
            _ = advisory::past(&damaged(PAST, &mut seed));
            _ = advisory::list(&damaged(include_bytes!("../../assets/example-hurricanes/sample.json"), &mut seed));
        }
        for _ in 0..400 {
            _ = advisory::forecast(&damaged(MILTON, &mut seed));
        }
    }

    #[test]
    fn a_file_cut_off_anywhere_is_never_read_as_a_whole_one() {
        for len in (0..MILTON.len()).step_by(97) {
            assert!(advisory::forecast(&MILTON[..len]).is_err(), "{len} bytes");
        }
        assert!(advisory::forecast(b"<html>Page not found</html>").is_err());
    }
}
