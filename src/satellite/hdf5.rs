//! Reads one grid of numbers out of a NetCDF-4 file, which is HDF5 inside, a piece at a time.
//!
//! A satellite picture can be 65 MB, but it's stored in small squares, each compressed alone, with an
//! index of where each one is. So this asks for the file's first pages, follows the index, and leaves
//! the squares themselves to be fetched only where they're wanted. It knows just the parts of the
//! format these files use, and takes nothing in them on trust: any length, address or count may be
//! wrong, and must end in an error.
//!
//! The format: <https://support.hdfgroup.org/documentation/hdf5/latest/_f_m_t3.html>

use std::collections::BTreeSet;
use std::io::Read;

use crate::net::Result;

/// What a file's description and index may take. The largest seen take about half a megabyte.
const MOST_READ: usize = 6 << 20;
const MOST_READS: usize = 160;
/// How much to ask for at once near the start, where the descriptions are, and further in, where
/// single pages of the index lie between the squares.
const NEAR: (u64, usize) = (512 << 10, 128 << 10);
const FAR: usize = 4 << 10;
const MOST_SIDE: usize = 1 << 15;
const MOST_CHUNK_SIDE: usize = 1024;
/// An address that points nowhere.
const NOWHERE: u64 = u64::MAX;

mod message {
    pub const DATASPACE: u8 = 0x01;
    pub const LINK_INFO: u8 = 0x02;
    pub const DATATYPE: u8 = 0x03;
    pub const LINK: u8 = 0x06;
    pub const LAYOUT: u8 = 0x08;
    pub const FILTERS: u8 = 0x0b;
    pub const ATTRIBUTE: u8 = 0x0c;
    pub const CONTINUED: u8 = 0x10;
    pub const ATTRIBUTE_INFO: u8 = 0x15;
}

/// Reads numbers off the front of some bytes. All are little-endian.
struct Bytes<'a>(&'a [u8]);

impl<'a> Bytes<'a> {
    fn take(&mut self, count: usize) -> Result<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(count).ok_or("the file is cut short")?;
        self.0 = rest;
        Ok(taken)
    }

    /// A number `size` bytes long.
    fn number(&mut self, size: usize) -> Result<u64> {
        if size > 8 {
            return Err("a number in the file is too long".into());
        }
        Ok(self.take(size)?.iter().rev().fold(0, |sum, &b| sum << 8 | b as u64))
    }

    fn small(&mut self, size: usize) -> Result<usize> {
        Ok(usize::try_from(self.number(size)?)?)
    }

    fn sign(&mut self, sign: &[u8]) -> Result<()> {
        if self.take(sign.len())? == sign { Ok(()) } else { Err(format!("no {} where the file says there is", String::from_utf8_lossy(sign)).into()) }
    }
}

/// A file read through `fetch`, which answers with the bytes from a place on, or fewer at the end.
pub struct File<F> {
    fetch: F,
    pages: Vec<(u64, Vec<u8>)>,
    read: usize,
    root: u64,
}

/// A grid of 16-bit numbers in compressed squares.
#[derive(Clone, Debug, PartialEq)]
pub struct Grid {
    pub rows: usize,
    pub cols: usize,
    /// Rows and columns in each square.
    pub chunk: [usize; 2],
    /// What turns the numbers into a measurement: times this, plus that.
    pub scale: f64,
    pub offset: f64,
    index: u64,
    shuffled: bool,
    deflated: bool,
}

#[cfg(test)]
impl Grid {
    /// One that isn't in any file.
    pub fn plain(cols: usize, rows: usize, square: usize, scale: f64, offset: f64) -> Self {
        Self { rows, cols, chunk: [square; 2], scale, offset, index: 0, shuffled: false, deflated: false }
    }
}

/// Where a square is in the file.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Chunk {
    /// Its row and column, counted in squares.
    pub at: (usize, usize),
    pub from: u64,
    pub len: usize,
}

/// A store of small objects, such as a group's links.
struct Heap {
    offset_size: usize,
    width: u64,
    first_block: u64,
    largest_block: u64,
    root: u64,
    rows: usize,
}

impl<F: Fn(u64, usize) -> Result<Vec<u8>>> File<F> {
    pub fn open(fetch: F) -> Result<Self> {
        let mut file = Self { fetch, pages: Vec::new(), read: 0, root: 0 };
        let start = file.bytes(0, 48)?;
        let mut b = Bytes(&start);
        if b.take(8)? != b"\x89HDF\r\n\x1a\n" {
            return Err("not a NetCDF-4 file".into());
        }
        let [version, offsets, lengths, _] = b.take(4)? else { return Err("the file is cut short".into()) };
        if !(2..=3).contains(version) || [*offsets, *lengths] != [8, 8] || b.number(8)? != 0 {
            return Err("a kind of HDF5 file Doppler can't read".into());
        }
        b.take(16)?;
        file.root = b.number(8)?;
        Ok(file)
    }

    fn bytes(&mut self, from: u64, len: usize) -> Result<Vec<u8>> {
        let held = |(start, page): &(u64, Vec<u8>)| {
            let at = usize::try_from(from.checked_sub(*start)?).ok()?;
            page.get(at..at.checked_add(len)?).map(<[u8]>::to_vec)
        };
        if let Some(bytes) = self.pages.iter().find_map(held) {
            return Ok(bytes);
        }
        let ask = len.max(if from < NEAR.0 { NEAR.1 } else { FAR });
        self.read += ask;
        if self.read > MOST_READ || self.pages.len() >= MOST_READS || from.checked_add(ask as u64).is_none() {
            return Err("the file's index makes no sense".into());
        }
        let page = (self.fetch)(from, ask)?;
        let bytes = page.get(..len).ok_or("the file is cut short")?.to_vec();
        self.pages.push((from, page));
        Ok(bytes)
    }

    /// Hands each message that describes the object at `at` to `see`, until it says it's seen enough.
    fn describe(&mut self, at: u64, mut see: impl FnMut(u8, &[u8]) -> Result<bool>) -> Result<()> {
        const MOST_PARTS: usize = 32;
        let head = self.bytes(at, 6)?;
        let mut b = Bytes(&head);
        b.sign(b"OHDR")?;
        let [version, flags] = [b.number(1)?, b.number(1)?];
        if version != 2 {
            return Err("an old kind of HDF5 file".into());
        }
        let (times, limits, size_len) = (if flags & 0x20 != 0 { 16 } else { 0 }, if flags & 0x10 != 0 { 4 } else { 0 }, 1 << (flags & 3));
        let skip = 6 + times + limits;
        let size = self.bytes(at + skip as u64, size_len)?;
        let size = Bytes(&size).small(size_len)?;
        let ordered = flags & 0x04 != 0;
        // Where each part's messages start, and how many bytes they take.
        let mut parts = vec![(at + (skip + size_len) as u64, size)];
        let mut next = 0;
        while let Some(&(from, len)) = parts.get(next) {
            next += 1;
            let part = self.bytes(from, bounded(len)?)?;
            let mut b = Bytes(&part);
            // Less than a message's own header is left empty.
            while b.0.len() >= if ordered { 6 } else { 4 } {
                let (kind, len) = (b.number(1)? as u8, b.small(2)?);
                b.take(if ordered { 3 } else { 1 })?;
                let body = b.take(len)?;
                if kind == message::CONTINUED {
                    let mut b = Bytes(body);
                    let (from, len) = (b.number(8)?, b.small(8)?);
                    // Its messages lie between a signature and a checksum.
                    if parts.len() >= MOST_PARTS || len < 8 {
                        return Err("the file's index makes no sense".into());
                    }
                    let sign = self.bytes(from, 4)?;
                    Bytes(&sign).sign(b"OCHK")?;
                    parts.push((from + 4, len - 8));
                } else if see(kind, body)? {
                    return Ok(());
                }
            }
        }
        Ok(())
    }

    /// Where a named object is.
    fn find(&mut self, name: &str) -> Result<u64> {
        let (mut found, mut store) = (None, None);
        self.describe(self.root, |kind, body| {
            match kind {
                message::LINK => found = found.or(link(body, name)?),
                message::LINK_INFO => store = stored(body, 8)?,
                _ => {}
            }
            Ok(found.is_some())
        })?;
        if let Some((heap, index)) = store.filter(|_| found.is_none()) {
            self.search(heap, index, |body| {
                found = link(body, name)?;
                Ok(found.is_some())
            })?;
        }
        found.ok_or_else(|| format!("the file has no {name}").into())
    }

    /// Numbers attached to a named object.
    pub fn attributes<const N: usize>(&mut self, name: &str, wanted: [&str; N]) -> Result<[f64; N]> {
        let at = self.find(name)?;
        self.attributes_at(at, wanted)
    }

    fn attributes_at<const N: usize>(&mut self, at: u64, wanted: [&str; N]) -> Result<[f64; N]> {
        let (mut found, mut store) = ([None; N], None);
        let mut look = |body: &[u8]| -> Result<bool> {
            let (name, value) = attribute(body)?;
            if let Some(i) = wanted.iter().position(|w| w.as_bytes() == name) {
                found[i] = value;
            }
            Ok(found.iter().all(Option::is_some))
        };
        self.describe(at, |kind, body| match kind {
            message::ATTRIBUTE => look(body),
            message::ATTRIBUTE_INFO => {
                store = stored(body, 2)?;
                Ok(store.is_some())
            }
            _ => Ok(false),
        })?;
        if let Some((heap, index)) = store {
            self.search(heap, index, look)?;
        }
        let mut values = [0.0; N];
        for (i, value) in found.into_iter().enumerate() {
            values[i] = value.filter(|v| v.is_finite()).ok_or_else(|| format!("the file doesn't say its {}", wanted[i]))?;
        }
        Ok(values)
    }

    /// Hands each object in a heap to `see`, by way of the index of their names, until it says it's seen enough.
    fn search(&mut self, heap: u64, index: u64, mut see: impl FnMut(&[u8]) -> Result<bool>) -> Result<()> {
        let heap = self.heap(heap)?;
        for id in self.ids(index)? {
            let object = self.object(&heap, &id)?;
            if see(&object)? {
                break;
            }
        }
        Ok(())
    }

    /// What an index of names has for each: where its object is in the heap.
    fn ids(&mut self, index: u64) -> Result<Vec<Vec<u8>>> {
        const MOST: usize = 4096;
        let head = self.bytes(index, 34)?;
        let mut b = Bytes(&head);
        b.sign(b"BTHD\0")?;
        // A link's record starts with a hash of its name, and an attribute's with where it is.
        let (before, id_len) = match b.number(1)? {
            5 => (4, 7),
            8 => (0, 8),
            _ => return Err("an index of an unknown kind".into()),
        };
        let (node, record, depth) = (b.small(4)?, b.small(2)?, b.number(2)?);
        b.take(2)?;
        let (root, count) = (b.number(8)?, b.small(2)?);
        let node = bounded(node)?;
        if record < before + id_len || node < 10 + record || depth > 1 {
            return Err("the file's index makes no sense".into());
        }
        let mut ids = Vec::new();
        let mut leaves = vec![(root, count)];
        let mut gather = |b: &mut Bytes<'_>, count: usize| -> Result<()> {
            for _ in 0..count {
                ids.push(b.take(record)?[before..before + id_len].to_vec());
            }
            if ids.len() > MOST { Err("the file's index makes no sense".into()) } else { Ok(()) }
        };
        if depth == 1 {
            let bytes = self.bytes(root, node)?;
            let mut b = Bytes(&bytes);
            b.sign(b"BTIN")?;
            b.take(2)?;
            gather(&mut b, count)?;
            // Each leaf's count takes only as many bytes as its largest could need.
            let largest = (node - 10) / record;
            let size = (largest.ilog2() as usize + 8) / 8;
            leaves = (0..=count).map(|_| Ok((b.number(8)?, b.small(size)?))).collect::<Result<_>>()?;
        }
        for (at, count) in leaves.into_iter().filter(|l| l.0 != NOWHERE) {
            let bytes = self.bytes(at, node)?;
            let mut b = Bytes(&bytes);
            b.sign(b"BTLF")?;
            b.take(2)?;
            gather(&mut b, count)?;
        }
        Ok(ids)
    }

    fn heap(&mut self, at: u64) -> Result<Heap> {
        let head = self.bytes(at, 142)?;
        let mut b = Bytes(&head);
        b.sign(b"FRHP\0")?;
        b.take(2)?;
        let filters = b.number(2)?;
        b.take(101)?;
        let (width, first_block, largest_block, bits) = (b.number(2)?, b.number(8)?, b.number(8)?, b.small(2)?);
        b.take(2)?;
        let (root, rows) = (b.number(8)?, b.small(2)?);
        let sane = filters == 0 && (1..=64).contains(&width) && first_block.is_power_of_two() && largest_block.is_power_of_two();
        if !sane || first_block > largest_block || largest_block > 1 << 24 || bits > 64 || rows > 64 {
            return Err("the file's index makes no sense".into());
        }
        Ok(Heap { offset_size: bits.div_ceil(8), width, first_block, largest_block, root, rows })
    }

    fn object(&mut self, heap: &Heap, id: &[u8]) -> Result<Vec<u8>> {
        let mut b = Bytes(id);
        if b.number(1)? & 0x30 != 0 {
            return Err("an object kept in a way Doppler can't read".into());
        }
        let offset = b.number(heap.offset_size)?;
        let len = b.small(b.0.len())?;
        // The blocks fill rows. The first two rows' are the smallest, and each after that is double.
        let (mut block, mut starts) = (heap.root, 0);
        if heap.rows > 0 {
            let (mut row, mut size) = (0, heap.first_block);
            while offset >= starts + size * heap.width {
                starts += size * heap.width;
                size *= if row == 0 { 1 } else { 2 };
                row += 1;
                if row >= heap.rows as u64 || size > heap.largest_block {
                    return Err("an object lies past the end of its store".into());
                }
            }
            let across = (offset - starts) / size;
            starts += across * size;
            let child = 13 + heap.offset_size as u64 + (row * heap.width + across) * 8;
            let head = self.bytes(heap.root, 4)?;
            Bytes(&head).sign(b"FHIB")?;
            let bytes = self.bytes(within(heap.root, child)?, 8)?;
            block = Bytes(&bytes).number(8)?;
        }
        let head = self.bytes(block, 4)?;
        Bytes(&head).sign(b"FHDB")?;
        self.bytes(within(block, offset - starts)?, bounded(len)?)
    }

    /// A named grid's shape, and where its index is.
    pub fn grid(&mut self, name: &str) -> Result<Grid> {
        let at = self.find(name)?;
        let (mut shape, mut whole, mut layout, mut filters) = (None, false, None, None);
        self.describe(at, |kind, body| {
            match kind {
                message::DATASPACE => shape = Some(dataspace(body)?),
                // Whole numbers, little-endian, two bytes each.
                message::DATATYPE => whole = body.len() >= 8 && body[0] & 0x0f == 0 && body[1] & 1 == 0 && body[4..8] == [2, 0, 0, 0],
                message::LAYOUT => layout = Some(chunked(body)?),
                message::FILTERS => filters = Some(pipeline(body)?),
                _ => {}
            }
            Ok(shape.is_some() && whole && layout.is_some() && filters.is_some())
        })?;
        let ([rows, cols], (index, chunk)) = (shape.ok_or("the grid has no shape")?, layout.ok_or("the grid isn't in squares")?);
        if !whole || !(1..=MOST_SIDE).contains(&rows) || !(1..=MOST_SIDE).contains(&cols) {
            return Err("the grid isn't of a kind Doppler can read".into());
        }
        let [scale, offset] = self.attributes_at(at, ["scale_factor", "add_offset"])?;
        let (shuffled, deflated) = filters.unwrap_or_default();
        Ok(Grid { rows, cols, chunk, scale, offset, index, shuffled, deflated })
    }

    /// Where the wanted squares are, in the file's own order. A square never written isn't there.
    pub fn chunks(&mut self, grid: &Grid, wanted: &BTreeSet<(usize, usize)>) -> Result<Vec<Chunk>> {
        const KEY: usize = 32;
        const MOST_LEVELS: u64 = 4;
        const MOST_ENTRIES: usize = 1024;
        let largest = grid.chunk[0] * grid.chunk[1] * 2 + 1024;
        let mut found = Vec::new();
        let mut nodes = vec![(grid.index, MOST_LEVELS)];
        while let Some((at, below)) = nodes.pop() {
            let head = self.bytes(at, 24)?;
            let mut b = Bytes(&head);
            b.sign(b"TREE\x01")?;
            let (level, count) = (b.number(1)?, b.small(2)?);
            if level >= below || count > MOST_ENTRIES {
                return Err("the file's index makes no sense".into());
            }
            let body = self.bytes(within(at, 24)?, count * (KEY + 8) + KEY)?;
            let mut b = Bytes(&body);
            let key = |b: &mut Bytes<'_>| -> Result<(usize, u64, (usize, usize))> {
                let (len, mask) = (b.small(4)?, b.number(4)?);
                let (row, col) = (b.small(8)? / grid.chunk[0], b.small(8)? / grid.chunk[1]);
                b.take(8)?;
                Ok((len, mask, (row, col)))
            };
            let mut this = key(&mut b)?;
            for _ in 0..count {
                let child = b.number(8)?;
                let next = key(&mut b)?;
                let (len, mask, first) = this;
                if level == 0 && wanted.contains(&first) {
                    if mask != 0 || !(1..=largest).contains(&len) || child.checked_add(len as u64).is_none() {
                        return Err("a square of the picture makes no sense".into());
                    }
                    found.push(Chunk { at: first, from: child, len });
                } else if level > 0 && first < next.2 && wanted.range(first..next.2).next().is_some() {
                    nodes.push((child, level));
                }
                this = next;
            }
            if found.len() > wanted.len() {
                return Err("the file's index makes no sense".into());
            }
        }
        found.sort_by_key(|c| c.from);
        Ok(found)
    }
}

impl Grid {
    /// The numbers in a square, a row at a time, from its bytes in the file.
    pub fn unpack(&self, bytes: &[u8]) -> Result<Vec<u16>> {
        let count = self.chunk[0] * self.chunk[1];
        let mut raw = Vec::with_capacity(count * 2);
        if self.deflated {
            // Its end is checked against a checksum, so damage shows.
            flate2::read::ZlibDecoder::new(bytes).take(count as u64 * 2 + 1).read_to_end(&mut raw)?;
        } else {
            raw.extend_from_slice(bytes);
        }
        if raw.len() != count * 2 {
            return Err("a square of the picture is the wrong size".into());
        }
        // Every low byte comes before every high one, which packs better.
        let (low, high) = raw.split_at(count);
        Ok(if self.shuffled {
            low.iter().zip(high).map(|(&l, &h)| u16::from_le_bytes([l, h])).collect()
        } else {
            raw.as_chunks().0.iter().map(|b| u16::from_le_bytes(*b)).collect()
        })
    }
}

/// A length that a description could have.
fn bounded(len: usize) -> Result<usize> {
    if len <= 1 << 20 { Ok(len) } else { Err("the file's index makes no sense".into()) }
}

fn within(at: u64, by: u64) -> Result<u64> {
    at.checked_add(by).ok_or_else(|| "the file's index makes no sense".into())
}

/// The heap and the index of names that a group's links or an object's attributes are kept in, if they
/// are. `order` is the length of the count it may also have.
fn stored(body: &[u8], order: usize) -> Result<Option<(u64, u64)>> {
    let mut b = Bytes(body);
    b.take(1)?;
    if b.number(1)? & 1 != 0 {
        b.take(order)?;
    }
    let (heap, index) = (b.number(8)?, b.number(8)?);
    Ok((heap != NOWHERE && index != NOWHERE).then_some((heap, index)))
}

/// Where a link goes, if it has this name.
fn link(body: &[u8], name: &str) -> Result<Option<u64>> {
    let mut b = Bytes(body);
    b.take(1)?;
    let flags = b.number(1)?;
    let kind = if flags & 0x08 != 0 { b.number(1)? } else { 0 };
    b.take(if flags & 0x04 != 0 { 8 } else { 0 } + if flags & 0x10 != 0 { 1 } else { 0 })?;
    let len = b.small(1 << (flags & 3))?;
    let named = b.take(len)? == name.as_bytes();
    if named && kind == 0 { b.number(8).map(Some) } else { Ok(None) }
}

/// An attribute's name, and its first value if it's a fraction.
fn attribute(body: &[u8]) -> Result<(&[u8], Option<f64>)> {
    let mut b = Bytes(body);
    if b.number(1)? != 3 {
        return Err("an old kind of attribute".into());
    }
    b.take(1)?;
    let (name, kind, space) = (b.small(2)?, b.small(2)?, b.small(2)?);
    b.take(1)?;
    let name = b.take(name)?;
    let kind = b.take(kind)?;
    b.take(space)?;
    let is_fraction = kind.len() >= 8 && kind[0] & 0x0f == 1 && kind[1] & 1 == 0;
    let value = match kind.get(4..8) {
        Some([4, 0, 0, 0]) if is_fraction => b.0.first_chunk().map(|v| f32::from_le_bytes(*v) as f64),
        Some([8, 0, 0, 0]) if is_fraction => b.0.first_chunk().map(|v| f64::from_le_bytes(*v)),
        _ => None,
    };
    Ok((name.split(|&c| c == 0).next().unwrap_or_default(), value))
}

/// Rows and columns.
fn dataspace(body: &[u8]) -> Result<[usize; 2]> {
    let mut b = Bytes(body);
    let (version, rank) = (b.number(1)?, b.number(1)?);
    b.take(if version == 1 { 6 } else { 2 })?;
    if rank != 2 {
        return Err("the grid isn't flat".into());
    }
    Ok([b.small(8)?, b.small(8)?])
}

/// Where the index of squares is, and how many rows and columns each has.
fn chunked(body: &[u8]) -> Result<(u64, [usize; 2])> {
    let mut b = Bytes(body);
    if b.take(3)? != [3, 2, 3] {
        return Err("the grid isn't in squares Doppler can read".into());
    }
    let (index, rows, cols, size) = (b.number(8)?, b.small(4)?, b.small(4)?, b.number(4)?);
    let fits = |side: usize| (1..=MOST_CHUNK_SIDE).contains(&side);
    if index == NOWHERE || !fits(rows) || !fits(cols) || size != 2 {
        return Err("the grid isn't in squares Doppler can read".into());
    }
    Ok((index, [rows, cols]))
}

/// Whether the squares' bytes were shuffled, and whether they were deflated after that.
fn pipeline(body: &[u8]) -> Result<(bool, bool)> {
    const DEFLATE: u64 = 1;
    const SHUFFLE: u64 = 2;
    let mut b = Bytes(body);
    let (version, count) = (b.number(1)?, b.number(1)?);
    b.take(if version == 1 { 6 } else { 0 })?;
    let mut ids = Vec::new();
    for _ in 0..count {
        let id = b.number(2)?;
        let name = if version == 1 || id >= 256 { b.small(2)? } else { 0 };
        b.take(2)?;
        let values = b.small(2)?;
        let padded = version == 1 && values % 2 == 1;
        b.take(if version == 1 { name.next_multiple_of(8) } else { name } + (values + padded as usize) * 4)?;
        ids.push(id);
    }
    match ids[..] {
        [] => Ok((false, false)),
        [SHUFFLE] => Ok((true, false)),
        [DEFLATE] => Ok((false, true)),
        [SHUFFLE, DEFLATE] => Ok((true, true)),
        _ => Err("the picture is packed in a way Doppler can't read".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A real file: GOES-18's channel 8 over a storm-sized square, at 16:17 UTC on 26 December 2026.
    const FILE: &[u8] = include_bytes!("../../assets/example-goes.nc");

    fn slice(file: &[u8], from: u64, len: usize) -> Result<Vec<u8>> {
        let from = usize::try_from(from)?.min(file.len());
        Ok(file[from..(from + len).min(file.len())].to_vec())
    }

    fn all(file: &[u8]) -> Result<(Grid, Vec<Vec<u16>>)> {
        let mut f = File::open(|from, len| slice(file, from, len))?;
        let grid = f.grid("CMI")?;
        f.attributes("goes_imager_projection", ["longitude_of_projection_origin", "perspective_point_height"])?;
        f.attributes("x", ["scale_factor", "add_offset"])?;
        let wanted = (0..grid.rows.div_ceil(grid.chunk[0])).flat_map(|r| (0..grid.cols.div_ceil(grid.chunk[1])).map(move |c| (r, c))).collect();
        let chunks = f.chunks(&grid, &wanted)?;
        let squares = chunks.iter().map(|c| grid.unpack(&slice(file, c.from, c.len)?)).collect::<Result<_>>()?;
        Ok((grid, squares))
    }

    #[test]
    fn a_real_file_reads_as_the_standard_library_reads_it() {
        let (grid, squares) = all(FILE).unwrap();
        assert_eq!(([grid.rows, grid.cols], grid.chunk), ([500, 500], [250, 250]));
        assert!((grid.scale - 0.042_249_86).abs() < 1e-7 && (grid.offset - 138.05).abs() < 1e-4, "{grid:?}");
        // From h5py.
        let at = |row: usize, col: usize| squares[row / 250 * 2 + col / 250][row % 250 * 250 + col % 250];
        assert_eq!([(0, 0), (0, 499), (123, 321), (250, 250), (400, 10), (499, 499)].map(|(r, c)| at(r, c)), [65535, 1946, 2098, 2155, 2149, 2354]);
        let sum: u64 = squares.iter().flatten().map(|&v| v as u64).sum();
        assert_eq!(sum, 651_026_388);
    }

    #[test]
    fn numbers_attached_to_a_part_of_the_file_are_found() {
        let mut f = File::open(|from, len| slice(FILE, from, len)).unwrap();
        let [lon, height] = f.attributes("goes_imager_projection", ["longitude_of_projection_origin", "perspective_point_height"]).unwrap();
        assert_eq!([lon, height], [-137.0, 35_786_023.0]);
        assert!(f.attributes("goes_imager_projection", ["semi_major"]).is_err());
        assert!(f.grid("CMI_C02").is_err() && f.grid("t").is_err() && f.grid("DQF").is_err(), "none is a grid of 16-bit numbers");
    }

    #[test]
    fn only_the_squares_wanted_are_looked_up() {
        let asked = std::cell::RefCell::new(0);
        let mut f = File::open(|from, len| {
            *asked.borrow_mut() += 1;
            slice(FILE, from, len)
        })
        .unwrap();
        let grid = f.grid("CMI").unwrap();
        let found = f.chunks(&grid, &[(1, 0), (7, 7)].into()).unwrap();
        assert_eq!(found.iter().map(|c| c.at).collect::<Vec<_>>(), [(1, 0)], "there is no square 7, 7");
        assert_eq!(*asked.borrow(), 1, "all of it lies in the first page");
    }

    #[test]
    fn a_file_cut_short_anywhere_is_an_error() {
        for keep in (0..FILE.len()).step_by(977).chain([1, 8, 47, 48]) {
            // The last pages hold what Doppler never reads.
            let Ok((_, squares)) = all(&FILE[..keep]) else { continue };
            assert_eq!(squares, all(FILE).unwrap().1, "{keep}");
        }
        assert!(all(&FILE[..FILE.len() / 2]).is_err());
        assert!(all(b"<html>Down for maintenance</html>").is_err());
    }

    /// Damage must never crash, hang or ask for a huge amount of memory.
    #[test]
    fn a_damaged_file_is_an_error_or_reads_the_same() {
        let (grid, whole) = all(FILE).unwrap();
        let mut seed = 0x2545_f491_4f6c_dd1d_u64;
        let mut roll = |most: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % most as u64) as usize
        };
        let mut refused = 0;
        for round in 0..3000 {
            let mut file = FILE.to_vec();
            for _ in 0..1 + round % 4 {
                // Mostly in the description, where a wrong number does the most harm.
                let at = if round % 5 == 0 { roll(FILE.len()) } else { roll(76_000.min(FILE.len())) };
                file[at] = [0, 0xff, 0x7f, roll(256) as u8][roll(4)];
            }
            match all(&file) {
                Err(_) => refused += 1,
                Ok((g, squares)) if g == grid && squares.len() == whole.len() => assert!(squares == whole, "round {round}: damage went unseen"),
                Ok(_) => {}
            }
        }
        assert!(refused > 50, "{refused}");
    }

    #[test]
    fn a_square_that_unpacks_to_the_wrong_size_is_refused() {
        use std::io::Write;
        let grid = Grid { rows: 4, cols: 4, chunk: [2, 2], scale: 1.0, offset: 0.0, index: 0, shuffled: true, deflated: true };
        let pack = |bytes: &[u8]| {
            let mut out = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
            out.write_all(bytes).unwrap();
            out.finish().unwrap()
        };
        assert_eq!(grid.unpack(&pack(&[1, 2, 3, 4, 0, 0, 1, 255])).unwrap(), [1, 2, 259, 65284]);
        assert!(grid.unpack(&pack(&[0; 7])).is_err());
        assert!(grid.unpack(&pack(&vec![0; 50 << 20])).is_err(), "a small square that unpacks to a huge one");
        assert!(grid.unpack(&pack(&[0; 8])[..6]).is_err());
        assert!(grid.unpack(&[]).is_err());
    }
}
