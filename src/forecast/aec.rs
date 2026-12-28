//! GRIB2's packing 5.42: CCSDS 121.0-B adaptive entropy coding, as libaec writes it.
//!
//! Numbers come in blocks, each coded the way that suited it best, and blocks come in intervals. The
//! first number of an interval is whole, and each one after it is a step from the one before.

use crate::net::Result;

/// Each number is a step from the last, rather than itself.
const STEPS: u8 = 8;
const SIGNED: u8 = 1;
/// Two-bit names for the ways a block is coded, for numbers of four bits or fewer.
const SHORT_NAMES: u8 = 16;
/// Every interval starts on a whole byte.
const WHOLE_BYTES: u8 = 32;
/// Several times the largest grid there is, so that a bad file can't fill the memory.
const MOST: usize = 1 << 24;
/// A run of empty blocks with this name goes on to the end of its interval, or of its 64 blocks.
const TO_THE_END: u32 = 5;
/// The largest name for a pair of small numbers.
const LARGEST_PAIR: u32 = 90;

const SHORT: &str = "the packed data ends early";
const DAMAGED: &str = "the packed data is damaged";
const UNREADABLE: &str = "packed in a way this can't read";

/// Unpacks `count` whole numbers of `bits` bits each. The rest are as the file's section 5 gives them.
pub fn unpack(data: &[u8], bits: u8, flags: u8, block: u8, interval: u16, count: usize) -> Result<Vec<u32>> {
    if count > MOST {
        return Err("too many numbers to unpack".into());
    }
    if bits == 0 {
        return Ok(vec![0; count]);
    }
    if bits > 32 || !matches!(block, 8 | 16 | 32 | 64) || !(1..=4096).contains(&interval) || flags & SIGNED != 0 {
        return Err(UNREADABLE.into());
    }
    let name_bits = match bits {
        17.. => 5,
        9..=16 => 4,
        _ if flags & SHORT_NAMES == 0 => 3,
        5..=8 => return Err(UNREADABLE.into()),
        3..=4 => 2,
        _ => 1,
    };
    let mut reader = Reader { data, at: 0 };
    let coding = Coding { bits: bits as u32, name_bits, block: block as usize, most: u32::MAX >> (32 - bits), steps: flags & STEPS != 0 };
    let size = block as usize * interval as usize;
    let mut numbers = Vec::with_capacity(count.next_multiple_of(block as usize));
    while numbers.len() < count {
        let start = numbers.len();
        while numbers.len() - start < size && numbers.len() < count {
            coding.block(&mut reader, &mut numbers, start, size)?;
        }
        if coding.steps {
            coding.add_up(&mut numbers[start..]);
        }
        if flags & WHOLE_BYTES != 0 {
            reader.at = reader.at.next_multiple_of(8);
        }
    }
    // The last block is filled up with numbers that aren't in the grid.
    numbers.truncate(count);
    Ok(numbers)
}

struct Coding {
    bits: u32,
    name_bits: u32,
    block: usize,
    /// The largest number that fits.
    most: u32,
    steps: bool,
}

impl Coding {
    /// Reads a block, or a run of empty ones, of the interval that began at `start`.
    fn block(&self, reader: &mut Reader, numbers: &mut Vec<u32>, start: usize, size: usize) -> Result<()> {
        let used = numbers.len() - start;
        // An interval of steps starts with a whole number.
        let whole = (self.steps && used == 0) as usize;
        let name = reader.bits(self.name_bits)?;
        let pairs = name == 0 && reader.bits(1)? == 1;
        if name == (1 << self.name_bits) - 1 {
            for _ in 0..self.block {
                numbers.push(reader.bits(self.bits)?);
            }
            return Ok(());
        }
        if whole == 1 {
            numbers.push(reader.bits(self.bits)?);
        }
        let first = numbers.len();
        if name > 0 {
            split(reader, numbers, self.block - whole, name - 1)?;
        } else if pairs {
            self.pairs(reader, numbers, whole)?;
        } else {
            let blocks = empty(reader, used / self.block, size / self.block)?;
            numbers.resize(start + used + blocks * self.block, 0);
        }
        if numbers[first..].iter().any(|&n| n > self.most) {
            return Err(DAMAGED.into());
        }
        Ok(())
    }

    /// Reads numbers two at a time, each pair as one that stands for both.
    fn pairs(&self, reader: &mut Reader, numbers: &mut Vec<u32>, whole: usize) -> Result<()> {
        let mut at = whole;
        while at < self.block {
            let pair = reader.zeros()?;
            if pair > LARGEST_PAIR {
                return Err(DAMAGED.into());
            }
            let (mut sum, mut below) = (0, 0);
            while below + sum < pair {
                sum += 1;
                below += sum;
            }
            let second = pair - below;
            // The whole number takes the place of the first one's partner.
            if at.is_multiple_of(2) {
                numbers.push(sum - second);
                at += 1;
            }
            numbers.push(second);
            at += 1;
        }
        Ok(())
    }

    /// Turns an interval's steps into the numbers they lead to. Even ones go up, odd ones go down, and
    /// ones too large to go both ways go the only way they can.
    fn add_up(&self, numbers: &mut [u32]) {
        let Some((&mut mut last, rest)) = numbers.split_first_mut() else { return };
        for number in rest {
            let step = *number;
            let (half, high) = (step.div_ceil(2), last > self.most / 2);
            let room = if high { self.most - last } else { last };
            last = match (half <= room, step.is_multiple_of(2)) {
                (true, true) => last + half,
                (true, false) => last - half,
                (false, _) if high => self.most - step,
                (false, _) => step,
            };
            *number = last;
        }
    }
}

/// Reads numbers split in two: the high parts of them all, and then as many low bits of each.
fn split(reader: &mut Reader, numbers: &mut Vec<u32>, count: usize, low: u32) -> Result<()> {
    let first = numbers.len();
    for _ in 0..count {
        let high = (reader.zeros()? as u64) << low;
        numbers.push(u32::try_from(high).map_err(|_| DAMAGED)?);
    }
    if low > 0 {
        for number in &mut numbers[first..] {
            *number |= reader.bits(low)?;
        }
    }
    Ok(())
}

/// How many blocks in a row are empty, after those of the interval that are done.
fn empty(reader: &mut Reader, done: usize, blocks: usize) -> Result<usize> {
    let run = match reader.zeros()?.saturating_add(1) {
        TO_THE_END => (blocks - done).min(64 - done % 64),
        run if run > TO_THE_END => run as usize - 1,
        run => run as usize,
    };
    if run > blocks - done { Err(DAMAGED.into()) } else { Ok(run) }
}

/// Reads bits from the top of each byte down.
struct Reader<'a> {
    data: &'a [u8],
    /// In bits.
    at: usize,
}

impl Reader<'_> {
    /// The next bits, at the top, and how many of them there are: at least 57, unless the data ends.
    fn peek(&self) -> (u64, u32) {
        let (byte, skip) = (self.at / 8, self.at % 8);
        let rest = self.data.get(byte..).unwrap_or_default();
        let (word, held) = match rest.first_chunk::<8>() {
            Some(&bytes) => (u64::from_be_bytes(bytes), 64),
            None => (rest.iter().enumerate().fold(0, |word, (i, &b)| word | (b as u64) << (56 - 8 * i)), rest.len() * 8),
        };
        (word << skip, held.saturating_sub(skip) as u32)
    }

    /// A number of 1 to 32 bits.
    fn bits(&mut self, count: u32) -> Result<u32> {
        let (word, held) = self.peek();
        if held < count {
            return Err(SHORT.into());
        }
        self.at += count as usize;
        Ok((word >> (64 - count)) as u32)
    }

    /// How many zeros come before the next one, which is passed too.
    fn zeros(&mut self) -> Result<u32> {
        let mut zeros = 0u32;
        loop {
            let (word, held) = self.peek();
            let run = word.leading_zeros();
            if run < held {
                self.at += run as usize + 1;
                return Ok(zeros.saturating_add(run));
            }
            if held == 0 {
                return Err(SHORT.into());
            }
            self.at += held as usize;
            zeros = zeros.saturating_add(held);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The start of ECMWF's 2 m temperature for 24 hours after 00 UTC on 26 December 2026, as it was
    /// sent. Then the Atlantic's rain rates from the same forecast and some made-up numbers, packed by
    /// libaec to use the other ways and options.
    const EXAMPLES: &[u8] = include_bytes!("../../assets/example-aec.bin");
    /// Bytes, bits, flags, block, interval and count, then a sum of the numbers libaec unpacks.
    const PACKED: [(usize, u8, u8, u8, u16, usize, u64); 7] = [
        (616, 9, 14, 32, 128, 12288, 0x36f8e6be30e79be9),
        (1112, 12, 14, 32, 128, 6400, 0x2fc7a88743d47b5d),
        (23, 2, 24, 8, 3, 300, 0x055a09f5ba952677),
        (36, 4, 56, 16, 5, 300, 0x3dadbcac77170fc6),
        (125, 8, 0, 64, 2, 300, 0x4c2414c86cbeb89f),
        (121, 17, 40, 8, 16, 300, 0x5e417482cacb1f0b),
        (383, 32, 8, 32, 4, 300, 0x13cabbfb823e763b),
    ];

    /// Bits, flags, block, interval and count.
    type Settings = (u8, u8, u8, u16, usize);

    fn examples() -> impl Iterator<Item = (&'static [u8], Settings, u64)> {
        let mut rest = EXAMPLES;
        PACKED.into_iter().map(move |(length, bits, flags, block, interval, count, sum)| {
            let (data, after) = rest.split_at(length);
            rest = after;
            (data, (bits, flags, block, interval, count), sum)
        })
    }

    /// FNV-1a over each number's bytes, lowest first.
    fn sum(numbers: &[u32]) -> u64 {
        let bytes = numbers.iter().flat_map(|n| n.to_le_bytes());
        bytes.fold(0xcbf29ce484222325, |sum, b| (sum ^ b as u64).wrapping_mul(0x100000001b3))
    }

    #[test]
    fn unpacks_what_libaec_does() {
        for (data, (bits, flags, block, interval, count), expected) in examples() {
            let numbers = unpack(data, bits, flags, block, interval, count).unwrap();
            assert_eq!((numbers.len(), sum(&numbers)), (count, expected), "{bits} bits, flags {flags}");
        }
        let (data, ..) = examples().next().unwrap();
        let first = unpack(data, 9, 14, 32, 128, 12288).unwrap();
        assert_eq!([first[0], first[5000], first[12287]], [122, 122, 118]);
    }

    #[test]
    fn data_cut_short_is_refused() {
        for (data, (bits, flags, block, interval, count), _) in examples() {
            for length in 0..data.len() - 1 {
                assert!(unpack(&data[..length], bits, flags, block, interval, count).is_err(), "{length} of {} bytes", data.len());
            }
        }
    }

    #[test]
    fn damage_never_panics_or_changes_the_count() {
        for (data, (bits, flags, block, interval, count), _) in examples() {
            for at in 0..data.len() {
                for damage in [0x01, 0x10, 0x80, 0xff] {
                    let mut data = data.to_vec();
                    data[at] ^= damage;
                    if let Ok(numbers) = unpack(&data, bits, flags, block, interval, count) {
                        assert!(numbers.len() == count && numbers.iter().all(|&n| n as u64 >> bits == 0));
                    }
                }
            }
        }
    }

    #[test]
    fn settings_no_file_has_are_refused() {
        let data = [0; 64];
        assert_eq!(unpack(&[], 0, 14, 32, 128, 3).unwrap(), [0; 3], "every number is the same");
        assert!(unpack(&data, 12, 14, 32, 128, 0).unwrap().is_empty());
        for (bits, flags, block, interval, count) in [
            (33, 14, 32, 128, 1),
            (12, 15, 32, 128, 1),
            (12, 14, 0, 128, 1),
            (12, 14, 33, 128, 1),
            (12, 14, 32, 0, 1),
            (12, 14, 32, 5000, 1),
            (8, 30, 32, 128, 1),
        ] {
            assert!(unpack(&data, bits, flags, block, interval, count).is_err());
        }
        assert!(unpack(&data, 0, 14, 32, 128, usize::MAX).is_err());
        assert!(unpack(&data, 12, 14, 32, 128, usize::MAX).is_err());
    }
}
