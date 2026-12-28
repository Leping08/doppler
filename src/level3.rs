//! NOAA's public bucket of Level III products, and the message each of its files holds.
//!
//! Files have names such as `TLX_NST_2026_12_26_14_50_21`: the radar without its first letter, the product,
//! and when its volume or scan began.

pub mod radials;

use crate::feed::{Get, tags};
use crate::geo::{Point, Site, distance_bearing};
use crate::net::Result;

pub const BUCKET: &str = "https://unidata-nexrad-level3.s3.amazonaws.com";
/// The header each message begins with, and each table in one.
pub const HEADER: usize = 120;
const TIME: &str = "%Y_%m_%d_%H_%M_%S";

/// When the volume in a name began, in Unix milliseconds.
pub fn starts(time: &str) -> Option<i64> {
    let time = jiff::civil::DateTime::strptime(TIME, time).ok()?;
    Some(time.to_zoned(jiff::tz::TimeZone::UTC).ok()?.timestamp().as_millisecond())
}

/// A time as names have it.
pub fn stamp(ms: i64) -> Result<String> {
    Ok(jiff::Timestamp::from_millisecond(ms)?.strftime(TIME).to_string())
}

/// A file's name, or without a time, how the names of all of a product's files begin.
pub fn key(site: &Site, product: &str, time: &str) -> String {
    format!("{}_{product}_{time}", &site.id[1..])
}

/// The times in the names of a product's files, those after `after`.
pub fn times<T: FromIterator<String>>(get: Get<'_>, site: &Site, product: &str, after: &str) -> Result<T> {
    let prefix = key(site, product, "");
    let listing = String::from_utf8(get(&format!("{BUCKET}/?list-type=2&prefix={prefix}&start-after={prefix}{after}"))?)?;
    Ok(tags(&listing, "Key").filter_map(|k| k.strip_prefix(&prefix)).filter(|t| starts(t).is_some()).map(str::to_owned).collect())
}

pub struct Message<'a> {
    /// All of it, header first.
    pub body: &'a [u8],
    /// When its volume or scan began, in Unix milliseconds.
    pub ms: i64,
}

impl<'a> Message<'a> {
    /// Skips the two lines that address the file, and checks that it's whole, of this kind, and from this radar.
    pub fn open(file: &'a [u8], code: i16, site: &Site) -> Result<Self> {
        const NEAR_M: f64 = 20_000.0;
        const END: &[u8] = b"\r\r\n";
        let ends: Vec<usize> = file.windows(END.len()).take(120).enumerate().filter(|(_, w)| *w == END).map(|(i, _)| i + END.len()).collect();
        let body = file.get(*ends.get(1).ok_or("no heading")?..).unwrap_or_default();
        if body.len() < HEADER || i16_at(body, 0) != Some(code) || i16_at(body, 18) != Some(-1) {
            return Err("not the product asked for".into());
        }
        let length = i32_at(body, 8).and_then(|n| usize::try_from(n).ok()).unwrap_or(0);
        let body = body.get(..length).filter(|b| b.len() >= HEADER).ok_or("a file cut short")?;
        let degrees = |at| i32_at(body, at).map_or(f64::NAN, |v| v as f64 / 1000.0);
        let (lat, lon) = (degrees(20), degrees(24));
        if !((-85.0..=85.0).contains(&lat) && distance_bearing(site.at, Point::from_lat_lon(lat, lon)).0 < NEAR_M) {
            return Err("a product from another radar".into());
        }
        let (day, second) = (i16_at(body, 40).unwrap_or(0) as i64, i32_at(body, 42).unwrap_or(0) as i64);
        Ok(Self { body, ms: ((day - 1) * 86_400 + second) * 1000 })
    }

    /// What follows a block's own header, or `None` when the message has no such block.
    pub fn block(&self, pointer: usize, id: i16) -> Result<Option<&'a [u8]>> {
        let start = i32_at(self.body, pointer).and_then(|n| usize::try_from(n).ok()).and_then(|n| n.checked_mul(2)).ok_or("a bad offset")?;
        if start == 0 {
            return Ok(None);
        }
        let block = self.body.get(start..).unwrap_or_default();
        let length = i32_at(block, 4).and_then(|n| usize::try_from(n).ok()).unwrap_or(0);
        let whole = i16_at(block, 0) == Some(-1) && i16_at(block, 2) == Some(id);
        Ok(Some(block.get(8..length).filter(|_| whole).ok_or("a damaged block")?))
    }
}

pub fn i16_at(bytes: &[u8], at: usize) -> Option<i16> {
    Some(i16::from_be_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

pub fn i32_at(bytes: &[u8], at: usize) -> Option<i32> {
    Some(i32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}
