//! Fetches the pictures a view needs: from the satellites' own files, or nowCOAST while those can't be had.

use std::cmp::Reverse;
use std::collections::{BTreeSet, HashMap};
use std::error::Error;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use rune::AppHandle;

use super::goes::{self, Bird, Entry, Squares, StormBox, Window};
use super::nowcoast::{self, Feed};
use super::{Drift, EARLIER_MS, LATER_MS, Layer, MOST, Origin, Picture, Plan, Sheet, drift, fits};
use crate::feed::parallel;
use crate::net::Result;
use crate::recovery::{Connection, Woke, now_ms};
use crate::{State, threads};

const HOUR_MS: i64 = 3_600_000;
const POLL: Duration = Duration::from_secs(60);
const WORKERS: usize = 3;
/// Pictures in a row that can't be had before waiting a while.
const MOST_BAD: usize = 3;
/// How long nowCOAST stands in before the satellites' files are tried again.
const STAND_IN: Duration = Duration::from_secs(5 * 60);
/// Both satellites scan the lower 48 states at once, and their files come seconds apart. One whose
/// newest is older than this has stopped, and isn't waited for.
const TOGETHER_MS: i64 = 4 * 60_000;
const STOPPED_MS: i64 = 12 * 60_000;
/// How often to ask where the satellites' boxes are. They stay put for hours.
const BOXES_EVERY: Duration = Duration::from_secs(5 * 60);

/// What the feed should fetch.
#[derive(Clone, Debug, PartialEq)]
pub struct Want {
    pub plan: Plan,
    /// The scans that need clouds, oldest first. With none, the newest picture will do.
    pub times: Vec<i64>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Ask {
    Show(Want),
    /// Keep the pictures, but fetch no more.
    Paused,
    #[default]
    Off,
    /// Time or the network was lost: try now, on new connections.
    Again,
}

pub enum Update {
    /// Every picture held, and what was asked for if that's all there is of it.
    Pictures(Vec<Arc<Picture>>, Option<Want>),
    /// How the clouds moved between each two that follow each other.
    Drifts(Vec<Arc<Drift>>),
    /// Where the satellites' boxes are.
    Boxes(Vec<StormBox>),
    Offline,
}

pub fn start(app: &AppHandle<State>) {
    let told = Arc::new(AtomicU64::new(0));
    let heard = app.clone();
    let publish = move |update| heard.update(move |s, _| s.hear_satellite(update));
    let showing = Arc::new(AtomicI64::new(i64::MAX));
    let shared = (told.clone(), showing.clone());
    let feed = threads::listen("satellite", move |asks| Fetching::new(shared.0, shared.1).run(&asks, publish));
    app.update(move |s, _| {
        feed.send(s.satellite.asked.clone()).ok();
        (s.satellite.feed, s.satellite.told, s.satellite.showing) = (Some(feed), told, showing);
    });
}

/// Fetches the pictures it's asked for, a few at a time, and has what it keeps between requests.
struct Fetching {
    connection: Connection,
    ask: Ask,
    told: Arc<AtomicU64>,
    showing: Arc<AtomicI64>,
    /// An hour's files, by where they were listed.
    hours: HashMap<String, Hour>,
    /// The times nowCOAST has of each of its pictures, and when it said so.
    listed: HashMap<Feed, (Instant, Vec<i64>)>,
    squares: Squares,
    /// When it last looked for the satellites' boxes.
    looked: Option<Instant>,
    /// In the order they came.
    held: Vec<Arc<Picture>>,
    /// The times of those last asked for, newest first.
    needed: Vec<i64>,
    drifts: Vec<Arc<Drift>>,
    /// Pictures that couldn't be had. They're tried again with the next listing.
    bad: Vec<(Origin, i64)>,
    /// When the satellites' files last couldn't be had.
    lost: Option<Instant>,
}

/// The files one hour had when they were listed.
struct Hour {
    at: Instant,
    /// It has all it will ever have.
    is_over: bool,
    files: Vec<Entry>,
}

/// The pictures that could be fetched.
enum Listed {
    /// The largest window first.
    Files(Vec<Part>),
    /// Each of nowCOAST's that go together.
    NowCoast(Vec<Vec<i64>>),
}

/// A window, and the files of each of its sources. If it starts rough, those of its coarse sources too.
struct Part {
    window: Window,
    files: Vec<Vec<Entry>>,
    rough: Vec<Vec<Entry>>,
}

/// The pictures to fetch next.
struct Batch {
    origin: Origin,
    times: Vec<i64>,
    rough: bool,
    /// Once these are here, there's nothing left to fetch.
    is_last: bool,
}

impl Fetching {
    fn new(told: Arc<AtomicU64>, showing: Arc<AtomicI64>) -> Self {
        Self {
            connection: Connection::patient(),
            ask: Ask::Off,
            told,
            showing,
            hours: HashMap::new(),
            listed: HashMap::new(),
            squares: Squares::default(),
            looked: None,
            held: Vec::new(),
            needed: Vec::new(),
            drifts: Vec::new(),
            bad: Vec::new(),
            lost: None,
        }
    }

    fn run(mut self, asks: &Receiver<Ask>, publish: impl Fn(Update)) {
        loop {
            let pause = self.step(&publish);
            match self.connection.wait(asks, pause) {
                Woke::Asked(asked) => asked.into_iter().for_each(|ask| self.hear(ask)),
                Woke::Slept => self.look_again(),
                Woke::Due => {}
                Woke::Quit => return,
            }
            if self.ask == Ask::Off {
                self.let_go();
            }
        }
    }

    /// Fetches the next few pictures if any are wanted, and says how long to wait before the next step.
    fn step(&mut self, publish: &impl Fn(Update)) -> Duration {
        let Ask::Show(want) = self.ask.clone() else { return POLL };
        match self.fetch(&want) {
            Ok(done) => {
                self.connection.worked();
                self.hand_over(&want, done, publish)
            }
            // The box may have moved on. The satellite's usual pictures are still there.
            Err(error) if want.plan.is_of_a_storm() => {
                eprintln!("satellite box: {error}");
                self.looked = Some(Instant::now());
                publish(Update::Boxes(Vec::new()));
                POLL
            }
            Err(error) => {
                eprintln!("satellite: {error}");
                publish(Update::Offline);
                self.connection.failed()
            }
        }
    }

    /// Publishes what's held, and what can be told from it.
    fn hand_over(&mut self, want: &Want, done: bool, publish: &impl Fn(Update)) -> Duration {
        publish(Update::Pictures(self.held.clone(), done.then(|| want.clone())));
        if self.find_drifts(&want.plan) {
            publish(Update::Drifts(self.drifts.clone()));
        }
        if !done {
            return Duration::ZERO;
        }
        if let Some(boxes) = self.look_for_boxes(want) {
            publish(Update::Boxes(boxes));
        }
        POLL
    }

    fn hear(&mut self, ask: Ask) {
        if ask == Ask::Again {
            self.connection.reconnect();
            self.look_again();
        } else {
            self.ask = ask;
        }
    }

    /// Lists everything that may have changed afresh, and tries the satellites' files first.
    fn look_again(&mut self) {
        self.lost = None;
        self.forget_lists();
    }

    /// Has everything that may have changed listed again.
    fn forget_lists(&mut self) {
        self.listed.clear();
        self.hours.retain(|_, hour| hour.is_over);
    }

    /// Drops the pictures, now that the layer is off.
    fn let_go(&mut self) {
        (self.held, self.drifts) = (Vec::new(), Vec::new());
        self.squares.clear();
        self.looked = None;
    }

    /// Finds where the satellites' boxes are now, if it's time to and one picture is on show.
    fn look_for_boxes(&mut self, want: &Want) -> Option<Vec<StormBox>> {
        if want.times.len() > 1 || self.looked.is_some_and(|at| at.elapsed() < BOXES_EVERY) {
            return None;
        }
        self.looked = Some(Instant::now());
        let birds: Vec<Bird> = Bird::ALL.into_iter().filter(|b| want.plan.windows.iter().any(|w| w.bird == *b)).collect();
        // Without them there are still the usual pictures.
        Some(goes::storm_boxes(&self.connection.client, &birds, now_ms()).unwrap_or_else(|error| {
            eprintln!("satellite boxes: {error}");
            Vec::new()
        }))
    }

    /// Works out how the clouds moved between pictures that follow each other, once for each two, and says whether there was
    /// anything new. Those with one still to come between them wait for it.
    fn find_drifts(&mut self, plan: &Plan) -> bool {
        let told = self.told.load(Ordering::Relaxed);
        let held = &self.held;
        self.drifts.retain(|d| held.iter().any(|a| held.iter().any(|b| d.joins(a, b))));
        let mut found = false;
        for pair in self.needed.windows(2) {
            let picture = |ms: i64| held.iter().find(|p| p.ms == ms && p.plan == *plan);
            let (Some(from), Some(to)) = (picture(pair[1]), picture(pair[0])) else { continue };
            let rough = from.rough || to.rough;
            if to.ms - from.ms > drift::MOST_GAP_MS || self.drifts.iter().any(|d| d.joins(from, to) && (rough || !d.rough)) {
                continue;
            }
            if self.told.load(Ordering::Relaxed) != told {
                break;
            }
            if let Some(drift) = Drift::between(from, to) {
                self.drifts.retain(|d| !d.joins(from, to));
                self.drifts.push(Arc::new(drift));
                found = true;
            }
        }
        found
    }

    /// Fetches the next few pictures wanted, and says whether that's all of them. Until it is, those
    /// of the ground last on show stay to stand in.
    fn fetch(&mut self, want: &Want) -> Result<bool> {
        let resting = self.lost.is_some_and(|at| at.elapsed() < STAND_IN);
        if !want.plan.windows.is_empty() && !(resting && want.plan.frame.is_some()) {
            match self.fetch_from(Origin::Files, want) {
                Ok(done) => {
                    self.lost = None;
                    return Ok(done);
                }
                Err(error) if want.plan.frame.is_none() || want.plan.is_of_a_storm() => return Err(error),
                Err(error) => {
                    eprintln!("satellite files: {error}");
                    self.lost = Some(Instant::now());
                }
            }
        }
        let done = self.fetch_from(Origin::NowCoast, want);
        if done.is_err() {
            self.lost = None;
        }
        done
    }

    fn fetch_from(&mut self, origin: Origin, want: &Want) -> Result<bool> {
        let told = self.told.load(Ordering::Relaxed);
        let listed = self.list(origin, want)?;
        self.needed = self.choose(&listed, origin, want)?;
        tidy(&mut self.held, &want.plan, &self.needed);
        let batch = self.next_batch(origin, &want.plan);
        let wanted = || self.told.load(Ordering::Relaxed) == told;
        let pictures = self.pictures(&listed, &want.plan, &batch, &wanted);
        match self.keep(&batch, &want.plan, pictures) {
            Ok(true) => {}
            Ok(false) => return Ok(false),
            Err(error) => return self.go_on_without(origin, want, error),
        }
        if self.has_none(origin, &want.plan) && self.count_bad(origin) > 0 {
            return Err("no picture from around this time could be had".into());
        }
        if batch.is_last {
            self.keep_only(origin, &want.plan);
        }
        Ok(batch.is_last)
    }

    /// The times of the listed pictures that are needed, or an error if nowCOAST may have better.
    fn choose(&self, listed: &Listed, origin: Origin, want: &Want) -> Result<Vec<i64>> {
        // Where one can't be had, the next nearest does.
        let good: Vec<i64> = listed.times().into_iter().filter(|&ms| !self.bad.contains(&(origin, ms))).collect();
        let most = if origin == Origin::Files { want.plan.most(&want.times) } else { MOST };
        let needed = needed(&want.times, &good, most);
        if (needed.is_empty() || has_stalled(want, &needed, now_ms())) && origin == Origin::Files && want.plan.frame.is_some() {
            return Err("none from around this time".into());
        }
        Ok(needed)
    }

    fn next_batch(&self, origin: Origin, plan: &Plan) -> Batch {
        let missing: Vec<i64> = self.needed.iter().copied().filter(|&ms| self.picture_at(ms, origin, plan).is_none_or(|p| p.rough)).collect();
        // Every picture shows coarse before any is sharpened, unless there's one to stand in.
        let bare: Vec<i64> = if origin == Origin::Files && plan.starts_rough(self.needed.len()) {
            missing.iter().copied().filter(|&ms| self.picture_at(ms, origin, plan).is_none() && !self.has_stand_in(ms, origin, plan)).collect()
        } else {
            Vec::new()
        };
        let rough = !bare.is_empty();
        let mut times = if rough { bare } else { missing };
        let showing = self.showing.load(Ordering::Relaxed);
        times.sort_by_key(|ms| ms.abs_diff(showing));
        // The first goes alone, so that it shows at once. The files' squares come a few at a time.
        let alone = origin == Origin::Files || times.len() == self.needed.len();
        let most = if alone { 1 } else { WORKERS };
        let is_last = !rough && times.len() <= most;
        times.truncate(most);
        Batch { origin, times, rough, is_last }
    }

    fn picture_at(&self, ms: i64, origin: Origin, plan: &Plan) -> Option<&Arc<Picture>> {
        self.held.iter().find(|p| p.ms == ms && p.origin == origin && p.plan == *plan)
    }

    /// Whether a picture made for another view has all the ground of this one, from about the same time.
    fn has_stand_in(&self, ms: i64, origin: Origin, plan: &Plan) -> bool {
        let is_like = |p: &Picture| p.plan.kind == plan.kind && p.origin == origin && (p.ms - ms).abs() < 60_000;
        let covers = |p: &Picture| plan.windows.iter().all(|w| p.plan.windows.iter().any(|h| h.covers(*w)));
        self.held.iter().any(|p| is_like(p) && covers(p))
    }

    fn has_none(&self, origin: Origin, plan: &Plan) -> bool {
        !self.held.iter().any(|p| p.plan == *plan && p.origin == origin)
    }

    fn count_bad(&self, origin: Origin) -> usize {
        self.bad.iter().filter(|b| b.0 == origin).count()
    }

    /// Adds pictures that came to those held. Says whether they were wanted to the end, or what went wrong with the last that
    /// couldn't be had.
    fn keep(&mut self, batch: &Batch, plan: &Plan, pictures: Vec<Result<Option<Picture>>>) -> Result<bool> {
        let mut outcome = Ok(true);
        for (&ms, picture) in batch.times.iter().zip(pictures) {
            match picture {
                Ok(Some(picture)) => {
                    // In place of the rough one.
                    self.held.retain(|p| (p.ms, p.origin, &p.plan) != (ms, batch.origin, plan));
                    self.held.push(Arc::new(picture));
                }
                Ok(None) => return Ok(false),
                Err(error) => {
                    eprintln!("satellite picture: {error}");
                    self.bad.push((batch.origin, ms));
                    outcome = Err(error);
                }
            }
        }
        outcome
    }

    /// Goes on to other pictures after one that couldn't be had, unless too many couldn't.
    fn go_on_without(&mut self, origin: Origin, want: &Want, error: Box<dyn Error + Send + Sync>) -> Result<bool> {
        if want.plan.is_of_a_storm() {
            return Err(error);
        }
        let is_hopeless = self.has_none(origin, &want.plan) && self.count_bad(origin) >= MOST_BAD;
        // Is the network still there?
        self.forget_lists();
        let bad = std::mem::take(&mut self.bad);
        self.list(origin, want)?;
        self.bad = bad;
        if is_hopeless { Err(error) } else { Ok(false) }
    }

    /// Lets go of what stood in for a plan's pictures, now that they're all here.
    fn keep_only(&mut self, origin: Origin, plan: &Plan) {
        // A loop that keeps to the states is left for the whole disk again, which is too much to fetch twice.
        let live = self.held.iter().filter(|p| plan.stands_in_for(&p.plan)).max_by_key(|p| p.ms).cloned();
        self.held.retain(|p| p.plan == *plan && p.origin == origin || live.as_ref().is_some_and(|live| Arc::ptr_eq(p, live)));
    }

    fn list(&mut self, origin: Origin, want: &Want) -> Result<Listed> {
        match origin {
            Origin::Files => self.list_files(want).map(Listed::Files),
            Origin::NowCoast => self.list_nowcoast(want).map(Listed::NowCoast),
        }
    }

    fn list_nowcoast(&mut self, want: &Want) -> Result<Vec<Vec<i64>>> {
        let mut all = Vec::new();
        for &feed in nowcoast::feeds(want.plan.kind) {
            if self.listed.get(&feed).is_none_or(|(at, _)| at.elapsed() >= POLL) {
                let times = nowcoast::list(&self.connection.client, feed)?;
                self.listed.insert(feed, (Instant::now(), times));
                self.bad.retain(|b| b.0 != Origin::NowCoast);
            }
            all.push(self.listed[&feed].1.clone());
        }
        Ok(all)
    }

    fn list_files(&mut self, want: &Want) -> Result<Vec<Part>> {
        let now = now_ms();
        let first = want.times.first().map_or(now, |&ms| ms.min(now)) - EARLIER_MS;
        let last = want.times.last().map_or(now, |&ms| (ms + LATER_MS).min(now));
        // Where each source's hours are listed.
        let listings = |window: Window, grain: usize| {
            let of = |source| hours(first, last).map(|hour| Ok((hour, goes::listing(window, source, hour)?))).collect();
            goes::sources(want.plan.kind, grain).into_iter().map(of).collect::<Result<Vec<Vec<_>>>>()
        };
        let mut windows = want.plan.windows.clone();
        windows.sort_by_key(|w| Reverse(w.cols * w.rows));
        let rough = want.plan.starts_rough(want.times.len());
        let mut parts = Vec::new();
        for window in windows {
            parts.push((window, listings(window, window.grain)?, if rough { listings(window, goes::COARSE)? } else { Vec::new() }));
        }
        self.refresh(parts.iter().flat_map(|(_, files, rough)| files.iter().chain(rough)).flatten())?;
        let files_of =
            |listings: &Vec<(i64, String)>| listings.iter().filter_map(|(_, url)| self.hours.get(url)).flat_map(|h| h.files.iter().cloned()).collect();
        let read = |sources: Vec<Vec<_>>| sources.iter().map(files_of).collect();
        Ok(parts.into_iter().map(|(window, files, rough)| Part { window, files: read(files), rough: read(rough) }).collect())
    }

    /// Lists the files of some hours again, where there may be new ones.
    fn refresh<'a>(&mut self, hours: impl Iterator<Item = &'a (i64, String)>) -> Result<()> {
        /// An hour's last file may take this long to come.
        const LATE_MS: i64 = 20 * 60_000;
        const MOST_KEPT: usize = 128;
        const AT_ONCE: usize = 6;
        let is_stale = |url: &String| self.hours.get(url).is_none_or(|hour| !hour.is_over && hour.at.elapsed() >= POLL);
        // A window's sources can share a file.
        let stale: BTreeSet<_> = hours.filter(|(_, url)| is_stale(url)).collect();
        if stale.is_empty() {
            return Ok(());
        }
        if self.hours.len() + stale.len() > MOST_KEPT {
            self.hours.retain(|_, hour| !hour.is_over);
        }
        let stale: Vec<_> = stale.into_iter().collect();
        for some in stale.chunks(AT_ONCE) {
            let lists = parallel(some, |(_, url)| goes::list(&self.connection.client, url));
            for ((hour, url), files) in some.iter().zip(lists) {
                let is_over = now_ms() > hour + HOUR_MS + LATE_MS;
                self.hours.insert(url.clone(), Hour { at: Instant::now(), is_over, files: files? });
            }
        }
        self.bad.retain(|b| b.0 != Origin::Files);
        Ok(())
    }

    /// Fetches a batch: a picture for each time, or `None` for one that stopped being wanted.
    fn pictures(&self, listed: &Listed, plan: &Plan, batch: &Batch, wanted: &(impl Fn() -> bool + Sync)) -> Vec<Result<Option<Picture>>> {
        let picture = |ms: i64| self.picture(listed, plan, ms, batch.rough, wanted);
        match batch.times[..] {
            [ms] => vec![picture(ms)],
            _ => parallel(&batch.times, |&ms| picture(ms)),
        }
    }

    fn picture(&self, listed: &Listed, plan: &Plan, ms: i64, rough: bool, wanted: &(impl Fn() -> bool + Sync)) -> Result<Option<Picture>> {
        let (origin, sheets) = match listed {
            Listed::Files(parts) => (Origin::Files, self.sheets_from_files(parts, plan, ms, rough, wanted)?),
            Listed::NowCoast(times) => (Origin::NowCoast, Some(self.sheets_from_nowcoast(times, plan, ms)?)),
        };
        Ok(sheets.map(|sheets| Picture { ms, plan: plan.clone(), origin, rough, sheets }))
    }

    fn sheets_from_files(&self, parts: &[Part], plan: &Plan, ms: i64, rough: bool, wanted: &(impl Fn() -> bool + Sync)) -> Result<Option<Vec<Sheet>>> {
        let mut sheets = Vec::new();
        for window in &plan.windows {
            let Some(scan) = parts.iter().find(|p| p.window == *window).and_then(|p| p.scan(ms, rough)) else { continue };
            let window = if rough { window.at_grain(goes::COARSE) } else { *window };
            let Some(more) = goes::fetch(&self.connection.client, &scan, window, plan.kind, &self.squares, wanted)? else { return Ok(None) };
            sheets.extend(more);
        }
        Ok(Some(sheets))
    }

    fn sheets_from_nowcoast(&self, times: &[Vec<i64>], plan: &Plan, ms: i64) -> Result<Vec<Sheet>> {
        let frame = plan.frame.ok_or("nowCOAST doesn't cover this")?;
        let mut sheets = Vec::new();
        for (&feed, times) in nowcoast::feeds(plan.kind).iter().zip(times) {
            // Those that go together are taken a few minutes apart at most.
            let near = times.iter().copied().min_by_key(|t| (t - ms).abs()).filter(|t| (t - ms).abs() <= LATER_MS);
            // What the picture mostly shows comes first, and then infrared to go with that.
            let layer = if sheets.is_empty() { Layer::Main } else { Layer::Tops };
            sheets.push(nowcoast::fetch(&self.connection.client, frame, feed, near.ok_or("a part of the picture is missing")?, layer)?);
        }
        Ok(sheets)
    }
}

impl Listed {
    /// When the pictures were taken, oldest first. One that another satellite's part is still to come
    /// for isn't there yet.
    fn times(&self) -> Vec<i64> {
        match self {
            Listed::NowCoast(times) => {
                let Some((first, others)) = times.split_first() else { return Vec::new() };
                let near = |ms: i64| others.iter().all(|times| times.iter().any(|t| (t - ms).abs() <= LATER_MS));
                first.iter().copied().filter(|&ms| near(ms)).collect()
            }
            Listed::Files(parts) => {
                let Some((part, others)) = parts.split_first() else { return Vec::new() };
                let has_all = |ms: &i64| part.is_whole(*ms) && others.iter().all(|p| p.is_whole(*ms) || p.has_stopped(*ms));
                part.files[0].iter().map(|e| e.ms(part.window)).filter(has_all).collect()
            }
        }
    }
}

impl Part {
    /// The files from the scan at a time, one for each source, if they've all come.
    fn scan(&self, ms: i64, rough: bool) -> Option<Vec<&Entry>> {
        let first = nearest(self.window, self.files.first()?, ms)?;
        if rough { &self.rough } else { &self.files }.iter().map(|files| goes::alongside(files, first)).collect()
    }

    fn is_whole(&self, ms: i64) -> bool {
        self.scan(ms, false).is_some() && self.scan(ms, true).is_some()
    }

    /// Its satellite had sent nothing for a while by a time.
    fn has_stopped(&self, ms: i64) -> bool {
        self.files[0].last().is_none_or(|newest| newest.ms(self.window) < ms - STOPPED_MS)
    }
}

/// When each hour began that files from one time to another may be listed under.
fn hours(first_ms: i64, last_ms: i64) -> impl Iterator<Item = i64> {
    const MOST_HOURS: i64 = 4;
    let last = last_ms.div_euclid(HOUR_MS);
    (first_ms.div_euclid(HOUR_MS).max(last - MOST_HOURS + 1)..=last).map(|hour| hour * HOUR_MS)
}

/// A window's file from the scan at a time.
fn nearest(window: Window, files: &[Entry], ms: i64) -> Option<&Entry> {
    files.iter().min_by_key(|e| (e.ms(window) - ms).abs()).filter(|e| (e.ms(window) - ms).abs() < TOGETHER_MS)
}

/// The newest picture is wanted, and it's so old that there may be a later one elsewhere.
fn has_stalled(want: &Want, needed: &[i64], now_ms: i64) -> bool {
    // The whole disk's can be past 20 minutes old when the next comes.
    const STALLED_MS: i64 = 30 * 60_000;
    want.times.is_empty() && needed.first().is_some_and(|ms| now_ms - ms > STALLED_MS)
}

/// Lets go of pictures that aren't needed once there are more than an hour's, and of any made for
/// another view but the last before this, so that a view that keeps moving can't pile them up.
fn tidy(held: &mut Vec<Arc<Picture>>, plan: &Plan, needed: &[i64]) {
    let last = held.iter().rev().map(|p| &p.plan).find(|p| *p != plan).cloned();
    held.retain(|p| p.plan == *plan || Some(&p.plan) == last.as_ref());
    let mut spare = held.iter().filter(|p| p.plan == *plan).count().saturating_sub(MOST);
    held.retain(|p| {
        let drop = spare > 0 && p.plan == *plan && !needed.contains(&p.ms);
        spare -= drop as usize;
        !drop
    });
}

/// The listed pictures that some scans need, newest first. If that's more than `most`, only the first of every
/// few minutes counts, and the newest: no more minutes than it takes. They go by the clock, so that the next
/// scan needs no others.
pub(super) fn needed(scans: &[i64], listed: &[i64], most: usize) -> Vec<i64> {
    /// A box is scanned every minute, the states every five and the whole disk every ten.
    const STEPS: [i64; 7] = [2, 3, 4, 5, 10, 15, 20];
    let from = |listed: &[i64]| {
        let nearest = |ms: &i64| listed.iter().copied().filter(|&p| fits(p, *ms)).min_by_key(|p| (p - ms).abs());
        let mut needed: Vec<i64> = if scans.is_empty() { listed.last().copied().into_iter().collect() } else { scans.iter().filter_map(nearest).collect() };
        needed.sort_unstable_by(|a, b| b.cmp(a));
        needed.dedup();
        needed
    };
    let mut needed = from(listed);
    for minutes in STEPS {
        if needed.len() <= most {
            break;
        }
        let part = |ms: i64| ms.div_euclid(minutes * 60_000);
        let first = |i: usize| i + 1 == listed.len() || i == 0 || part(listed[i]) != part(listed[i - 1]);
        needed = from(&(0..listed.len()).filter(|&i| first(i)).map(|i| listed[i]).collect::<Vec<_>>());
    }
    needed.truncate(MOST);
    needed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::satellite::goes::Sector;
    use crate::satellite::tests::{MINUTE, filled, over, plan};

    #[test]
    fn a_loop_needs_each_picture_once_and_none_for_scans_without_one() {
        let listed = [0, 5, 10, 15, 20].map(|m| m * MINUTE);
        assert_eq!(needed(&[4, 6, 11, 28, 90].map(|m| m * MINUTE), &listed, MOST), [20, 10, 5].map(|m| m * MINUTE));
        assert_eq!(needed(&[], &listed, MOST), [20 * MINUTE], "with no scan the newest will do");
        assert!(needed(&[MINUTE], &[], MOST).is_empty());
        let (many, scans): (Vec<i64>, Vec<i64>) = ((0..500).map(|m| m * MINUTE).collect(), (0..500).map(|m| m * MINUTE).collect());
        assert_eq!(needed(&scans, &many, MOST).len(), MOST);
        // An hour that's too much is thinned out, and the next scan asks for only one more.
        let hour = |from: i64| (from..from + 13).map(|i| i * 5 * MINUTE).collect::<Vec<_>>();
        let all: Vec<i64> = (0..30).map(|i| i * 5 * MINUTE).collect();
        let [few, next] = [2, 3].map(|from| needed(&hour(from), &all[..from as usize + 13], 8));
        assert!(few.len() <= 8 && few[0] == 14 * 5 * MINUTE && next.iter().filter(|ms| !few.contains(ms)).count() == 1, "{few:?} {next:?}");
        assert!(hour(2).iter().all(|&ms| few.iter().any(|&p| fits(p, ms))), "every scan still has one");
        assert!(needed(&hour(2), &all, 5).len() <= 5);
    }

    #[test]
    fn the_backup_is_tried_once_the_newest_file_is_old() {
        let newest = Want { plan: plan(over(35.3, -97.3, 16.0)), times: Vec::new() };
        assert!(!has_stalled(&newest, &[10 * MINUTE], 35 * MINUTE) && has_stalled(&newest, &[10 * MINUTE], 41 * MINUTE));
        assert!(!has_stalled(&Want { times: vec![10 * MINUTE], ..newest }, &[10 * MINUTE], 90 * MINUTE), "the past is meant to be old");
    }

    #[test]
    fn a_box_scanned_every_minute_gives_a_loop_no_more_than_its_scans_need() {
        let minutes: Vec<i64> = (0..=60).map(|m| m * MINUTE).collect();
        let every = |step: usize| minutes.iter().copied().step_by(step).collect::<Vec<_>>();
        assert_eq!(needed(&every(6), &minutes, MOST).len(), 11, "one for each scan");
        // A radar that scans every two minutes has more than an hour may take. They thin out evenly, back to the start.
        let few = needed(&every(2), &minutes, MOST);
        assert!(few.len() <= MOST && few[0] == 60 * MINUTE && *few.last().unwrap() == 0, "{few:?}");
        assert!(few.windows(2).all(|w| w[0] - w[1] <= 4 * MINUTE), "{few:?}");
    }

    #[test]
    fn only_the_view_before_this_one_is_kept_while_another_loads() {
        let plans = [-97.0, -90.0, -84.0].map(|lon| plan(over(35.3, lon, 16.0)));
        let mut held: Vec<_> = plans.iter().flat_map(|p| (0..3).map(|m| filled(m, p, 9))).collect();
        let next = plan(over(40.0, -80.0, 16.0));
        tidy(&mut held, &next, &[]);
        assert!(held.len() == 3 && held.iter().all(|p| p.plan == plans[2]));
        let mut held: Vec<_> =
            (0..40).map(|m| Arc::new(Picture { ms: m * MINUTE, plan: next.clone(), origin: Origin::Files, rough: false, sheets: Vec::new() })).collect();
        tidy(&mut held, &next, &[0, MINUTE]);
        assert!(held.len() == MOST && held[1].ms == MINUTE, "what's needed stays, however old");
    }

    #[test]
    fn a_picture_waits_for_both_satellites_unless_one_has_stopped() {
        let window = |bird| Window { bird, sector: Sector::States, grain: goes::COARSE, col: 0, row: 0, cols: 250, rows: 250 };
        let files = |minutes: &[i64]| minutes.iter().map(|m| Entry { key: String::new(), start_ms: m * MINUTE, end_ms: m * MINUTE }).collect::<Vec<_>>();
        let times = |west: &[i64]| {
            let part = |bird, minutes: &[i64]| Part { window: window(bird), files: vec![files(minutes)], rough: Vec::new() };
            let listed = Listed::Files(vec![part(Bird::East, &[0, 5, 10, 15, 20]), part(Bird::West, west)]);
            listed.times().iter().map(|ms| ms / MINUTE).collect::<Vec<_>>()
        };
        assert_eq!(times(&[0, 5, 10, 15, 20]), [0, 5, 10, 15, 20]);
        assert_eq!(times(&[0, 5, 10, 15]), [0, 5, 10, 15], "the west's newest is on its way");
        assert_eq!(times(&[0, 5]), [0, 5, 20], "the west has stopped");
        assert_eq!(times(&[]), [0, 5, 10, 15, 20]);
        let picked = nearest(window(Bird::West), &files(&[0, 5]), 6 * MINUTE).unwrap().start_ms;
        assert_eq!(picked, 5 * MINUTE);
        assert!(nearest(window(Bird::West), &files(&[0, 5]), 12 * MINUTE).is_none(), "halves of a picture are from the same scan");
    }

    #[test]
    fn a_picture_waits_for_every_channel_it_is_made_from() {
        let window = Window { bird: Bird::East, sector: Sector::States, grain: 1, col: 0, row: 0, cols: 250, rows: 250 };
        let files = |minutes: &[i64]| minutes.iter().map(|m| Entry { key: String::new(), start_ms: m * MINUTE, end_ms: m * MINUTE }).collect::<Vec<_>>();
        let times = |red: &[i64], blue: &[i64]| Listed::Files(vec![Part { window, files: vec![files(red), files(blue)], rough: Vec::new() }]).times().len();
        assert_eq!(times(&[0, 5, 10], &[0, 5, 10]), 3);
        assert_eq!(times(&[0, 5, 10], &[0, 5]), 2, "the newest blue is on its way");
        assert_eq!(times(&[0, 5, 10], &[]), 0);
    }
}
