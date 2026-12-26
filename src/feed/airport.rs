//! Follows an airport's Terminal Doppler radar, and fetches its last hour, from NOAA's bucket of Level III
//! products.
//!
//! These radars don't publish Level II. Each scan at one of three low tilts comes as two files, of
//! reflectivity (`TZ0` to `TZ2`) and velocity (`TV0` to `TV2`), with gates of 150 m that end about 89 km
//! out. A longer look at the lowest tilt (`TZL`), with gates of 300 m, reaches 417 km.
//!
//! In calm weather there's a scan of each tilt every six minutes. With storms near the airport the lowest
//! comes every minute, and the highest product can alternate between two tilts, so a scan's tilt is read from
//! its file. The longer look still comes every six minutes. Velocities arrive already unfolded.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::Read;
use std::sync::Arc;
use std::time::Duration;

use super::{Ask, Bucket, Follow, HISTORY_SECONDS, Publish, TRIES, Update, Want, parallel, tags};
use crate::geo::Site;
use crate::level3::{BUCKET, HEADER, Message, i16_at, stamp, starts};
use crate::net::Result;
use crate::palette::Moment;
use crate::recovery::now_ms;
use crate::sweep::{Format, Scan, ScanId, Sweep, Sweeps, same_tilt};

/// Products of each kind.
const TILTS: usize = 3;
const REFLECTIVITY: i16 = 180;
const VELOCITY: i16 = 182;
const LONG_RANGE: i16 = 186;
const GATE_M: f32 = 150.0;
/// A long-range gate covers this many of the others.
const LONG_GATES: usize = 2;
const ROWS: usize = 360;

const POLL: Duration = Duration::from_secs(10);
/// Scans to fetch at once.
const TOGETHER: usize = 4;
/// How far back to look for a radar's newest scans.
const LOOK_MS: i64 = (HISTORY_SECONDS + 15 * 60) * 1000;
/// How long before a scan the longer look that goes with it can be, and a file can lag the others.
const BESIDE_MS: i64 = 8 * 60_000;
/// By now a scan's velocities have come, if they're going to.
const SETTLED_MS: i64 = 3 * 60_000;
/// Joining takes this many of the newest from each product: the highest can have two tilts.
const NEWEST: usize = 2;
/// With more than this many missed, go to the newest and leave the rest to the past hour's feed.
const CATCH_UP: usize = 4;

/// One scan at one tilt, by the names of its files.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Cut {
    time: String,
    /// Which of the products it is, from 0.
    number: usize,
    /// Its velocities have come too.
    velocity: bool,
    /// The time of the longer look that goes round it.
    long: Option<String>,
}

impl Cut {
    fn id(&self) -> ScanId {
        (id(&self.time), self.number as u8)
    }
}

/// A name's time as the number `YYYYMMDDHHMMSS`.
fn id(time: &str) -> u64 {
    time.replace('_', "").parse().unwrap_or(0)
}

fn key(site: &Site, product: &str, time: &str) -> String {
    format!("{}_{product}_{time}", &site.id[1..])
}

/// The scans published since a time, oldest first.
fn cuts(bucket: &Bucket, since_ms: i64) -> Result<Vec<Cut>> {
    // Names are listed after one, not from it.
    let after = stamp(since_ms - 1000)?;
    let times = |product: &String| {
        let prefix = key(bucket.site, product, "");
        let listing = bucket.text(&format!("{BUCKET}/?list-type=2&prefix={prefix}&start-after={prefix}{after}"))?;
        Ok(tags(&listing, "Key").filter_map(|k| k.strip_prefix(&prefix)).filter(|t| starts(t).is_some()).map(str::to_owned).collect::<BTreeSet<_>>())
    };
    let products: Vec<String> = (0..TILTS).flat_map(|n| [format!("TZ{n}"), format!("TV{n}")]).chain(["TZL".into()]).collect();
    let mut lists = parallel(&products, times).into_iter().collect::<Result<Vec<_>>>()?;
    let long = lists.pop().unwrap_or_default();
    let beside = |time: &String| {
        let nearest = long.range(..=time.clone()).next_back()?;
        (starts(time)? - starts(nearest)? <= BESIDE_MS).then(|| nearest.clone())
    };
    let mut found = Vec::new();
    for (number, pair) in lists.chunks(2).enumerate() {
        found.extend(pair[0].iter().map(|time| Cut {
            time: time.clone(),
            number,
            velocity: pair[1].contains(time),
            long: beside(time).filter(|_| number == 0),
        }));
    }
    found.sort();
    Ok(found)
}

/// Downloads scans, keeping the longer looks they share.
#[derive(Default)]
struct Loader {
    long: BTreeMap<String, Option<Arc<Radials>>>,
    /// How many times each scan's files have been lost.
    lost: HashMap<ScanId, u32>,
}

impl Loader {
    /// The scans whose files arrived and could be read, and the cuts there's nothing more to do for. It
    /// fails when any files were lost, unless they have been too often, once it has said what came.
    fn load(&mut self, bucket: &Bucket, cuts: &[Cut]) -> (Vec<Scan>, Vec<Cut>, Result<()>) {
        let shared: BTreeSet<&String> = cuts.iter().filter_map(|c| c.long.as_ref()).collect();
        // Between longer looks, the last one is still to be shared.
        if !shared.is_empty() {
            self.long.retain(|time, _| shared.contains(time));
        }
        let missing: Vec<String> = shared.into_iter().filter(|t| !self.long.contains_key(*t)).cloned().collect();
        let mut failure = Ok(());
        for (time, file) in missing.iter().zip(parallel(&missing, |time| fetch(bucket, "TZL", time, LONG_RANGE))) {
            match file {
                Ok(radials) => {
                    self.long.insert(time.clone(), radials.map(Arc::new));
                }
                Err(error) => failure = Err(error),
            }
        }
        let files = |cut: &Cut| {
            let near = fetch(bucket, &format!("TZ{}", cut.number), &cut.time, REFLECTIVITY)?;
            let velocity = if cut.velocity { fetch(bucket, &format!("TV{}", cut.number), &cut.time, VELOCITY)? } else { None };
            Ok((near, velocity))
        };
        let (mut scans, mut done) = (Vec::new(), Vec::new());
        for (cut, files) in cuts.iter().zip(parallel(cuts, files)) {
            let long = cut.long.as_ref().map(|time| self.long.get(time));
            let again = {
                let lost = self.lost.entry(cut.id()).or_default();
                *lost += (files.is_err() || matches!(long, Some(None))) as u32;
                *lost < TRIES
            };
            match files {
                Ok((near, velocity)) => {
                    let long = long.flatten().and_then(|l| l.as_deref());
                    scans.extend(near.map(|near| scan(cut, &near, velocity.as_ref(), long)));
                    if cut.long.as_ref().is_none_or(|time| self.long.contains_key(time)) || !again {
                        done.push(cut.clone());
                    }
                }
                Err(error) if again => failure = Err(error),
                Err(error) => {
                    eprintln!("{}: gave up on a scan: {error}", key(bucket.site, &format!("TZ{}", cut.number), &cut.time));
                    done.push(cut.clone());
                }
            }
        }
        (scans, done, failure)
    }
}

/// A file's radials, or `None` if it can't be read, which it won't be next time either.
fn fetch(bucket: &Bucket, product: &str, time: &str, code: i16) -> Result<Option<Radials>> {
    let key = key(bucket.site, product, time);
    let file = (bucket.get)(&format!("{BUCKET}/{key}"))?;
    Ok(Radials::read(&file, code, bucket.site).inspect_err(|error| eprintln!("{key}: {error}")).ok())
}

/// Follows the newest scans at every tilt.
pub struct Live {
    ask: Ask,
    loader: Loader,
    /// The scans dealt with, and whether each came with velocities.
    held: BTreeMap<ScanId, bool>,
    /// The oldest scan wanted from each product, once the feed has joined it.
    from: [Option<u64>; TILTS],
    newest_ms: Option<i64>,
    /// The tilts scanned lately, and when each last was.
    tilts: Vec<(f32, i64)>,
    said: Vec<f32>,
    /// Say when the bucket next answers.
    tell: bool,
    resting: bool,
    caught_up: bool,
}

impl Live {
    pub fn new(ask: Ask) -> Self {
        Self {
            ask,
            loader: Loader::default(),
            held: BTreeMap::new(),
            from: [None; TILTS],
            newest_ms: None,
            tilts: Vec::new(),
            said: Vec::new(),
            tell: true,
            resting: ask.want == Want::Nothing,
            caught_up: false,
        }
    }

    /// The scans to fetch, and the last one held if some since then are being passed over.
    fn wanted(&mut self, listed: &[Cut]) -> (Vec<Cut>, Option<u64>) {
        let (mut wanted, mut skipped) = (Vec::new(), None);
        for (number, from) in self.from.iter_mut().enumerate() {
            let lacking = |c: &&Cut| c.number == number && self.held.get(&c.id()).is_none_or(|&velocity| c.velocity && !velocity);
            let mut fresh: Vec<Cut> = listed.iter().filter(|c| from.is_none_or(|from| c.id().0 >= from)).filter(lacking).cloned().collect();
            if from.is_none() || fresh.len() > CATCH_UP {
                if from.is_some() {
                    let last = self.held.keys().filter(|id| id.1 as usize == number).map(|id| id.0).max();
                    skipped = skipped.into_iter().chain(last).min();
                }
                fresh.drain(..fresh.len().saturating_sub(NEWEST));
                *from = fresh.first().map(|c| c.id().0).or(*from);
            }
            wanted.extend(fresh);
        }
        (wanted, skipped)
    }

    /// Says which tilts the radar scans, when that has changed.
    fn note_tilts(&mut self, scans: &[Scan], publish: &Publish) {
        for scan in scans {
            self.tilts.retain(|(tilt, ms)| !same_tilt(*tilt, scan.tilt) || *ms > scan.start_ms);
            if !self.tilts.iter().any(|(tilt, _)| same_tilt(*tilt, scan.tilt)) {
                self.tilts.push((scan.tilt, scan.start_ms));
            }
        }
        let newest = self.tilts.iter().map(|t| t.1).max().unwrap_or(0);
        self.tilts.retain(|(_, ms)| *ms > newest - 2 * BESIDE_MS);
        let mut tilts: Vec<f32> = self.tilts.iter().map(|t| t.0).collect();
        tilts.sort_by(f32::total_cmp);
        if !tilts.is_empty() && tilts != self.said {
            self.said.clone_from(&tilts);
            publish(self.ask.site, Update::Tilts(tilts));
        }
    }
}

impl Follow for Live {
    /// A change of tilt needs nothing here: the newest scan at every tilt is fetched.
    fn hear(&mut self, ask: Ask) {
        self.ask = ask;
        self.resting = ask.want == Want::Nothing;
        self.tell |= ask.want == Want::Newest;
    }

    fn recheck(&mut self) {
        (self.tell, self.caught_up) = (true, false);
    }

    fn step(&mut self, bucket: &Bucket, publish: &Publish) -> Result<Option<Duration>> {
        if self.resting {
            return Ok(None);
        }
        let look = now_ms() - LOOK_MS;
        let since = self.newest_ms.map_or(look, |ms| look.max(ms - BESIDE_MS));
        let listed = cuts(bucket, since)?;
        if listed.is_empty() && self.newest_ms.is_none() {
            return Err("no recent data for this site".into());
        }
        let (wanted, skipped) = self.wanted(&listed);
        if let Some(last) = skipped {
            publish(self.ask.site, Update::Skipped(last));
        }
        let (scans, done, came) = self.loader.load(bucket, &wanted);
        self.note_tilts(&scans, publish);
        if !scans.is_empty() {
            publish(self.ask.site, Update::Scans(scans));
        }
        self.newest_ms = done.iter().filter_map(|c| starts(&c.time)).chain(self.newest_ms).max();
        self.held.extend(done.into_iter().map(|c| (c.id(), c.velocity)));
        let oldest = id(&stamp(since)?);
        self.held.retain(|id, _| id.0 >= oldest);
        self.loader.lost.retain(|id, _| id.0 >= oldest);
        came?;
        self.caught_up = true;
        if std::mem::take(&mut self.tell) {
            publish(self.ask.site, Update::Reached);
        }
        Ok(Some(POLL))
    }

    fn caught_up(&self) -> bool {
        self.caught_up
    }

    fn failed(&self) -> Update {
        Update::Offline
    }
}

/// Fetches the last hour at one tilt, newest first, and any part of it again when asked.
pub struct History {
    ask: Ask,
    loader: Loader,
    /// Scans from this one on are wanted.
    from: u64,
    /// Those of them already loaded.
    done: BTreeSet<ScanId>,
    /// Those still to load, the newest last, once they've been looked for.
    left: Option<Vec<Cut>>,
    complete: bool,
    resting: bool,
}

impl History {
    pub fn new(ask: Ask) -> Self {
        Self { ask, loader: Loader::default(), from: 0, done: BTreeSet::new(), left: None, complete: false, resting: ask.want == Want::Nothing }
    }

    /// The past hour's scans from the product whose tilt is nearest the one asked for.
    fn look(&self, bucket: &Bucket) -> Result<Vec<Cut>> {
        let now = now_ms();
        let mut cuts = cuts(bucket, now - HISTORY_SECONDS * 1000 - BESIDE_MS)?;
        let newest: Vec<Cut> = (0..TILTS).flat_map(|n| cuts.iter().rev().filter(move |c| c.number == n).take(NEWEST)).cloned().collect();
        let tilts = parallel(&newest, |cut| Ok(fetch(bucket, &format!("TZ{}", cut.number), &cut.time, REFLECTIVITY)?.map(|r| r.elevation_deg)));
        let mut nearest: Option<(f32, usize)> = None;
        for (cut, tilt) in newest.iter().zip(tilts) {
            let Some(away) = tilt?.map(|tilt| (tilt - self.ask.tilt).abs()) else { continue };
            if nearest.is_none_or(|n| away < n.0) {
                nearest = Some((away, cut.number));
            }
        }
        let hour = id(&stamp(now - HISTORY_SECONDS * 1000)?);
        // Without its velocities a scan this new would replace the live feed's fuller one.
        let settled = |c: &Cut| c.velocity || starts(&c.time).is_some_and(|ms| ms < now - SETTLED_MS);
        cuts.retain(|c| nearest.is_some_and(|n| n.1 == c.number) && c.id().0 >= self.from.max(hour) && settled(c) && !self.done.contains(&c.id()));
        Ok(cuts)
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
                self.done.retain(|done| done.0 < id);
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
            None => self.look(bucket)?,
        };
        if left.is_empty() {
            self.complete = true;
            publish(self.ask.site, Update::HistoryDone(self.ask.tilt));
            return Ok(None);
        }
        let batch = left.split_off(left.len().saturating_sub(TOGETHER));
        let (scans, done, came) = self.loader.load(bucket, &batch);
        if !scans.is_empty() {
            publish(self.ask.site, Update::Past(scans));
        }
        self.done.extend(done.iter().map(Cut::id));
        came?;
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

// ---- a file

/// A radial's middle, in degrees, and its codes.
type Radial = (f32, Vec<u8>);

/// One product's gates, as codes: 0 for no echo, 1 for one that can't be placed, and the rest values.
#[derive(Debug)]
struct Radials {
    ms: i64,
    elevation_deg: f32,
    scale: f32,
    offset: f32,
    gates: usize,
    radials: Vec<Radial>,
}

impl Radials {
    fn read(file: &[u8], code: i16, site: &Site) -> Result<Self> {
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

    /// The radial that covers each row.
    fn rows(&self) -> [Option<&Radial>; ROWS] {
        let mut rows = [None; ROWS];
        for radial in &self.radials {
            rows[radial.0 as usize % ROWS] = Some(radial);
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
    if !whole || !(1..=MOST_GATES).contains(&gates) || !(1..=ROWS as i16).contains(&count) {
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

/// A scan from its files. Past the end of the lowest tilt's reflectivity, the longer look carries on.
fn scan(cut: &Cut, near: &Radials, velocity: Option<&Radials>, long: Option<&Radials>) -> Scan {
    let format = |r: &Radials, gates: usize| Format { rows: ROWS, gates, first_gate_m: GATE_M / 2.0, gate_m: GATE_M, scale: r.scale, offset: r.offset, interval: 0.0 };
    let sweep = |moment, r: &Radials| Sweep::whole(moment, format(r, r.gates), r.elevation_deg, near.ms, r.radials.iter().map(|(at, codes)| (*at, codes.as_slice())));
    let long = long.filter(|l| (l.scale, l.offset) == (near.scale, near.offset) && same_tilt(l.elevation_deg, near.elevation_deg) && l.gates * LONG_GATES > near.gates);
    let reflectivity = match long {
        None => sweep(Moment::Reflectivity, near),
        Some(long) => {
            let gates = long.gates * LONG_GATES;
            let (inner, outer) = (near.rows(), long.rows());
            let joined: Vec<Radial> = inner.iter().zip(&outer).filter_map(|(inner, outer)| {
                let (at, codes) = (*inner)?;
                let mut codes = codes.clone();
                codes.resize(gates, 0);
                if let Some((_, beyond)) = outer {
                    (near.gates..gates).for_each(|gate| codes[gate] = beyond[gate / LONG_GATES]);
                }
                Some((*at, codes))
            }).collect();
            Sweep::whole(Moment::Reflectivity, format(near, gates), near.elevation_deg, near.ms, joined.iter().map(|(at, codes)| (*at, codes.as_slice())))
        }
    };
    let mut sweeps = Sweeps::default();
    sweeps[Moment::Reflectivity as usize] = Some(Arc::new(reflectivity));
    sweeps[Moment::Velocity as usize] = velocity.map(|v| Arc::new(sweep(Moment::Velocity, v)));
    Scan { id: cut.id(), tilt: near.elevation_deg, start_ms: near.ms, sweeps }
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::io::Write;
    use std::sync::Mutex;

    const REAL: [&[u8]; 2] = [include_bytes!("../../assets/example-airport-reflectivity.bin"), include_bytes!("../../assets/example-airport-velocity.bin")];

    fn site() -> &'static Site {
        crate::geo::site("TTPA").unwrap()
    }

    /// A file whose every gate has one code.
    fn file(code: i16, tilt: f32, ms: i64, gates: usize, fill: u8) -> Vec<u8> {
        let mut head = vec![0; HEADER];
        let mut put = |at: usize, bytes: &[u8]| head[at..at + bytes.len()].copy_from_slice(bytes);
        put(0, &code.to_be_bytes());
        put(18, &(-1i16).to_be_bytes());
        put(20, &((site().at.lat() * 1000.0) as i32).to_be_bytes());
        put(24, &((site().at.lon() * 1000.0) as i32).to_be_bytes());
        put(40, &((ms / 86_400_000 + 1) as i16).to_be_bytes());
        put(42, &((ms / 1000 % 86_400) as i32).to_be_bytes());
        put(58, &((tilt * 10.0).round() as i16).to_be_bytes());
        put(60, &(if code == VELOCITY { -635i16 } else { -320 }).to_be_bytes());
        put(62, &5i16.to_be_bytes());
        let mut block = vec![0; 30];
        for (at, value) in [(0, -1), (2, 1), (16, 16), (20, gates as i16), (28, ROWS as i16)] {
            block[at..at + 2].copy_from_slice(&i16::to_be_bytes(value));
        }
        for row in 0..ROWS as i16 {
            [gates as i16, row * 10, 10].iter().for_each(|v| block.extend(v.to_be_bytes()));
            block.extend(vec![fill; gates]);
        }
        let mut packed = bzip2::write::BzEncoder::new(Vec::new(), bzip2::Compression::fast());
        packed.write_all(&block).unwrap();
        head.extend(packed.finish().unwrap());
        let length = head.len() as i32;
        head[8..12].copy_from_slice(&length.to_be_bytes());
        [b"SDUS52 KTBW 261459\r\r\nTZ0TPA\r\r\n".to_vec(), head].concat()
    }

    /// A made-up bucket of TTPA's files, what was asked of it, and what the feed said.
    #[derive(Default)]
    struct Fake {
        files: Mutex<BTreeMap<String, Vec<u8>>>,
        lost: Mutex<BTreeSet<String>>,
        fetched: Mutex<Vec<String>>,
        heard: Arc<Mutex<Vec<Update>>>,
    }

    fn ago(seconds: i64) -> i64 {
        // One moment for the whole test, so that names don't change as it runs.
        static NOW: std::sync::OnceLock<i64> = std::sync::OnceLock::new();
        (NOW.get_or_init(|| now_ms() / 1000) - seconds) * 1000
    }

    impl Fake {
        fn put(&self, product: &str, seconds_ago: i64, tilt: f32) {
            let (code, gates) = match product {
                "TZL" => (LONG_RANGE, 8),
                p if p.starts_with("TV") => (VELOCITY, 6),
                _ => (REFLECTIVITY, 6),
            };
            let ms = ago(seconds_ago);
            self.files.lock().unwrap().insert(key(site(), product, &stamp(ms).unwrap()), file(code, tilt, ms, gates, if code == LONG_RANGE { 90 } else { 80 }));
        }

        /// A scan of both kinds.
        fn scan(&self, number: usize, seconds_ago: i64, tilt: f32) {
            self.put(&format!("TZ{number}"), seconds_ago, tilt);
            self.put(&format!("TV{number}"), seconds_ago, tilt);
        }

        /// Every tilt at once, as in calm weather.
        fn volume(&self, seconds_ago: i64) {
            (0..TILTS).for_each(|n| self.scan(n, seconds_ago, [0.3, 1.0, 2.1][n]));
            self.put("TZL", seconds_ago, 0.3);
        }

        fn get(&self, url: &str) -> Result<Vec<u8>> {
            let files = self.files.lock().unwrap();
            let Some((_, query)) = url.split_once("/?") else {
                let key = url.strip_prefix(BUCKET).unwrap().trim_start_matches('/');
                self.fetched.lock().unwrap().push(key[4..7].into());
                return if self.lost.lock().unwrap().contains(key) { Err("lost".into()) } else { Ok(files[key].clone()) };
            };
            let part = |name: &str| query.split('&').find_map(|p| p.strip_prefix(name)?.strip_prefix('='));
            let (prefix, after) = (part("prefix").unwrap(), part("start-after").unwrap());
            Ok(files.keys().filter(|k| k.starts_with(prefix) && k.as_str() > after).map(|k| format!("<Key>{k}</Key>")).collect::<String>().into())
        }

        fn step(&self, feed: &mut dyn Follow) -> Result<Option<Duration>> {
            let heard = self.heard.clone();
            feed.step(&Bucket { get: &|url| self.get(url), site: site() }, &move |_: &'static Site, update: Update| heard.lock().unwrap().push(update))
        }

        fn heard(&self) -> Vec<Update> {
            std::mem::take(&mut *self.heard.lock().unwrap())
        }

        fn fetched(&self) -> Vec<String> {
            let mut fetched = std::mem::take(&mut *self.fetched.lock().unwrap());
            fetched.sort();
            fetched
        }
    }

    fn ask(want: Want) -> Ask {
        Ask { site: site(), tilt: 0.3, want }
    }

    fn scans(heard: Vec<Update>) -> Vec<Scan> {
        heard.into_iter().flat_map(|u| if let Update::Scans(s) | Update::Past(s) = u { s } else { Vec::new() }).collect()
    }

    fn sweep(scan: &Scan, moment: Moment) -> &Sweep {
        scan.sweeps[moment as usize].as_ref().unwrap()
    }

    #[test]
    fn a_real_scan_reads_as_the_radar_sent_it() {
        let [near, velocity] = [(REAL[0], REFLECTIVITY), (REAL[1], VELOCITY)].map(|(file, code)| Radials::read(file, code, site()).unwrap());
        assert_eq!((near.elevation_deg, near.gates, near.radials.len()), (1.0, 592, ROWS));
        assert_eq!((near.scale, near.offset, velocity.offset), (2.0, 66.0, 129.0));
        assert!(near.rows().iter().all(Option::is_some));
        let cut = Cut { time: "2026_12_26_14_59_11".into(), number: 1, velocity: true, long: None };
        assert!((near.ms - starts(&cut.time).unwrap()).abs() < 60_000);
        let scan = scan(&cut, &near, Some(&velocity), None);
        assert_eq!((scan.id, scan.tilt), ((20261226145911, 1), 1.0));
        for moment in [Moment::Reflectivity, Moment::Velocity] {
            let sweep = sweep(&scan, moment);
            assert!(sweep.complete() && sweep.codes.iter().any(|&c| c > 1));
        }
        assert!(sweep(&scan, Moment::Velocity).folds.is_empty());
    }

    #[test]
    fn damaged_files_are_refused() {
        let whole = REAL[0];
        assert!(Radials::read(whole, VELOCITY, site()).is_err(), "another product");
        assert!(Radials::read(whole, REFLECTIVITY, crate::geo::site("TMCO").unwrap()).is_err(), "another radar");
        for length in [0, 20, 100, 200, whole.len() / 2, whole.len() - 1] {
            assert!(Radials::read(&whole[..length], REFLECTIVITY, site()).is_err(), "{length}");
        }
        for at in (150..whole.len()).step_by(997) {
            let mut file = whole.to_vec();
            file[at] ^= 0x55;
            Radials::read(&file, REFLECTIVITY, site()).ok();
        }
    }

    #[test]
    fn the_longer_look_carries_on_where_the_finer_gates_end() {
        let read = |code, gates, fill| Radials::read(&file(code, 0.3, ago(0), gates, fill), code, site()).unwrap();
        let (near, long) = (read(REFLECTIVITY, 6, 80), read(LONG_RANGE, 8, 90));
        let cut = Cut { time: stamp(ago(0)).unwrap(), number: 0, velocity: false, long: None };
        let joined = scan(&cut, &near, None, Some(&long));
        let sweep = sweep(&joined, Moment::Reflectivity);
        assert_eq!(sweep.format.gates, 16);
        for row in sweep.codes.chunks(16) {
            assert_eq!(row, [[80; 6].as_slice(), &[90; 10]].concat());
        }
        assert!(joined.sweeps[Moment::Velocity as usize].is_none());
    }

    #[test]
    fn joining_shows_the_newest_of_every_tilt_and_then_only_what_is_new() {
        let bucket = Fake::default();
        (0..5).for_each(|n| bucket.volume(100 + n * 360));
        let mut live = Live::new(ask(Want::All));
        assert_eq!(bucket.step(&mut live).unwrap(), Some(POLL));
        let heard = bucket.heard();
        assert!(matches!(&heard[0], Update::Tilts(t) if *t == [0.3, 1.0, 2.1]));
        assert!(matches!(heard.last(), Some(Update::Reached)));
        let first = scans(heard);
        assert_eq!(first.len(), TILTS * NEWEST);
        assert!(first.iter().filter(|s| s.id.1 == 0).all(|s| sweep(s, Moment::Reflectivity).format.gates == 16));
        bucket.fetched();

        bucket.step(&mut live).unwrap();
        assert!(bucket.fetched().is_empty() && bucket.heard().is_empty());
        // A storm: the lowest tilt again, before the next longer look.
        bucket.scan(0, 40, 0.3);
        bucket.step(&mut live).unwrap();
        let new = scans(bucket.heard());
        assert_eq!((new.len(), sweep(&new[0], Moment::Reflectivity).format.gates), (1, 16));
        assert_eq!(bucket.fetched(), ["TV0", "TZ0"], "the longer look is at hand");
    }

    #[test]
    fn velocities_that_come_late_are_added() {
        let bucket = Fake::default();
        bucket.volume(400);
        bucket.put("TZ0", 40, 0.3);
        let mut live = Live::new(ask(Want::All));
        bucket.step(&mut live).unwrap();
        let at = |scans: Vec<Scan>| scans.into_iter().find(|s| s.start_ms == ago(40)).unwrap();
        assert!(at(scans(bucket.heard())).sweeps[Moment::Velocity as usize].is_none());
        bucket.put("TV0", 40, 0.3);
        bucket.step(&mut live).unwrap();
        assert!(at(scans(bucket.heard())).sweeps[Moment::Velocity as usize].is_some());
        bucket.fetched();
        bucket.step(&mut live).unwrap();
        assert!(bucket.fetched().is_empty());
    }

    #[test]
    fn after_a_gap_the_feed_goes_to_the_newest_and_says_what_it_passed_over() {
        let bucket = Fake::default();
        bucket.volume(3600);
        let mut live = Live::new(ask(Want::All));
        bucket.step(&mut live).unwrap();
        bucket.heard();
        (0..9).for_each(|n| bucket.volume(100 + n * 360));
        live.recheck();
        bucket.step(&mut live).unwrap();
        let heard = bucket.heard();
        assert!(heard.iter().any(|u| matches!(u, Update::Skipped(last) if *last == id(&stamp(ago(3600)).unwrap()))));
        assert_eq!(scans(heard).len(), TILTS * NEWEST);
    }

    #[test]
    fn a_lost_file_is_asked_for_again_but_not_for_ever() {
        let bucket = Fake::default();
        bucket.volume(100);
        bucket.lost.lock().unwrap().insert(key(site(), "TV1", &stamp(ago(100)).unwrap()));
        let mut live = Live::new(ask(Want::All));
        let failures = (0..6).filter(|_| bucket.step(&mut live).is_err()).count();
        assert_eq!(failures, TRIES as usize - 1);
        assert_eq!(bucket.fetched().iter().filter(|k| *k == "TV1").count(), TRIES as usize);
        assert!(scans(bucket.heard()).iter().any(|s| s.id.1 == 0), "the others came");
    }

    #[test]
    fn a_silent_radar_says_so() {
        assert!(Fake::default().step(&mut Live::new(ask(Want::All))).is_err());
    }

    #[test]
    fn the_past_hour_is_one_tilts_and_newest_first() {
        let bucket = Fake::default();
        (0..12).for_each(|n| bucket.volume(100 + n * 360));
        // Its velocities are still to come: the live feed's to show.
        bucket.put("TZ0", 20, 0.3);
        let mut past = History::new(ask(Want::All));
        while bucket.step(&mut past).unwrap().is_some() {}
        let heard = bucket.heard();
        assert!(matches!(heard.last(), Some(Update::HistoryDone(_))));
        let batches: Vec<i64> = heard.iter().filter_map(|u| if let Update::Past(s) = u { s.iter().map(|s| s.start_ms).max() } else { None }).collect();
        assert!(batches.len() > 1 && batches.is_sorted_by(|a, b| a > b));
        let scans = scans(heard);
        assert_eq!(scans.len(), 10);
        assert!(scans.iter().all(|s| s.id.1 == 0 && s.sweeps[Moment::Velocity as usize].is_some()));

        past.hear(ask(Want::Since(id(&stamp(ago(820)).unwrap()))));
        while bucket.step(&mut past).unwrap().is_some() {}
        assert_eq!(super::tests::scans(bucket.heard()).len(), 3);
    }

    /// Needs the network: `cargo test every_airport -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn every_airport_answers() {
        let sites: Vec<&'static Site> = crate::geo::SITES.iter().filter(|s| s.is_airport()).collect();
        let look = |site: &&'static Site| {
            let client = crate::net::Client::new();
            let heard: Mutex<Vec<Update>> = Mutex::default();
            let heard = Arc::new(heard);
            let sink = heard.clone();
            let publish = move |_: &'static Site, update: Update| sink.lock().unwrap().push(update);
            let bucket = Bucket { get: &|url| client.bytes(url), site };
            let begun = std::time::Instant::now();
            let came = Live::new(Ask { site, tilt: 0.5, want: Want::All }).step(&bucket, &publish);
            let took = begun.elapsed().as_secs_f32();
            let heard = std::mem::take(&mut *heard.lock().unwrap());
            let tilts = heard.iter().find_map(|u| if let Update::Tilts(t) = u { Some(t.clone()) } else { None });
            let scans = scans(heard);
            let whole = scans.iter().filter(|s| s.sweeps[..2].iter().all(|s| s.as_ref().is_some_and(|s| s.complete()))).count();
            let far = scans.iter().filter(|s| sweep(s, Moment::Reflectivity).format.gates > 592).count();
            let newest = scans.iter().map(|s| (now_ms() - s.start_ms) / 60_000).min();
            Ok(format!("{} tilts {tilts:?}, {} scans, {whole} whole, {far} with the longer look, newest {newest:?} min, {took:.1} s, {:?}", site.id, scans.len(), came.map(|_| ()).map_err(|e| e.to_string())))
        };
        parallel(&sites, look).into_iter().for_each(|line: Result<String>| println!("{}", line.unwrap()));
    }
}
