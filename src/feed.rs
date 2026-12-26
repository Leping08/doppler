//! Follows one radar's real-time Level II chunks in NOAA's public bucket, and fetches its last hour.
//!
//! Keys look like `KTLX/585/20261223-192333-062-I`: site, a volume number that cycles through
//! 1..=999, the volume's start time, the chunk's number, and S, I or E for its first, middle and
//! last chunks. The bucket keeps about two days.

mod airport;

use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use crate::geo::{Kind, Site};
use crate::net::{Client, Result};
use crate::recovery::{Watch, Woke, now_ms, retry_after, wait};
use crate::sweep::{Builder, Scan, same_tilt};

const BUCKET: &str = "https://unidata-nexrad-level2-chunks.s3.amazonaws.com";
const POLL: Duration = Duration::from_secs(2);
/// A volume takes at most about 10 minutes; past this, look for the newest one again.
const QUIET_SECONDS: i64 = 12 * 60;
/// Chunks come every few seconds. A radar can cut a volume short, so after this look for the next.
const STALLED_SECONDS: i64 = 60;
const WORKERS: usize = 12;
/// Times to ask for a chunk while the bucket still answers.
const TRIES: u32 = 3;
/// A search for the newest volume lists some 40 folders, so asks closer than this share one.
const JOIN_EVERY_MS: i64 = 5_000;
/// How far back a loop reaches.
pub const HISTORY_SECONDS: i64 = 60 * 60;
/// Volumes to look back through. The quickest take over 4 minutes.
const HISTORY_VOLUMES: u16 = 15;

pub enum Update {
    /// From the volume being followed, or the one before it.
    Scans(Vec<Scan>),
    /// From the past hour, which says nothing of whether new ones are arriving.
    Past(Vec<Scan>),
    /// The tilts the radar is scanning, lowest first.
    Tilts(Vec<f32>),
    /// The bucket answers again, and holds nothing newer than what was sent.
    Reached,
    /// The site has no recent data, or the network failed.
    Offline,
    /// The feed went straight to the newest volume. This one and those since may have holes.
    Skipped(u64),
    /// The past hour didn't load. It is tried again shortly.
    HistoryFailed,
    /// Every past scan of this tilt has arrived.
    HistoryDone(f32),
}

/// What to follow: a site, and the tilt to load first and keep an hour of.
#[derive(Clone, Copy)]
pub struct Ask {
    pub site: &'static Site,
    pub tilt: f32,
    pub want: Want,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Want {
    /// A new site or tilt: all of it.
    All,
    /// Time or the network was lost: go to the newest volume now, keeping what still holds.
    Newest,
    /// The past hour again, from this volume on.
    Since(u64),
    /// No one is looking: download nothing until the next ask.
    Nothing,
}

/// Sends what to follow to both feed threads.
pub struct Feed {
    live: Sender<Ask>,
    history: Sender<Ask>,
}

impl Feed {
    pub fn ask(&self, ask: Ask) {
        if !matches!(ask.want, Want::Since(_)) {
            self.live.send(ask).ok();
        }
        self.history.send(ask).ok();
    }
}

/// Starts the live and history threads; `publish` hears updates for the site they name.
pub fn start(publish: impl Fn(&'static Site, Update) + Send + Sync + 'static) -> Feed {
    let publish: Arc<Publish> = Arc::new(publish);
    let spawn = |name: &str, begin: fn(Ask) -> Box<dyn Follow>| {
        let (tx, rx) = mpsc::channel();
        let publish = publish.clone();
        std::thread::Builder::new().name(name.into()).spawn(move || drive(&rx, &*publish, begin)).expect("spawn a feed thread");
        tx
    };
    Feed { live: spawn("radar-live", live), history: spawn("radar-history", history) }
}

type Publish = dyn Fn(&'static Site, Update) + Send + Sync;

/// A feed of one site, which does its work a step at a time so that it can hear asks in between.
trait Follow {
    /// Hears another ask for the same site.
    fn hear(&mut self, ask: Ask);
    /// Time was lost, or a step failed: look at the bucket afresh, keeping what is already loaded.
    fn recheck(&mut self);
    /// Does the next piece of work and says how long to wait before the one after, or `None` to
    /// wait for an ask.
    fn step(&mut self, bucket: &Bucket, publish: &Publish) -> Result<Option<Duration>>;
    /// Nothing is left to do for now.
    fn caught_up(&self) -> bool;
    /// What to say when a step fails.
    fn failed(&self) -> Update;
}

fn live(ask: Ask) -> Box<dyn Follow> {
    match ask.site.kind {
        Kind::Nexrad => Box::new(Live::new(ask)),
        Kind::Airport => Box::new(airport::Live::new(ask)),
    }
}

fn history(ask: Ask) -> Box<dyn Follow> {
    match ask.site.kind {
        Kind::Nexrad => Box::new(History::new(ask)),
        Kind::Airport => Box::new(airport::History::new(ask)),
    }
}

/// Runs a feed, trying again after a failure and waiting longer as failures follow each other.
fn drive(asks: &Receiver<Ask>, publish: &Publish, begin: fn(Ask) -> Box<dyn Follow>) {
    let Ok(ask) = asks.recv() else { return };
    let (mut feed, mut site) = (begin(ask), ask.site);
    let (mut client, mut watch, mut failures) = (Client::new(), Watch::new(), 0);
    loop {
        let next = feed.step(&Bucket { get: &|url| client.bytes(url), site }, publish);
        let pause = next.unwrap_or_else(|error| {
            eprintln!("{}: {error}", site.id);
            publish(site, feed.failed());
            feed.recheck();
            failures += 1;
            Some(retry_after(failures))
        });
        // With more to do at once, it hasn't yet got through what failed.
        if feed.caught_up() {
            failures = 0;
        }
        let woke = match pause {
            Some(time) => wait(asks, &mut watch, time),
            None => asks.recv().map_or(Woke::Quit, Woke::Asked),
        };
        match woke {
            Woke::Due => {}
            Woke::Slept => {
                feed.recheck();
                // Connections opened before the sleep are dead, but would look young.
                (client, failures) = (Client::new(), 0);
            }
            Woke::Asked(ask) => {
                for ask in std::iter::once(ask).chain(asks.try_iter()) {
                    if ask.want == Want::Newest {
                        client = Client::new();
                    }
                    if std::ptr::eq(ask.site, site) {
                        feed.hear(ask);
                    } else {
                        (feed, site) = (begin(ask), ask.site);
                    }
                }
                failures = 0;
            }
            Woke::Quit => return,
        }
    }
}

/// A volume's number and its start time, as `YYYYMMDD-HHMMSS`.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Volume {
    number: u16,
    start: String,
}

impl Volume {
    fn id(&self) -> u64 {
        self.start.replace('-', "").parse().unwrap_or(0)
    }

    fn age_seconds(&self) -> Option<i64> {
        let start = jiff::civil::DateTime::strptime("%Y%m%d-%H%M%S", &self.start).ok()?.to_zoned(jiff::tz::TimeZone::UTC).ok()?;
        Some(jiff::Timestamp::now().as_second() - start.timestamp().as_second())
    }
}

/// Whether a volume that started this long ago can't be the one being scanned, so that stepping on
/// from it would replay the past.
fn behind(age_seconds: Option<i64>) -> bool {
    age_seconds.is_none_or(|age| age > QUIET_SECONDS)
}

#[derive(Debug, PartialEq)]
enum Join {
    /// The volume being followed is still the newest.
    Stay,
    /// It has all arrived, and the newest is the one after it.
    Next,
    /// Go to the newest, leaving a gap.
    Skip,
}

/// How to get from the volume being followed to the newest.
fn join(held: &Volume, finished: bool, newest: &Volume, previous: Option<&Volume>) -> Join {
    if held.start >= newest.start {
        Join::Stay
    } else if finished && previous == Some(held) {
        Join::Next
    } else {
        Join::Skip
    }
}

/// Follows the newest volume, chunk by chunk.
struct Live {
    ask: Ask,
    builder: Builder,
    volume: Option<Volume>,
    /// The one before it, until its scan of the tilt in view has loaded.
    previous: Option<Volume>,
    /// The volume's last chunk listed so far.
    last: Option<String>,
    /// Chunks to fetch, and how many times each has been lost.
    queue: Vec<(String, u32)>,
    /// Look for the newest volume before anything else.
    seek: bool,
    sought_ms: i64,
    /// Say when the bucket next answers.
    tell: bool,
    /// When a new chunk was last listed.
    heard_ms: i64,
    resting: bool,
    caught_up: bool,
}

impl Live {
    fn new(ask: Ask) -> Self {
        Self {
            ask,
            builder: Builder::default(),
            volume: None,
            previous: None,
            last: None,
            queue: Vec::new(),
            seek: true,
            sought_ms: 0,
            tell: true,
            heard_ms: now_ms(),
            resting: ask.want == Want::Nothing,
            caught_up: false,
        }
    }
}

impl Follow for Live {
    /// A change of tilt needs nothing here: every tilt of the current volume is kept.
    fn hear(&mut self, ask: Ask) {
        self.ask = ask;
        self.resting = ask.want == Want::Nothing;
        if ask.want == Want::Newest {
            self.seek |= (now_ms() - self.sought_ms).abs() > JOIN_EVERY_MS;
            self.tell = true;
        }
    }

    fn recheck(&mut self) {
        (self.seek, self.tell, self.caught_up) = (true, true, false);
    }

    fn step(&mut self, bucket: &Bucket, publish: &Publish) -> Result<Option<Duration>> {
        if self.resting {
            return Ok(None);
        }
        if self.seek {
            self.seek(bucket, publish)?;
        }
        if let Some(previous) = self.previous.clone() {
            self.previous = None;
            // The past hour has it too, so losing it here mustn't hold up the volume being scanned.
            if let Err(error) = self.load_previous(&previous, bucket, publish) {
                eprintln!("{}: the volume before the newest: {error}", self.ask.site.id);
            }
            return Ok(Some(Duration::ZERO));
        }
        // Between batches of a long queue there is no need to look for more.
        if self.queue.is_empty() || self.caught_up {
            self.list(bucket, publish)?;
            if self.seek {
                return Ok(Some(Duration::ZERO));
            }
        }
        let batch: Vec<(String, u32)> = self.queue.drain(..self.queue.len().min(WORKERS)).collect();
        let keys: Vec<String> = batch.iter().map(|(key, _)| key.clone()).collect();
        let lost = bucket.load(&mut self.builder, &keys);
        bucket.send(&mut self.builder, publish, Update::Scans);
        let again = batch.into_iter().filter(|(key, times)| lost.contains(key) && times + 1 < TRIES);
        self.queue.extend(again.map(|(key, times)| (key, times + 1)));
        self.caught_up = self.queue.is_empty() || !lost.is_empty();
        Ok(Some(if self.caught_up { POLL } else { Duration::ZERO }))
    }

    fn caught_up(&self) -> bool {
        self.caught_up
    }

    fn failed(&self) -> Update {
        Update::Offline
    }
}

impl Live {
    /// Finds the newest volume, and goes to it unless it's the one being followed.
    fn seek(&mut self, bucket: &Bucket, publish: &Publish) -> Result<()> {
        let (newest, previous) = bucket.newest()?;
        (self.seek, self.sought_ms, self.heard_ms) = (false, now_ms(), now_ms());
        let finished = self.finished();
        let held = self.volume.as_ref();
        match held.map_or(Join::Skip, |held| join(held, finished, &newest, previous.as_ref())) {
            Join::Stay => {}
            Join::Next => self.follow(newest),
            Join::Skip => {
                if let Some(held) = held {
                    publish(self.ask.site, Update::Skipped(held.id()));
                }
                // The next sweeps start as copies of the ones held, which are now too old for that.
                self.builder = Builder::default();
                self.previous = previous;
                self.follow(newest);
            }
        }
        Ok(())
    }

    fn follow(&mut self, volume: Volume) {
        self.volume = Some(volume);
        self.last = None;
        self.queue.clear();
        self.heard_ms = now_ms();
    }

    /// Every chunk of the volume has been fetched.
    fn finished(&self) -> bool {
        self.queue.is_empty() && self.last.as_ref().is_some_and(|k| k.ends_with("-E"))
    }

    /// The new volume's first sweep replaces the last volume's radial by radial, so shows that first.
    fn load_previous(&mut self, previous: &Volume, bucket: &Bucket, publish: &Publish) -> Result<()> {
        let keys = bucket.keys(previous, None)?;
        let first = keys.first().ok_or("an empty volume")?;
        self.builder.start(previous.id(), bucket.chunk(first)?)?;
        publish(self.ask.site, Update::Tilts(self.builder.tilts()));
        if let Some(pass) = self.builder.passes.iter().rfind(|p| same_tilt(p.tilt, self.ask.tilt)).cloned() {
            let keys = keys.into_iter().filter(|k| pass.chunks.contains(&number_of(k))).collect();
            bucket.load_all(&mut self.builder, previous, keys)?;
            bucket.send(&mut self.builder, publish, Update::Scans);
        }
        Ok(())
    }

    /// No more of the volume is coming, or seems to be.
    fn ended(&self) -> bool {
        self.finished() || self.queue.is_empty() && (now_ms() - self.heard_ms).abs() > STALLED_SECONDS * 1000
    }

    /// Queues the volume's new chunks, or goes on to the next volume once it has ended.
    fn list(&mut self, bucket: &Bucket, publish: &Publish) -> Result<()> {
        let Some(volume) = self.volume.clone() else { return Ok(()) };
        let mut keys = bucket.keys(&volume, self.last.as_deref())?;
        if let Some(newest) = keys.last().cloned() {
            self.heard_ms = now_ms();
            if self.last.is_none() {
                self.builder.start(volume.id(), bucket.chunk(&keys.remove(0))?)?;
                publish(self.ask.site, Update::Tilts(self.builder.tilts()));
                // Joining partway through: the tilt in view comes first.
                let asked = |k: &String| self.builder.passes.iter().any(|p| same_tilt(p.tilt, self.ask.tilt) && p.chunks.contains(&number_of(k)));
                keys.sort_by_key(|k| !asked(k));
            }
            self.last = Some(newest);
            self.queue.extend(keys.into_iter().map(|k| (k, 0)));
        } else if self.ended()
            && let Some(next) = bucket.after(&volume)?
        {
            if behind(next.age_seconds()) {
                self.seek = true;
            } else {
                self.follow(next);
                return self.list(bucket, publish);
            }
        } else if (now_ms() - self.heard_ms).abs() > QUIET_SECONDS * 1000 {
            self.seek = true;
        }
        if !self.seek && std::mem::take(&mut self.tell) {
            publish(self.ask.site, Update::Reached);
        }
        Ok(())
    }
}

/// Fetches the last hour at one tilt, newest first, and any part of it again when asked.
struct History {
    ask: Ask,
    /// Volumes from this one on are wanted.
    from: u64,
    /// Those of them already loaded.
    done: Vec<u64>,
    /// Those still to load, once they've been looked for.
    left: Option<Vec<Volume>>,
    /// The volume that failed last, and how many times.
    failed: (u64, u32),
    complete: bool,
    resting: bool,
}

impl History {
    fn new(ask: Ask) -> Self {
        Self { ask, from: 0, done: Vec::new(), left: None, failed: (0, 0), complete: false, resting: ask.want == Want::Nothing }
    }
}

impl Follow for History {
    fn hear(&mut self, ask: Ask) {
        self.resting = ask.want == Want::Nothing;
        match ask.want {
            Want::All => *self = Self::new(ask),
            Want::Since(id) => {
                // An hour that was still loading is still wanted whole.
                self.from = if self.complete { id } else { self.from.min(id) };
                self.done.retain(|&done| done < id);
                (self.left, self.complete) = (None, false);
            }
            // Hearing it has already ended any wait to try again.
            Want::Newest | Want::Nothing => {}
        }
    }

    fn recheck(&mut self) {
        self.left = None;
    }

    fn step(&mut self, bucket: &Bucket, publish: &Publish) -> Result<Option<Duration>> {
        if self.complete || self.resting {
            return Ok(None);
        }
        let mut left = match self.left.take() {
            Some(left) => left,
            None => bucket.past_hour()?.into_iter().filter(|v| v.id() >= self.from && !self.done.contains(&v.id())).collect(),
        };
        if left.is_empty() {
            self.complete = true;
            publish(self.ask.site, Update::HistoryDone(self.ask.tilt));
            return Ok(None);
        }
        let volume = left.remove(0);
        if let Err(error) = self.load(&volume, bucket, publish) {
            let times = if self.failed.0 == volume.id() { self.failed.1 + 1 } else { 1 };
            self.failed = (volume.id(), times);
            // One bad volume mustn't keep the older ones from loading.
            if times < TRIES {
                return Err(error);
            }
            eprintln!("{}: skipped a past volume: {error}", self.ask.site.id);
        }
        self.done.push(volume.id());
        self.left = Some(left);
        Ok(Some(Duration::ZERO))
    }

    fn caught_up(&self) -> bool {
        self.complete
    }

    fn failed(&self) -> Update {
        Update::HistoryFailed
    }
}

impl History {
    fn load(&self, volume: &Volume, bucket: &Bucket, publish: &Publish) -> Result<()> {
        let keys = bucket.keys(volume, None)?;
        let Some(first) = keys.first().filter(|k| k.ends_with("-S")) else { return Ok(()) };
        let mut builder = Builder::default();
        builder.start(volume.id(), bucket.chunk(first)?)?;
        let asked: Vec<_> = builder.passes.iter().filter(|p| same_tilt(p.tilt, self.ask.tilt)).map(|p| p.chunks.clone()).collect();
        let keys = keys.into_iter().filter(|k| asked.iter().any(|chunks| chunks.contains(&number_of(k)))).collect();
        bucket.load_all(&mut builder, volume, keys)?;
        bucket.send(&mut builder, publish, Update::Past);
        Ok(())
    }
}

struct Bucket<'a> {
    get: &'a (dyn Fn(&str) -> Result<Vec<u8>> + Sync),
    site: &'static Site,
}

impl Bucket<'_> {
    /// The newest volume and the one before it.
    fn newest(&self) -> Result<(Volume, Option<Volume>)> {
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

    fn after(&self, volume: &Volume) -> Result<Option<Volume>> {
        Ok(self.start_time(volume.number % 999 + 1)?.filter(|next| next.start > volume.start))
    }

    /// The volume's chunk keys after `last`, in order.
    fn keys(&self, volume: &Volume, last: Option<&str>) -> Result<Vec<String>> {
        let mut url = format!("{BUCKET}/?list-type=2&prefix={}/{}/{}", self.site.id, volume.number, volume.start);
        if let Some(last) = last {
            url += &format!("&start-after={last}");
        }
        Ok(tags(&self.text(&url)?, "Key").map(String::from).collect())
    }

    fn chunk(&self, key: &str) -> Result<Vec<u8>> {
        (self.get)(&format!("{BUCKET}/{key}"))
    }

    fn text(&self, url: &str) -> Result<String> {
        Ok(String::from_utf8((self.get)(url)?)?)
    }

    /// The volumes that began in the past hour, newest first, but for the newest of all.
    fn past_hour(&self) -> Result<Vec<Volume>> {
        let (newest, _) = self.newest()?;
        let numbers: Vec<u16> = (1..=HISTORY_VOLUMES).map(|back| (newest.number + 998 - back) % 999 + 1).collect();
        let found: Result<Vec<_>> = parallel(&numbers, |&n| self.start_time(n)).into_iter().collect();
        let recent = |v: &Volume| v.start < newest.start && v.age_seconds().is_some_and(|age| age < HISTORY_SECONDS);
        Ok(found?.into_iter().flatten().filter(recent).collect())
    }

    /// Fetches chunks at once, and returns the keys of those that didn't arrive.
    fn load(&self, builder: &mut Builder, keys: &[String]) -> Vec<String> {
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
    fn load_all(&self, builder: &mut Builder, volume: &Volume, mut keys: Vec<String>) -> Result<()> {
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
    fn send(&self, builder: &mut Builder, publish: &Publish, update: fn(Vec<Scan>) -> Update) {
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
fn start_of(key: &str) -> Option<&str> {
    key.rsplit('/').next()?.get(..15)
}

/// 62 from `…-062-I`; 0 when there is none.
fn number_of(key: &str) -> usize {
    key.rsplit('-').nth(1).and_then(|n| n.parse().ok()).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::collections::{BTreeMap, HashSet};
    use std::sync::Mutex;

    /// A first chunk whose pattern is one split cut at 0.5 degrees: chunks 2 to 13.
    fn first_chunk() -> Vec<u8> {
        const CUTS: usize = 2;
        let mut body = vec![0; 22 + CUTS * 46];
        body[6..8].copy_from_slice(&(CUTS as u16).to_be_bytes());
        for cut in body[22..].chunks_mut(46) {
            cut[..2].copy_from_slice(&88u16.to_be_bytes());
            cut[4] = 1;
        }
        let mut frame = vec![0; 28];
        frame[12..14].copy_from_slice(&((16 + body.len()) as u16 / 2).to_be_bytes());
        frame[15] = 5;
        frame[24..28].copy_from_slice(&[0, 1, 0, 1]);
        frame.extend(body);
        frame.resize(2432, 0);
        [vec![0; 24], frame].concat()
    }

    /// A made-up bucket holding KTLX's volumes, and what was asked of it.
    #[derive(Default)]
    struct Fake {
        chunks: Mutex<BTreeMap<String, Vec<u8>>>,
        /// Chunks that fail to download.
        lost: Mutex<HashSet<String>>,
        down: Mutex<bool>,
        fetched: Mutex<Vec<String>>,
        heard: Arc<Mutex<Vec<String>>>,
    }

    impl Fake {
        /// Adds chunks of the volume that began some minutes ago. The 13th is its last.
        fn put(&self, number: u16, minutes_ago: i64, chunks: std::ops::RangeInclusive<usize>) {
            for n in chunks {
                let kind = ["I", "S", "E"][(n == 1) as usize + 2 * (n == 13) as usize];
                let bytes = if n == 1 { first_chunk() } else { vec![0; 8] };
                self.chunks.lock().unwrap().insert(format!("{}-{n:03}-{kind}", Self::prefix(number, minutes_ago)), bytes);
            }
        }

        fn prefix(number: u16, minutes_ago: i64) -> String {
            // One moment for the whole test, so that names don't change as it runs.
            static NOW: std::sync::OnceLock<i64> = std::sync::OnceLock::new();
            let at = NOW.get_or_init(|| now_ms() / 1000) - minutes_ago * 60;
            format!("KTLX/{number}/{}", jiff::Timestamp::from_second(at).unwrap().strftime("%Y%m%d-%H%M%S"))
        }

        fn get(&self, url: &str) -> Result<Vec<u8>> {
            if *self.down.lock().unwrap() {
                return Err("no network".into());
            }
            let chunks = self.chunks.lock().unwrap();
            let Some((_, query)) = url.split_once("/?") else {
                let key = url.strip_prefix(BUCKET).unwrap().trim_start_matches('/');
                self.fetched.lock().unwrap().push(key.into());
                let lost = self.lost.lock().unwrap().contains(key);
                return if lost { Err("lost".into()) } else { Ok(chunks[key].clone()) };
            };
            let part = |name: &str| query.split('&').find_map(|p| p.strip_prefix(name)?.strip_prefix('='));
            let (prefix, after) = (part("prefix").unwrap(), part("start-after").unwrap_or(""));
            let keys = chunks.keys().filter(|k| k.starts_with(prefix) && k.as_str() > after);
            let listing: String = if part("delimiter").is_some() {
                let folders: std::collections::BTreeSet<&str> = keys.map(|k| k.rsplit_once('/').unwrap().0).collect();
                folders.iter().map(|f| format!("<Prefix>{f}/</Prefix>")).collect()
            } else {
                keys.map(|k| format!("<Key>{k}</Key>")).collect()
            };
            Ok(listing.into())
        }

        fn step<F: Follow>(&self, feed: &mut F) -> Result<Option<Duration>> {
            let heard = self.heard.clone();
            let publish = move |_: &'static Site, update: Update| {
                heard.lock().unwrap().push(match update {
                    Update::Reached => "reached".into(),
                    Update::Skipped(id) => format!("skipped {id}"),
                    Update::HistoryDone(_) => "history done".into(),
                    _ => return,
                });
            };
            feed.step(&Bucket { get: &|url| self.get(url), site: site() }, &publish)
        }

        /// Steps until the feed has nothing left to do for now.
        fn settle<F: Follow>(&self, feed: &mut F) {
            for _ in 0..50 {
                if self.step(feed).unwrap() != Some(Duration::ZERO) {
                    return;
                }
            }
            panic!("the feed never settles");
        }

        /// What was fetched since the last call, as volume and chunk numbers, in order.
        fn fetched(&self) -> Vec<(u16, usize)> {
            let mut keys = std::mem::take(&mut *self.fetched.lock().unwrap());
            keys.sort();
            keys.iter().map(|k| (k.split('/').nth(1).unwrap().parse().unwrap(), number_of(k))).collect()
        }

        fn heard(&self) -> Vec<String> {
            std::mem::take(&mut *self.heard.lock().unwrap())
        }
    }

    fn site() -> &'static Site {
        crate::geo::site("KTLX").unwrap()
    }

    fn ask(want: Want) -> Ask {
        Ask { site: site(), tilt: 0.5, want }
    }

    fn id(number: u16, minutes_ago: i64) -> u64 {
        Volume { number, start: start_of(&Fake::prefix(number, minutes_ago)).unwrap().into() }.id()
    }

    fn whole(number: u16) -> Vec<(u16, usize)> {
        (1..=13).map(|n| (number, n)).collect()
    }

    #[test]
    fn after_sleep_the_feed_goes_straight_to_the_newest_volume() {
        let bucket = Fake::default();
        bucket.put(9, 185, 1..=13);
        bucket.put(10, 180, 1..=5);
        let mut live = Live::new(ask(Want::All));
        bucket.settle(&mut live);
        assert_eq!(bucket.heard(), ["reached"]);
        bucket.fetched();

        bucket.put(10, 180, 6..=13);
        for n in 11..=44 {
            bucket.put(n, 180 - (n as i64 - 10) * 5, 1..=13);
        }
        bucket.put(45, 5, 1..=13);
        bucket.put(46, 0, 1..=4);
        live.recheck();
        bucket.settle(&mut live);
        let expected = [whole(45), (1..=4).map(|n| (46, n)).collect()].concat();
        assert_eq!(bucket.fetched(), expected, "none of the 35 volumes missed are stepped through");
        assert_eq!(bucket.heard(), [format!("skipped {}", id(10, 180)), "reached".into()]);
    }

    #[test]
    fn a_feed_left_behind_jumps_even_if_nothing_tells_it_of_the_gap() {
        let bucket = Fake::default();
        bucket.put(9, 65, 1..=13);
        bucket.put(10, 60, 1..=13);
        let mut live = Live::new(ask(Want::All));
        bucket.settle(&mut live);
        bucket.fetched();
        for (n, ago) in (11..=20).zip((5..=50).rev().step_by(5)) {
            bucket.put(n, ago, 1..=13);
        }
        bucket.settle(&mut live);
        let volumes: HashSet<u16> = bucket.fetched().into_iter().map(|c| c.0).collect();
        assert_eq!(volumes, HashSet::from([19, 20]));
    }

    #[test]
    fn a_short_outage_fetches_only_what_it_missed() {
        let bucket = Fake::default();
        bucket.put(9, 7, 1..=13);
        bucket.put(10, 2, 1..=5);
        let mut live = Live::new(ask(Want::All));
        bucket.settle(&mut live);
        bucket.fetched();

        *bucket.down.lock().unwrap() = true;
        assert!(bucket.step(&mut live).is_err());
        live.recheck();
        assert!(bucket.step(&mut live).is_err());
        live.recheck();
        *bucket.down.lock().unwrap() = false;
        bucket.put(10, 2, 6..=8);
        bucket.heard();
        bucket.settle(&mut live);
        assert_eq!(bucket.fetched(), [(10, 6), (10, 7), (10, 8)]);
        assert_eq!(bucket.heard(), ["reached"], "nothing was skipped");
    }

    #[test]
    fn a_lost_chunk_is_fetched_again_but_not_for_ever() {
        let bucket = Fake::default();
        bucket.put(9, 7, 1..=13);
        bucket.put(10, 2, 1..=6);
        let lost = format!("{}-004-I", Fake::prefix(10, 2));
        bucket.lost.lock().unwrap().insert(lost.clone());
        let mut live = Live::new(ask(Want::All));
        bucket.settle(&mut live);
        bucket.fetched();
        bucket.lost.lock().unwrap().clear();
        bucket.settle(&mut live);
        assert_eq!(bucket.fetched(), [(10, 4)]);
        bucket.settle(&mut live);
        assert_eq!(bucket.fetched(), [], "it came");

        bucket.lost.lock().unwrap().insert(format!("{}-007-I", Fake::prefix(10, 2)));
        bucket.put(10, 2, 7..=13);
        (0..6).for_each(|_| bucket.settle(&mut live));
        let tries = bucket.fetched().iter().filter(|c| **c == (10, 7)).count();
        assert_eq!(tries, TRIES as usize);
        bucket.put(11, 0, 1..=2);
        bucket.settle(&mut live);
        assert_eq!(bucket.fetched(), [(11, 1), (11, 2)], "nor does it hold up the next volume");
    }

    #[test]
    fn no_radar_is_downloaded_while_resting() {
        let bucket = Fake::default();
        bucket.put(9, 7, 1..=13);
        bucket.put(10, 2, 1..=5);
        let mut live = Live::new(ask(Want::All));
        bucket.settle(&mut live);
        bucket.fetched();
        live.hear(ask(Want::Nothing));
        bucket.put(10, 2, 6..=8);
        assert_eq!(bucket.step(&mut live).unwrap(), None);
        live.hear(ask(Want::Newest));
        bucket.settle(&mut live);
        assert_eq!(bucket.fetched(), [(10, 6), (10, 7), (10, 8)]);

        let mut history = History::new(ask(Want::All));
        history.hear(ask(Want::Nothing));
        bucket.settle(&mut history);
        assert!(bucket.fetched().is_empty());
        history.hear(ask(Want::Newest));
        bucket.settle(&mut history);
        assert_eq!(bucket.fetched(), whole(9));
    }

    #[test]
    fn a_gap_in_the_hour_is_filled_without_fetching_the_rest_again() {
        let bucket = Fake::default();
        for (n, ago) in (1..=6).zip((5..=30).rev().step_by(5)) {
            bucket.put(n, ago, 1..=13);
        }
        let mut history = History::new(ask(Want::All));
        bucket.settle(&mut history);
        let volumes = |b: &Fake| b.fetched().into_iter().map(|c| c.0).collect::<std::collections::BTreeSet<_>>().into_iter().collect::<Vec<_>>();
        assert_eq!(volumes(&bucket), [1, 2, 3, 4, 5]);
        assert_eq!(bucket.heard(), ["history done"]);
        bucket.put(7, 0, 1..=3);

        history.hear(ask(Want::Since(id(5, 10))));
        *bucket.down.lock().unwrap() = true;
        assert!(bucket.step(&mut history).is_err());
        history.recheck();
        *bucket.down.lock().unwrap() = false;
        bucket.settle(&mut history);
        assert_eq!(volumes(&bucket), [5, 6], "the newest is the live feed's to load");
        assert_eq!(bucket.heard(), ["history done"]);
        bucket.settle(&mut history);
        assert!(volumes(&bucket).is_empty());
    }

    #[test]
    fn a_volume_cut_short_does_not_hold_up_the_next() {
        let bucket = Fake::default();
        bucket.put(9, 7, 1..=13);
        bucket.put(10, 5, 1..=6);
        let mut live = Live::new(ask(Want::All));
        bucket.settle(&mut live);
        bucket.fetched();
        bucket.put(11, 1, 1..=3);
        bucket.settle(&mut live);
        assert_eq!(bucket.fetched(), [], "more of the last one may be coming");
        live.heard_ms -= (STALLED_SECONDS + 1) * 1000;
        bucket.settle(&mut live);
        assert_eq!(bucket.fetched(), [(11, 1), (11, 2), (11, 3)]);
    }

    #[test]
    fn a_bad_first_chunk_costs_only_its_own_volume() {
        let bucket = Fake::default();
        for (n, ago) in (1..=5).zip((5..=25).rev().step_by(5)) {
            bucket.put(n, ago, 1..=13);
        }
        bucket.put(6, 0, 1..=4);
        bucket.lost.lock().unwrap().insert(format!("{}-001-S", Fake::prefix(5, 5)));
        let mut live = Live::new(ask(Want::All));
        bucket.settle(&mut live);
        assert_eq!(bucket.fetched().iter().filter(|c| c.0 == 6).count(), 4);

        let mut history = History::new(ask(Want::All));
        for _ in 0..20 {
            if bucket.step(&mut history).is_err() {
                history.recheck();
            }
        }
        assert!(history.complete);
        let loaded: HashSet<u16> = bucket.fetched().into_iter().filter(|c| c.1 == 13).map(|c| c.0).collect();
        assert_eq!(loaded, HashSet::from([1, 2, 3, 4]));
    }

    #[test]
    fn a_search_survives_the_odd_lost_request() {
        let bucket = Fake::default();
        (1..=400).for_each(|n| bucket.put(n, (400 - n as i64) * 5, 1..=1));
        let asked = std::sync::atomic::AtomicU32::new(0);
        let get = |url: &str| {
            // Never the first, which finds out whether there is a network at all.
            let n = asked.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            if n % 10 == 5 { Err("lost".into()) } else { bucket.get(url) }
        };
        let (newest, previous) = Bucket { get: &get, site: site() }.newest().unwrap();
        assert_eq!((newest.number, previous.unwrap().number), (400, 399));
    }

    #[test]
    fn joining_leaves_a_gap_only_when_a_volume_was_missed() {
        let v = |number: u16, start: &str| Volume { number, start: start.into() };
        let (a, b, c) = (v(998, "20261226-070000"), v(999, "20261226-070500"), v(1, "20261226-071000"));
        assert_eq!(join(&c, false, &c, Some(&b)), Join::Stay);
        assert_eq!(join(&b, true, &c, Some(&b)), Join::Next);
        assert_eq!(join(&b, false, &c, Some(&b)), Join::Skip, "its last chunks never came");
        assert_eq!(join(&a, true, &c, Some(&b)), Join::Skip);
        assert_eq!(join(&b, true, &c, None), Join::Skip);
    }

    #[test]
    fn a_volume_too_old_to_be_the_one_being_scanned_is_behind() {
        assert!(!behind(Some(0)) && !behind(Some(10 * 60)));
        assert!(!behind(Some(-90)), "a clock running slow");
        assert!(behind(Some(13 * 60)) && behind(None));
    }

    #[test]
    fn listings_give_keys_volume_starts_and_chunk_numbers() {
        let xml = "<Prefix>KTLX/</Prefix><Contents><Key>KTLX/9/20261223-192333-001-S</Key></Contents><Contents><Key>KTLX/9/20261223-192333-002-I</Key></Contents>";
        let keys: Vec<_> = tags(xml, "Key").collect();
        assert_eq!(keys, ["KTLX/9/20261223-192333-001-S", "KTLX/9/20261223-192333-002-I"]);
        assert_eq!(start_of(keys[1]), Some("20261223-192333"));
        assert_eq!(number_of(keys[1]), 2);
    }
}
