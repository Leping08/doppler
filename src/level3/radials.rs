//! What a radar saw all the way round at one tilt, from a Level III file.

use std::io::Read;

use super::{HEADER, Message, i16_at};
use crate::geo::Site;
use crate::net::Result;

/// The finest of these files have one every half a degree.
const MOST_RADIALS: i16 = 720;

/// A radial's middle, in degrees, and its codes.
pub type Radial = (f32, Vec<u8>);

/// One product's gates, as codes: 0 for no echo, 1 for one that can't be placed, and the rest values.
#[derive(Debug)]
pub struct Radials {
    pub ms: i64,
    pub elevation_deg: f32,
    pub scale: f32,
    pub offset: f32,
    pub gates: usize,
    pub radials: Vec<Radial>,
}

impl Radials {
    pub fn read(file: &[u8], code: i16, site: &Site) -> Result<Self> {
        const MOST_BYTES: u64 = 4 << 20;
        let message = Message::open(file, code, site)?;
        let header = |at: usize| i16_at(message.body, at).unwrap_or(0) as f32 / 10.0;
        let (elevation_deg, least, step) = (header(58), header(60), header(62));
        if !(step > 0.0 && (0.0..=90.0).contains(&elevation_deg)) {
            return Err("an unreadable header".into());
        }
        let mut data = Vec::new();
        bzip2::read::BzDecoder::new(&message.body[HEADER..]).take(MOST_BYTES).read_to_end(&mut data)?;
        let (gates, radials) = radials(&data).ok_or("unreadable radials")?;
        // Code 2 is the least value.
        Ok(Self { ms: message.ms, elevation_deg, scale: 1.0 / step, offset: 2.0 - least / step, gates, radials })
    }

    /// The radial that covers each row of a full circle.
    pub fn rows<const ROWS: usize>(&self) -> [Option<&Radial>; ROWS] {
        let mut rows = [None; ROWS];
        for radial in &self.radials {
            rows[(radial.0 * (ROWS as f32 / 360.0)) as usize % ROWS] = Some(radial);
        }
        rows
    }
}

/// The gates in each radial, and the radials, from a block that holds one packet of them.
fn radials(data: &[u8]) -> Option<(usize, Vec<Radial>)> {
    const DIGITAL: i16 = 16;
    const START: usize = 30;
    const MOST_GATES: i16 = 4000;
    let whole = i16_at(data, 0)? == -1 && i16_at(data, 2)? == 1 && i16_at(data, 16)? == DIGITAL && i16_at(data, 18)? == 0;
    let (gates, count) = (i16_at(data, 20)?, i16_at(data, 28)?);
    if !whole || !(1..=MOST_GATES).contains(&gates) || !(1..=MOST_RADIALS).contains(&count) {
        return None;
    }
    let (gates, mut at) = (gates as usize, START);
    let mut out = Vec::with_capacity(count as usize);
    for _ in 0..count {
        let (length, start, width) = (usize::try_from(i16_at(data, at)?).ok()?, i16_at(data, at + 2)?, i16_at(data, at + 4)?);
        let codes = data.get(at + 6..at + 6 + length)?.get(..gates)?;
        out.push(((start as f32 + width as f32 / 2.0).rem_euclid(3600.0) / 10.0, codes.to_vec()));
        at += 6 + length;
    }
    Some((gates, out))
}
