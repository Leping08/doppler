//! NOAA's public bucket of real-time Level II chunks, and how to find a radar's volumes in it.
//!
//! Keys look like `KTLX/585/20261223-192333-062-I`: site, a volume number that cycles through
//! 1..=999, the volume's start time, the chunk's number, and S, I or E for its first, middle and
//! last chunks. The bucket keeps about two days.

use std::time::{Duration, Instant};

use super::{HISTORY_SECONDS, Publish, Update};
use crate::geo::Site;
use crate::net::Result;
use crate::sweep::{Builder, Scan};

pub const BUCKET: &str = "https://unidata-nexrad-level2-chunks.s3.amazonaws.com";
/// Chunks to fetch at once.
pub const WORKERS: usize = 12;
/// Times to ask for a chunk while the bucket still answers.
pub const TRIES: u32 = 3;
/// Volumes to look back through. The quickest take over 4 minutes.
const HISTORY_VOLUMES: u16 = 15;

/// A volume's number and its start time, as `YYYYMMDD-HHMMSS`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Volume {
    pub number: u16,
    pub start: String,
}

impl Volume {
    pub fn id(&self) -> u64 {
        self.start.replace('-', "").parse().unwrap_or(0)
    }

    pub fn age_seconds(&self) -> Option<i64> {
        let start = jiff::civil::DateTime::strptime("%Y%m%d-%H%M%S", &self.start).ok()?.to_zoned(jiff::tz::TimeZone::UTC).ok()?;
        Some(jiff::Timestamp::now().as_second() - start.timestamp().as_second())
    }
}

/// Fetches what's at a URL.
pub type Get<'a> = &'a (dyn Fn(&str) -> Result<Vec<u8>> + Sync);

/// One radar's part of the bucket.
pub struct Bucket<'a> {
    pub get: Get<'a>,
    pub site: &'static Site,
}

impl Bucket<'_> {
    /// The newest volume and the one before it.
    pub fn newest(&self) -> Result<(Volume, Option<Volume>)> {
        let listing = self.text(&format!("{BUCKET}/?list-type=2&prefix={}/&delimiter=/", self.site.id))?;
        let mut numbers: Vec<u16> = tags(&listing, "Prefix").filter_map(|p| p.trim_end_matches('/').rsplit('/').next()?.parse().ok()).collect();
        numbers.sort_unstable();
        // By number, start times rise, drop once where the numbers wrapped, and rise again. The
        // newest volume follows the newest of any evenly spaced sample, before the next sample.
        let (mut lo, mut hi) = (0, numbers.len());
        let mut found: Vec<Volume> = Vec::new();
        while lo < hi {
            let step = (hi - lo).div_ceil(WORKERS);
            let probes: Vec<usize> = (lo..hi).step_by(step).collect();
            let starts: Result<Vec<_>> = parallel(&probes, |&i| self.start_time(numbers[i])).into_iter().collect();
            found.extend(starts?.into_iter().flatten());
            let Some(best) = found.iter().max_by(|a, b| a.start.cmp(&b.start)) else { break };
            let at = numbers.binary_search(&best.number).expect("probed from this list");
            if step == 1 {
                break;
            }
            (lo, hi) = (at, (at + step).min(hi));
        }
        found.sort_by(|a, b| b.start.cmp(&a.start));
        let newest = found.first().cloned().ok_or("no data for this site")?;
        let previous = self.start_time(if newest.number == 1 { 999 } else { newest.number - 1 })?;
        Ok((newest.clone(), previous.filter(|p| p.start < newest.start)))
    }

    /// Tries again after a failure: a search asks this some 25 times, and needs every answer.
    fn start_time(&self, number: u16) -> Result<Option<Volume>> {
        const LONGEST: Duration = Duration::from_secs(8);
        let url = format!("{BUCKET}/?list-type=2&max-keys=1&prefix={}/{number}/", self.site.id);
        let began = Instant::now();
        let again = |found: &Result<String>| found.is_err() && began.elapsed() < LONGEST;
        let mut listing = self.text(&url);
        for _ in 1..TRIES {
            if again(&listing) {
                listing = self.text(&url);
            }
        }
        let listing = listing?;
        Ok(tags(&listing, "Key").next().and_then(start_of).map(|start| Volume { number, start: start.into() }))
    }

    pub fn after(&self, volume: &Volume) -> Result<Option<Volume>> {
        Ok(self.start_time(volume.number % 999 + 1)?.filter(|next| next.start > volume.start))
    }

    /// The volume's chunk keys after `last`, in order.
    pub fn keys(&self, volume: &Volume, last: Option<&str>) -> Result<Vec<String>> {
        let mut url = format!("{BUCKET}/?list-type=2&prefix={}/{}/{}", self.site.id, volume.number, volume.start);
        if let Some(last) = last {
            url += &format!("&start-after={last}");
        }
        Ok(tags(&self.text(&url)?, "Key").map(String::from).collect())
    }

    pub fn chunk(&self, key: &str) -> Result<Vec<u8>> {
        (self.get)(&format!("{BUCKET}/{key}"))
    }

    pub fn text(&self, url: &str) -> Result<String> {
        Ok(String::from_utf8((self.get)(url)?)?)
    }

    /// The volumes that began in the past hour, newest first, but for the newest of all.
    pub fn past_hour(&self) -> Result<Vec<Volume>> {
        let (newest, _) = self.newest()?;
        let numbers: Vec<u16> = (1..=HISTORY_VOLUMES).map(|back| (newest.number + 998 - back) % 999 + 1).collect();
        let found: Result<Vec<_>> = parallel(&numbers, |&n| self.start_time(n)).into_iter().collect();
        let recent = |v: &Volume| v.start < newest.start && v.age_seconds().is_some_and(|age| age < HISTORY_SECONDS);
        Ok(found?.into_iter().flatten().filter(recent).collect())
    }

    /// Fetches chunks at once, and returns the keys of those that didn't arrive.
    pub fn load(&self, builder: &mut Builder, keys: &[String]) -> Vec<String> {
        let mut lost = Vec::new();
        for batch in keys.chunks(WORKERS) {
            for (key, chunk) in batch.iter().zip(parallel(batch, |key: &String| self.chunk(key))) {
                match chunk.map(|c| builder.chunk(&c)) {
                    Ok(Ok(())) => {}
                    // One damaged chunk leaves a wedge from the sweep before.
                    Ok(Err(error)) => eprintln!("{key}: {error}"),
                    Err(error) => {
                        eprintln!("{key}: {error}");
                        lost.push(key.clone());
                    }
                }
            }
        }
        lost
    }

    /// Fetches chunks of a volume that has ended, going back for any that are lost. It fails when
    /// the bucket stops answering, and otherwise gives up on those it can't get.
    pub fn load_all(&self, builder: &mut Builder, volume: &Volume, mut keys: Vec<String>) -> Result<()> {
        for _ in 0..TRIES {
            keys = self.load(builder, &keys);
            if keys.is_empty() {
                break;
            }
            self.keys(volume, None)?;
        }
        Ok(())
    }

    /// Publishes the scans that have changed.
    pub fn send(&self, builder: &mut Builder, publish: &Publish, update: fn(Vec<Scan>) -> Update) {
        let scans = builder.take_changed();
        if !scans.is_empty() {
            publish(self.site, update(scans));
        }
    }
}

/// Runs `f` over `items` on a thread each, keeping their order.
pub fn parallel<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> Result<R> + Sync) -> Vec<Result<R>> {
    std::thread::scope(|scope| {
        let threads: Vec<_> = items.iter().map(|item| scope.spawn(|| f(item))).collect();
        threads.into_iter().map(|t| t.join().unwrap_or_else(|_| Err("a download thread panicked".into()))).collect()
    })
}

/// The text of each `<name>` element in an S3 listing, whose keys never need unescaping here.
pub fn tags<'a>(xml: &'a str, name: &str) -> impl Iterator<Item = &'a str> {
    let (open, close) = (format!("<{name}>"), format!("</{name}>"));
    let mut rest = xml;
    std::iter::from_fn(move || {
        let start = rest.find(&open)? + open.len();
        let end = start + rest[start..].find(&close)?;
        let text = &rest[start..end];
        rest = &rest[end + close.len()..];
        Some(text)
    })
}

/// `20261223-192333` from a chunk's key.
pub fn start_of(key: &str) -> Option<&str> {
    key.rsplit('/').next()?.get(..15)
}

/// 62 from `…-062-I`; 0 when there is none.
pub fn number_of(key: &str) -> usize {
    key.rsplit('-').nth(1).and_then(|n| n.parse().ok()).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listings_give_keys_volume_starts_and_chunk_numbers() {
        let xml =
            "<Prefix>KTLX/</Prefix><Contents><Key>KTLX/9/20261223-192333-001-S</Key></Contents><Contents><Key>KTLX/9/20261223-192333-002-I</Key></Contents>";
        let keys: Vec<_> = tags(xml, "Key").collect();
        assert_eq!(keys, ["KTLX/9/20261223-192333-001-S", "KTLX/9/20261223-192333-002-I"]);
        assert_eq!(start_of(keys[1]), Some("20261223-192333"));
        assert_eq!(number_of(keys[1]), 2);
    }
}
