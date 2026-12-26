//! Finds out which runs are out, and fetches the times on show and those about to be.
//!
//! One thread lists runs. A few more fetch fields, always the most wanted first, and give one up as soon as nobody
//! wants it. All of them let the radar's and the warnings' requests go first, and none do anything unless a forecast is
//! on show.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use rune::AppHandle;

use super::field::Field;
use super::grib::{self, Message};
use super::picture::{Picture, assemble_each};
use super::{Earlier, Found, HOUR_MS, Lead, MODELS, Model, Part, Piece, Run};
use crate::State;
use crate::feed::tags;
use crate::net::{Client, Result, is_passing};
use crate::recovery::{Connection, Woke, now_ms, retry_after};

const FETCHERS: usize = 5;
/// Between looks for hours of a run that's still coming out, and for the next run once it's all out.
const LOOK: Duration = Duration::from_secs(60);
const LOOK_LATER: Duration = Duration::from_secs(5 * 60);
/// More than any field takes, so that a bad list of contents can't ask for the whole file.
const MOST_BYTES: u64 = 24 << 20;
/// Pieces no further apart than this come in one request.
const GAP: u64 = 64 << 10;

/// One field at one time in a run. `model` is its place in [`MODELS`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame {
    pub model: usize,
    pub field: Field,
    pub run: Run,
    pub lead: Lead,
}

/// The times in a run that are ready to read, in order.
#[derive(Clone, Debug, PartialEq)]
pub struct Listed {
    pub run: Run,
    pub leads: Vec<Lead>,
}

pub enum Update {
    /// Every run of a model worth showing, newest first.
    Runs(usize, Vec<Listed>),
    /// Both models' runs have been looked through for those that started together.
    Matched([usize; 2]),
    /// A model's servers can't be reached. The feed keeps trying.
    Offline(usize),
    Got(Frame, Arc<Picture>),
    /// It's missing or damaged on every server.
    Bad(Frame),
}

/// What the feed's threads share.
#[derive(Default)]
struct Plan {
    /// Most wanted first.
    wanted: Vec<Frame>,
    /// Being fetched, or on their way to the map.
    under_way: Vec<Frame>,
    /// For each model, its failures in a row and when to try again after the last. One's servers never hold up another's.
    trouble: [Trouble; MODELS.len()],
    /// Grows when connections made before are dead.
    renewed: u32,
}

#[derive(Clone, Copy, Default)]
struct Trouble {
    failures: u32,
    resume: Option<Instant>,
}

impl Plan {
    /// The frames that nobody is fetching, most wanted first, each with how long its servers need to be left alone.
    fn waiting(&self) -> impl Iterator<Item = (Frame, Duration)> {
        let pause = |frame: &Frame| self.trouble[frame.model].resume.map_or(Duration::ZERO, |at| at.saturating_duration_since(Instant::now()));
        self.wanted.iter().filter(|frame| !self.under_way.contains(frame)).map(move |frame| (*frame, pause(frame)))
    }
}

#[derive(Default)]
struct Shared {
    plan: Mutex<Plan>,
    changed: Condvar,
    contents: Contents,
    downloads: Downloads,
    totals: [Mutex<Totals>; MODELS.len()],
    /// Held while a picture is put together: unpacked, a few at once would take hundreds of megabytes.
    unpacking: Mutex<()>,
}

impl Shared {
    fn plan(&self) -> MutexGuard<'_, Plan> {
        self.plan.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Waits for a frame to fetch.
    fn take(&self) -> (Frame, u32) {
        let mut plan = self.plan();
        loop {
            let ready = plan.waiting().find(|(_, pause)| pause.is_zero());
            if let Some((frame, _)) = ready {
                plan.under_way.push(frame);
                return (frame, plan.renewed);
            }
            let soonest = plan.waiting().map(|(_, pause)| pause).min();
            plan = match soonest {
                Some(pause) => self.changed.wait_timeout(plan, pause).unwrap_or_else(|e| e.into_inner()).0,
                None => self.changed.wait(plan).unwrap_or_else(|e| e.into_inner()),
            };
        }
    }

    fn wants(&self, frame: &Frame) -> bool {
        self.plan().wanted.contains(frame)
    }

    fn finish(&self, frame: &Frame) {
        self.plan().under_way.retain(|f| f != frame);
        self.changed.notify_all();
    }

    fn succeeded(&self, model: usize) {
        self.plan().trouble[model] = Trouble::default();
    }

    fn failed(&self, model: usize) {
        let trouble = &mut self.plan().trouble[model];
        // Those fetched at the same time fail together, which counts once.
        if trouble.resume.is_none_or(|at| at <= Instant::now()) {
            trouble.failures += 1;
            trouble.resume = Some(Instant::now() + retry_after(trouble.failures));
        }
    }

    /// Tries now, on fresh connections.
    fn renew(&self) {
        let mut plan = self.plan();
        plan.trouble = Default::default();
        plan.renewed += 1;
        self.changed.notify_all();
    }
}

enum Ask {
    /// Keep up with a model's runs, two models' or none.
    Follow(Vec<usize>),
    Again,
}

/// The map's side of the feed.
pub struct Feed {
    asks: Sender<Ask>,
    shared: Arc<Shared>,
}

impl Feed {
    pub fn follow(&self, models: Vec<usize>) {
        if models.is_empty() {
            self.shared.downloads.clear();
        }
        self.asks.send(Ask::Follow(models)).ok();
    }

    /// Fetches these, most wanted first, and drops whatever else was under way.
    pub fn want(&self, frames: Vec<Frame>) {
        // Nothing is on show, so nothing is worth keeping. A total being added up is dropped by the next call.
        if frames.is_empty() {
            self.shared.totals.iter().filter_map(|totals| totals.try_lock().ok()).for_each(|mut totals| totals.0.clear());
        }
        self.shared.plan().wanted = frames;
        self.shared.changed.notify_all();
    }

    /// A frame has been heard of, so it won't be asked for again by mistake.
    pub fn heard(&self, frame: &Frame) {
        self.shared.finish(frame);
    }

    /// One with nobody at the other end.
    #[cfg(test)]
    pub fn silent() -> Self {
        Self { asks: mpsc::channel().0, shared: Arc::default() }
    }

    /// Time or the network was lost: try now.
    pub fn again(&self) {
        self.shared.renew();
        self.asks.send(Ask::Again).ok();
    }
}

pub fn start(app: &AppHandle<State>) {
    let (asks, heard) = mpsc::channel();
    let shared = Arc::new(Shared::default());
    let publish = |app: AppHandle<State>| move |update| app.update(move |s, _| s.hear_forecast(update));
    let (lister, renewed) = (publish(app.clone()), shared.clone());
    std::thread::Builder::new().name("forecast runs".into()).spawn(move || keep_listing(&heard, &renewed, lister)).expect("spawn the forecast runs thread");
    for i in 0..FETCHERS {
        let (publish, shared) = (publish(app.clone()), shared.clone());
        std::thread::Builder::new().name(format!("forecast {i}")).spawn(move || keep_fetching(&shared, publish)).expect("spawn a forecast thread");
    }
    app.update(move |s, _| {
        s.forecast.feed = Some(Feed { asks, shared });
        s.steer_forecast();
    });
}

// ---- servers

/// The host that last answered for each model.
static LAST_GOOD: [AtomicUsize; MODELS.len()] = [const { AtomicUsize::new(0) }; MODELS.len()];

/// Tries a model's hosts in turn, the one that last worked first. A failure that may pass on any host is the one told of:
/// the file may be fine there.
fn from_hosts<T>(model: usize, mut get: impl FnMut(&str) -> Result<T>) -> Result<T> {
    let hosts = MODELS[model].hosts();
    let first = LAST_GOOD[model].load(Ordering::Relaxed);
    let mut trouble = None;
    for i in (0..hosts.len()).map(|i| (first + i) % hosts.len()) {
        match get(hosts[i]) {
            Ok(answer) => {
                LAST_GOOD[model].store(i, Ordering::Relaxed);
                return Ok(answer);
            }
            Err(error) if trouble.as_ref().is_none_or(|t: &Box<_>| !is_passing(&**t)) => trouble = Some(error),
            Err(_) => {}
        }
    }
    Err(trouble.unwrap_or_else(|| "a model with no hosts".into()))
}

/// An address on a host. A listing is a query on the host itself.
fn address(host: &str, path: &str) -> String {
    format!("{host}/{path}")
}

/// Every page of a listing: a bucket gives a thousand files at a time.
fn pages(first: &str, mut get: impl FnMut(&str) -> Result<String>) -> Result<Vec<String>> {
    const MOST: usize = 5;
    let mut pages = vec![get(first)?];
    while pages.len() < MOST {
        let last = pages.last().expect("there's always one");
        if tags(last, "IsTruncated").next() != Some("true") {
            break;
        }
        let token = tags(last, "NextContinuationToken").next().ok_or("a listing without its next page")?;
        let url = format!("{first}&continuation-token={}", escaped(token));
        pages.push(get(&url)?);
    }
    Ok(pages)
}

/// Text as a query in an address may hold it.
fn escaped(text: &str) -> String {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b"-_.~".contains(&b);
    text.bytes().map(|b| if plain(b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

// ---- runs

/// A model's runs that have started, newest first.
fn started(model: &dyn Model, now_ms: i64) -> impl Iterator<Item = Run> {
    const DAY_MS: i64 = 24 * HOUR_MS;
    let today = now_ms.div_euclid(DAY_MS);
    let starts = model.runs();
    (0..).flat_map(move |back| starts.iter().rev().map(move |hour| Run::new((today - back) * DAY_MS + *hour as i64 * HOUR_MS))).filter(move |run| run.ms <= now_ms)
}

/// The times that a listed file shows are ready to read.
pub fn leads(model: &dyn Model, run: Run, key: &str) -> Vec<Lead> {
    // HRRR has quarters for the start itself, and a name could hold any number.
    let is_known = |hour: &u16| model.hours(run).contains(hour);
    let quarters = model.listed_quarters(run, key).filter(is_known).into_iter().flat_map(Lead::quarters_before);
    model.listed(run, key).filter(is_known).map(Lead::hours).into_iter().chain(quarters).collect()
}

/// Whether the run after this one should have been out for a while.
pub fn is_late(model: &dyn Model, newest: Run, now_ms: i64) -> bool {
    const LEEWAY_MINUTES: i64 = 60;
    let next = started(model, now_ms).take_while(|run| run.ms > newest.ms).last();
    next.is_some_and(|run| (now_ms - run.ms) / 60_000 > model.ready_minutes(run) + LEEWAY_MINUTES)
}

/// Whether nothing of a run's files is out yet.
fn is_too_soon(model: &dyn Model, run: Run, now_ms: i64) -> bool {
    /// Finer files that come after the rest come out all at once, and rarely this much sooner than usual.
    const EARLY_MINUTES: i64 = 60;
    let ready = model.ready_minutes(run);
    let soonest = match model.fine_minutes(run) {
        None if run.fine => return true,
        Some(fine) if run.fine && fine > ready => fine - EARLY_MINUTES,
        _ => ready / 3,
    };
    (now_ms - run.ms) / 60_000 < soonest
}

/// Finds the runs worth showing: the newest, those that cover hours it doesn't yet, and always one more to fall back on.
/// Where a run has finer files, those come before its others, which fill in until they're all out.
/// `known` holds those found before, and `also` starts of more that are wanted if they're there. Says how long until it's worth
/// looking again.
fn look(model: &dyn Model, known: &mut Vec<Listed>, also: &[Run], now_ms: i64, mut list: impl FnMut(Run) -> Result<Vec<Lead>>, mut tell: impl FnMut(&[Listed])) -> Result<Duration> {
    const FURTHEST: usize = 16;
    const MOST_ASKED: usize = 8;
    let first_time = known.is_empty();
    let (mut found, mut asked, mut waiting): (Vec<Listed>, usize, bool) = (Vec::new(), 0, false);
    let near = started(model, now_ms).enumerate().take_while(|(i, run)| *i < FURTHEST || also.iter().any(|also| also.ms <= run.ms));
    let is_sought = |run: &Run| also.iter().any(|also| also.ms == run.ms);
    for run in near.filter(|(i, run)| (*i < FURTHEST || is_sought(run)) && !is_too_soon(model, *run, now_ms)).map(|(_, run)| run) {
        let leads = model.leads(run);
        let covered = |lead: &Lead| found.iter().any(|l| l.leads.iter().any(|held| l.run.at(*held) == run.at(*lead)));
        let ahead = leads.iter().filter(|lead| run.at(**lead) > now_ms);
        let is_fallback = found.chunk_by(|a, b| a.run.ms == b.run.ms).count() < 2;
        if if is_fallback || is_sought(&run) { ahead.count() == 0 } else { ahead.filter(|lead| !covered(lead)).count() == 0 } {
            continue;
        }
        let is_newest = found.is_empty();
        let before = found.len();
        // Finer files never come before the others, so a run without those needs no second look.
        for run in [run, run.finer()].into_iter().filter(|run| !run.fine || !is_too_soon(model, *run, now_ms)) {
            let whole = known.iter().find(|l| l.run == run && l.leads.len() == leads.len());
            let listed = match whole {
                Some(listed) => listed.clone(),
                None if asked == MOST_ASKED => break,
                None => {
                    asked += 1;
                    let mut out = list(run)?;
                    out.retain(|lead| leads.contains(lead));
                    out.sort();
                    out.dedup();
                    waiting |= out.len() < leads.len() && is_newest;
                    Listed { run, leads: out }
                }
            };
            if listed.leads.is_empty() {
                break;
            }
            found.insert(before, listed);
        }
        // Told of together, as the finer files may lack a field that the others have.
        if first_time && found.len() > before {
            tell(&found);
        }
    }
    if !first_time || found.is_empty() {
        tell(&found);
    }
    *known = found;
    Ok(if waiting || known.is_empty() { LOOK } else { LOOK_LATER })
}

fn keep_listing(asks: &Receiver<Ask>, shared: &Shared, publish: impl Fn(Update)) {
    const IDLE: Duration = Duration::from_secs(3600);
    let mut connection = Connection::patient();
    let mut following: Vec<usize> = Vec::new();
    let mut known: Vec<Vec<Listed>> = vec![Vec::new(); MODELS.len()];
    // The runs of the model beside it that each was last looked through for.
    let mut sought: Vec<Vec<Run>> = vec![Vec::new(); MODELS.len()];
    // When it's worth looking at each model again, and its failures in a row.
    let mut due: Vec<Option<Instant>> = vec![None; MODELS.len()];
    let mut failures = vec![0; MODELS.len()];
    let mut matched = false;
    loop {
        // The first of a pair takes another turn, once it's known when the second's runs started.
        let turns: Vec<usize> = following.iter().chain(following.get(1).and(following.first())).copied().collect();
        for id in turns {
            let model = MODELS[id];
            let started: Vec<Run> = following.iter().filter(|other| **other != id).flat_map(|other| &known[*other]).map(|listed| Run::new(listed.run.ms)).filter(|run| model.runs().contains(&run.hour())).collect();
            let more = started.iter().any(|run| !sought[id].contains(run) && !known[id].iter().any(|listed| listed.run.ms == run.ms));
            // One that can't be reached is still left alone for a while.
            if due[id].is_some_and(|at| at > Instant::now()) && (!more || failures[id] > 0) {
                continue;
            }
            let list = |run| {
                from_hosts(id, |host| {
                    let first = address(host, &model.listing(run));
                    Ok(pages(&first, |url| connection.client.text(url))?.iter().flat_map(|xml| tags(xml, "Key")).flat_map(|key| leads(model, run, key)).collect())
                })
            };
            let pause = match look(model, &mut known[id], &started, now_ms(), list, |found| publish(Update::Runs(id, found.to_vec()))) {
                Ok(pause) => {
                    (failures[id], sought[id]) = (0, started);
                    pause
                }
                Err(error) => {
                    eprintln!("forecast: {} runs: {error}", model.name());
                    failures[id] += 1;
                    publish(Update::Offline(id));
                    retry_after(failures[id])
                }
            };
            due[id] = Some(Instant::now() + pause);
        }
        if let ([a, b], false) = (&following[..], matched)
            && failures[*a] == 0
            && failures[*b] == 0
        {
            matched = true;
            publish(Update::Matched([*a, *b]));
        }
        let pause = following.iter().filter_map(|id| due[*id]).map(|at| at.saturating_duration_since(Instant::now())).min().unwrap_or(IDLE);
        let asked = match connection.wait(asks, pause) {
            Woke::Asked(asked) => asked,
            Woke::Slept => {
                shared.renew();
                vec![Ask::Again]
            }
            Woke::Due => continue,
            Woke::Quit => return,
        };
        for ask in asked {
            match ask {
                Ask::Follow(models) => {
                    // Worth a try right away, whatever happened before.
                    for id in models.iter().filter(|id| !following.contains(id)) {
                        if std::mem::take(&mut failures[*id]) > 0 {
                            due[*id] = None;
                        }
                    }
                    (following, matched) = (models, false);
                }
                Ask::Again => {
                    connection.reconnect();
                    failures.fill(0);
                    due.fill(None);
                }
            }
        }
    }
}

// ---- fields

/// Lists of contents, which every field in a file shares. Each is some tens or hundreds of kilobytes.
#[derive(Default)]
struct Contents(Mutex<VecDeque<(String, Arc<str>)>>);

impl Contents {
    const MOST: usize = 24;

    fn held(&self) -> MutexGuard<'_, VecDeque<(String, Arc<str>)>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn get(&self, client: &Client, url: &str) -> Result<Arc<str>> {
        if let Some((_, list)) = self.held().iter().find(|(held, _)| held == url) {
            return Ok(list.clone());
        }
        let list: Arc<str> = client.text(url)?.into();
        let mut held = self.held();
        held.push_back((url.to_owned(), list.clone()));
        if held.len() > Self::MOST {
            held.pop_front();
        }
        Ok(list)
    }

    /// Drops one that turned out to be damaged, so that the next try reads it again.
    fn forget(&self, url: &str) {
        self.held().retain(|(held, _)| held != url);
    }
}

fn keep_fetching(shared: &Shared, publish: impl Fn(Update)) {
    let (mut client, mut made) = (Client::patient(), 0);
    loop {
        let (frame, renewed) = shared.take();
        if renewed != made {
            (client, made) = (Client::patient(), renewed);
        }
        match fetch(&client, shared, &frame) {
            // These stay under way until the map has heard, or it might ask for them again.
            Ok(Some(picture)) => {
                shared.succeeded(frame.model);
                publish(Update::Got(frame, Arc::new(picture)));
            }
            Ok(None) => shared.finish(&frame),
            Err(error) => {
                eprintln!("forecast: {} {:?} +{}: {error}", MODELS[frame.model].name(), frame.field, frame.lead);
                if is_passing(&*error) {
                    shared.failed(frame.model);
                    shared.finish(&frame);
                    publish(Update::Offline(frame.model));
                } else {
                    publish(Update::Bad(frame));
                }
            }
        }
    }
}

/// A frame from its model's servers. `None` once it's no longer wanted.
fn fetch(client: &Client, shared: &Shared, frame: &Frame) -> Result<Option<Picture>> {
    let &Frame { model: id, field, run, lead } = frame;
    let (model, wanted) = (MODELS[id], || shared.wants(frame));
    from_hosts(id, |host| {
        let files = Files {
            find: &|lead| {
                if !wanted() {
                    return Ok(None);
                }
                let url = address(host, &model.contents(run, lead, field));
                let contents = shared.contents.get(client, &url)?;
                // The next try reads a damaged one again.
                model.find(&contents, run, lead, field).map(Some).inspect_err(|_| shared.contents.forget(&url))
            },
            read: &|lead, pieces| {
                let url = address(host, &model.file(run, lead, field));
                shared.downloads.read(&url, pieces, |from, to| client.range_while(&url, from, to, MOST_BYTES, wanted))
            },
        };
        let picture = || {
            let Some(pieces) = files.gather(frame, &shared.totals[id])? else { return Ok(None) };
            let _turn = shared.unpacking.lock().unwrap_or_else(|e| e.into_inner());
            if !wanted() {
                return Ok(None);
            }
            assemble_each(field, run, lead, pieces.into_iter().map(|(part, data)| Ok((part, data.read()?)))).map(Some)
        };
        // The next try reads damaged ones again.
        picture().inspect_err(|_| shared.downloads.clear())
    })
}

type Read = Vec<(Part, Data)>;
/// Gets pieces of the file for a time.
type Reader<'a> = dyn Fn(Lead, &[Piece]) -> Result<Option<Read>> + 'a;

/// One field in the files of one run on one host.
struct Files<'a> {
    /// Where it lies in the file for a time. This and the next give `None` once it's no longer wanted.
    find: &'a dyn Fn(Lead) -> Result<Option<Found>>,
    read: &'a Reader<'a>,
}

impl Files<'_> {
    /// Every piece of a field, from its own file and any earlier ones it needs.
    fn gather(&self, frame: &Frame, totals: &Mutex<Totals>) -> Result<Option<Read>> {
        let lead = frame.lead;
        let Some(found) = (self.find)(lead)? else { return Ok(None) };
        match found.earlier {
            None => (self.read)(lead, &found.pieces),
            Some(Earlier::Rest(_) | Earlier::Before(_)) if found.earlier.is_some_and(|e| e.lead() >= lead) => Err("a field that needs a later one".into()),
            Some(Earlier::Before(before)) => {
                let Some(Found { pieces: mut past, .. }) = (self.find)(before)? else { return Ok(None) };
                // What was falling then says nothing of now.
                past.retain(|piece| !matches!(piece.part, Part::Falling(_)));
                let Some(mut all) = (self.read)(lead, &found.pieces)? else { return Ok(None) };
                let Some(past) = (self.read)(before, &past)? else { return Ok(None) };
                all.extend(past);
                Ok(Some(all))
            }
            // One at a time: the times beside this one need the same files, and will find them added up.
            Some(Earlier::Rest(before)) => self.add_up(frame, found.pieces, before, &mut totals.lock().unwrap_or_else(|e| e.into_inner())),
        }
    }

    /// A total from the parts that make it up, kept so that those after it only need what fell since.
    fn add_up(&self, frame: &Frame, last: Vec<Piece>, before: Lead, totals: &mut Totals) -> Result<Option<Read>> {
        // Those after it, fetched first, may have needed it.
        if let Some(sum) = totals.get(frame) {
            return Ok(Some(vec![(Part::Value(|value| value), Data::Ready(sum))]));
        }
        let (mut parts, mut next, mut sum) = (vec![(frame.lead, last)], Some(before), None);
        while let Some(lead) = next {
            sum = totals.get(&Frame { lead, ..*frame });
            if sum.is_some() {
                break;
            }
            let Some(found) = (self.find)(lead)? else { return Ok(None) };
            parts.push((lead, found.pieces));
            next = found.earlier.map(Earlier::lead);
            if next.is_some_and(|earlier| earlier >= lead) {
                return Err("a total that needs a later one".into());
            }
        }
        for (lead, pieces) in parts.into_iter().rev() {
            let Some(read) = (self.read)(lead, &pieces)? else { return Ok(None) };
            let mut share = None;
            for (part, data) in read {
                match (part, data.read()?) {
                    (Part::Share(convert), mut message) if share.is_none() => {
                        message.values.iter_mut().for_each(|value| *value = convert(*value));
                        share = Some(message);
                    }
                    piece => sum = Some(add(sum.take(), piece, share.take())?),
                }
            }
            if share.is_some() {
                return Err("a share without its total".into());
            }
            if let Some(sum) = &sum {
                totals.keep(Frame { lead, ..*frame }, sum.clone());
            }
        }
        Ok(sum.map(|sum| vec![(Part::Value(|value| value), Data::Ready(sum))]))
    }
}

/// Adds a part of a total, or the share of it that counts, to what fell before it.
fn add(before: Option<Message>, (part, mut message): (Part, Message), share: Option<Message>) -> Result<Message> {
    let Part::Value(convert) = part else { return Err("a total with something else in it".into()) };
    message.values.iter_mut().for_each(|value| *value = convert(*value));
    if let Some(share) = share {
        let whole = |m: &Message| (m.grid, m.reference_ms, m.from_ms, m.to_ms);
        if whole(&share) != whole(&message) {
            return Err("a share of another total".into());
        }
        message.values.iter_mut().zip(share.values).for_each(|(value, share)| *value *= share);
    }
    let Some(before) = before else { return Ok(message) };
    if before.grid != message.grid || before.reference_ms != message.reference_ms || before.to_ms != message.from_ms {
        return Err("a total in parts that don't fit together".into());
    }
    message.values.iter_mut().zip(&before.values).for_each(|(value, before)| *value += before);
    message.from_ms = before.from_ms;
    Ok(message)
}

/// Totals from the start of a run, in the field's units, the last used at the end. Only the last few: each may take 15 MB.
#[derive(Default)]
struct Totals(Vec<(Frame, Message)>);

impl Totals {
    fn get(&mut self, frame: &Frame) -> Option<Message> {
        // One that several others go on from stays longest.
        let at = self.0.iter().position(|held| held.0 == *frame)?;
        self.0[at..].rotate_left(1);
        self.0.last().map(|held| held.1.clone())
    }

    fn keep(&mut self, frame: Frame, total: Message) {
        const MOST: usize = 4;
        self.0.retain(|held| held.0 != frame);
        self.0.push((frame, total));
        if self.0.len() > MOST {
            self.0.remove(0);
        }
    }
}

/// A field as it came, or one that was worked out here.
#[derive(Clone)]
enum Data {
    /// A message, and which of its fields it is. It takes a tenth of the room it does once it's read.
    Packed(Arc<[u8]>, usize),
    Ready(Message),
}

impl Data {
    fn read(self) -> Result<Message> {
        match self {
            Data::Packed(message, nth) => grib::read(&message)?.into_iter().nth(nth).ok_or_else(|| "a field that isn't in its message".into()),
            Data::Ready(message) => Ok(message),
        }
    }
}

/// The messages of a file that are here, each with where it starts.
type Messages = Vec<(u64, Arc<[u8]>)>;

/// Files' messages as they came, the last used at the end. A rate needs the same totals as the hour before it, and a forecast
/// played again needs everything again.
#[derive(Default)]
struct Downloads(Mutex<Vec<Download>>);

struct Download {
    url: String,
    /// How much of it is here.
    bytes: usize,
    /// Locked while more is on its way, so that nobody else asks for the same.
    messages: Arc<Mutex<Messages>>,
}

impl Downloads {
    const MOST_BYTES: usize = 64 << 20;

    fn held(&self) -> MutexGuard<'_, Vec<Download>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Pieces of a file, from here where they can be. `None` if `get` gave that.
    fn read(&self, url: &str, pieces: &[Piece], get: impl FnMut(u64, Option<u64>) -> Result<Option<Vec<u8>>>) -> Result<Option<Read>> {
        let messages = {
            let mut held = self.held();
            let download = match held.iter().position(|download| download.url == url) {
                Some(at) => held.remove(at),
                None => Download { url: url.to_owned(), bytes: 0, messages: Arc::default() },
            };
            let messages = download.messages.clone();
            held.push(download);
            messages
        };
        let mut messages = messages.lock().unwrap_or_else(|e| e.into_inner());
        let read = read(pieces, &mut messages, get);
        let mut held = self.held();
        if let Some(download) = held.iter_mut().find(|download| download.url == url) {
            download.bytes = messages.iter().map(|message| message.1.len()).sum();
        }
        while held.len() > 1 && held.iter().map(|download| download.bytes).sum::<usize>() > Self::MOST_BYTES {
            held.remove(0);
        }
        read
    }

    fn clear(&self) {
        self.held().clear();
    }
}

/// Fetches those pieces of a file that aren't here yet, with those close together in one request. They come in the order asked
/// for, whatever order the file has them in.
fn read(pieces: &[Piece], messages: &mut Messages, mut get: impl FnMut(u64, Option<u64>) -> Result<Option<Vec<u8>>>) -> Result<Option<Read>> {
    let missing: Vec<Piece> = pieces.iter().filter(|piece| !messages.iter().any(|held| held.0 == piece.from)).copied().collect();
    for span in spans(&missing) {
        let Some(bytes) = get(span.from, span.to)? else { return Ok(None) };
        for piece in missing.iter().filter(|piece| piece.from >= span.from && span.to.is_none_or(|to| piece.from < to)) {
            // Two fields may share a message.
            if messages.iter().any(|held| held.0 == piece.from) {
                continue;
            }
            let end = piece.to.map_or(bytes.len(), |to| (to - span.from) as usize);
            let message = bytes.get((piece.from - span.from) as usize..end).ok_or("a field that was cut off")?;
            messages.push((piece.from, message.into()));
        }
    }
    let packed = |piece: &Piece| {
        let message = messages.iter().find(|held| held.0 == piece.from).ok_or("a field that isn't in its file")?;
        Ok((piece.part, Data::Packed(message.1.clone(), piece.nth)))
    };
    pieces.iter().map(packed).collect::<Result<_>>().map(Some)
}

struct Span {
    from: u64,
    to: Option<u64>,
}

/// The requests that cover every piece, in order.
fn spans(pieces: &[Piece]) -> Vec<Span> {
    let mut sorted: Vec<&Piece> = pieces.iter().collect();
    sorted.sort_by_key(|piece| piece.from);
    let mut spans: Vec<Span> = Vec::new();
    for piece in sorted {
        match spans.last_mut() {
            Some(last) if last.to.is_none_or(|to| piece.from <= to.saturating_add(GAP)) => last.to = last.to.zip(piece.to).map(|(a, b)| a.max(b)),
            _ => spans.push(Span { from: piece.from, to: piece.to }),
        }
    }
    spans
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use super::*;
    use crate::forecast::field::Kind;
    use crate::forecast::grid::Grid;
    use crate::forecast::picture::assemble;

    const DAY: i64 = 20_800 * 24 * HOUR_MS;

    fn run(hour: i64) -> Run {
        Run::new(DAY + hour * HOUR_MS)
    }

    fn model(id: &str) -> usize {
        MODELS.iter().position(|model| model.id() == id).unwrap()
    }

    fn frame(field: Field, hour: u16) -> Frame {
        Frame { model: 0, field, run: run(12), lead: Lead::hours(hour) }
    }

    #[test]
    fn a_long_listing_is_read_to_its_end() {
        let asked = RefCell::new(Vec::new());
        let page = |url: &str| {
            asked.borrow_mut().push(url.to_owned());
            Ok(match asked.borrow().len() {
                1 => "<IsTruncated>true</IsTruncated><NextContinuationToken>a+b/c=</NextContinuationToken><Key>1</Key>".to_owned(),
                _ => "<IsTruncated>false</IsTruncated><Key>2</Key>".to_owned(),
            })
        };
        assert_eq!(pages("https://host/?prefix=x", page).unwrap().len(), 2);
        assert_eq!(asked.borrow()[1], "https://host/?prefix=x&continuation-token=a%2Bb%2Fc%3D");
        assert!(pages("x", |_| Ok("<IsTruncated>true</IsTruncated>".into())).is_err(), "half a list isn't a list");
        let mut count = 0;
        let endless = |_: &str| {
            count += 1;
            Ok("<IsTruncated>true</IsTruncated><NextContinuationToken>x</NextContinuationToken>".into())
        };
        pages("x", endless).unwrap();
        assert_eq!(count, 5, "nor does it go on for ever");
    }

    /// Runs `look` against a made-up bucket: how many times in each run are out.
    fn found(known: &mut Vec<Listed>, now_ms: i64, out: impl Fn(Run) -> usize) -> (Vec<Listed>, Duration, usize) {
        let (hrrr, asked, told) = (MODELS[model("hrrr")], Cell::new(0), RefCell::new(Vec::new()));
        let list = |run: Run| {
            asked.set(asked.get() + 1);
            Ok(hrrr.leads(run).into_iter().take(out(run)).collect())
        };
        let pause = look(hrrr, known, &[], now_ms, list, |found| *told.borrow_mut() = found.to_vec()).unwrap();
        (told.into_inner(), pause, asked.get())
    }

    #[test]
    fn a_run_still_coming_out_is_followed_and_older_ones_fill_in_the_rest() {
        // At 14:10 the run of 13Z has two hours out, and the one of 12Z all 48.
        let now = run(14).ms + 10 * 60_000;
        let out = |r: Run| if r == run(13) { 8 } else { 999 };
        let mut known = Vec::new();
        let (runs, pause, _) = found(&mut known, now, out);
        assert_eq!(runs.iter().map(|l| (l.run, l.leads.len())).collect::<Vec<_>>(), [(run(13), 8), (run(12), 102)]);
        assert_eq!(pause, LOOK, "more is on its way");

        // Once it's all out there's no need to ask about either again.
        let out = |r: Run| if r > run(13) { 0 } else { 999 };
        let (runs, _, asked) = found(&mut known, now + 40 * 60_000, out);
        assert!(runs.iter().any(|l| l.run == run(13) && l.leads.len() == 72) && asked > 0);
        let (again, pause, asked) = found(&mut known, now + 41 * 60_000, out);
        assert_eq!((again.iter().filter(|l| l.run <= run(13)).count(), pause), (2, LOOK));
        assert_eq!(asked, 1, "only the run of 14Z, which has yet to appear");
    }

    #[test]
    fn a_half_published_euro_never_passes_for_a_whole_one() {
        let (euro, now) = (MODELS[model("ifs")], run(19).ms);
        let mut told = Vec::new();
        // The run of 12Z is out to 30 hours, that of 06Z ends after six days, and that of 00Z goes on to fifteen. The finer
        // files of both are out too, and their others are there in case one of those is damaged.
        let list = |r: Run| Ok(euro.leads(r).into_iter().take(if r == run(12) { 10 } else { 99 }).collect());
        let pause = look(euro, &mut Vec::new(), &[], now, list, |found| told = found.to_vec()).unwrap();
        assert_eq!(told.iter().map(|l| (l.run, l.leads.last().unwrap().in_hours())).collect::<Vec<_>>(), [(run(12), 30), (run(6).finer(), 144), (run(6), 144), (run(0).finer(), 360), (run(0), 360)]);
        assert_eq!(pause, LOOK, "the rest is on its way");
        assert!(!is_late(euro, run(12), now));
    }

    #[test]
    fn a_run_that_started_with_another_models_is_found_however_far_back() {
        let (hrrr, now) = (MODELS[model("hrrr")], run(23).ms);
        let listed = |also: &[Run]| {
            let mut told = Vec::new();
            look(hrrr, &mut Vec::new(), also, now, |r| Ok(hrrr.leads(r)), |found| told = found.iter().map(|l| l.run).collect()).unwrap();
            told
        };
        assert!(!listed(&[]).contains(&run(6)));
        let with = listed(&[run(6), run(-40)]);
        assert!(with.contains(&run(6)) && !with.contains(&run(-40)), "one that's over is no use");
        assert!(with.is_sorted_by(|a, b| a > b));
    }

    #[test]
    fn finer_files_come_first_and_coarser_ones_fill_in_until_they_are_out() {
        let euro = MODELS[model("ifs")];
        let look_at = |minutes: i64, fine: usize| {
            let (mut told, mut asked, now) = (Vec::new(), Vec::new(), run(12).ms + minutes * 60_000);
            let list = |r: Run| {
                asked.push(r);
                Ok(euro.leads(r).into_iter().take(if r == run(12).finer() { fine } else if r > run(12) { 0 } else { 99 }).collect())
            };
            let pause = look(euro, &mut Vec::new(), &[], now, list, |found| told = found.to_vec()).unwrap();
            (told.iter().map(|l| (l.run, l.leads.len())).collect::<Vec<_>>(), pause, asked)
        };
        let (runs, _, asked) = look_at(470, 0);
        assert_eq!(runs, [(run(12), 84), (run(6).finer(), 48), (run(6), 48)], "a newer run is worth more than a finer one");
        assert!(!asked.contains(&run(12).finer()), "it's too soon to ask");
        let (runs, _, asked) = look_at(560, 0);
        assert!(runs[0] == (run(12), 84) && asked.contains(&run(12).finer()));
        let (runs, pause, _) = look_at(576, 5);
        assert_eq!((&runs[..2], pause), (&[(run(12).finer(), 5), (run(12), 84)][..], LOOK), "the rest is on its way");
        let (runs, _, asked) = look_at(600, 99);
        assert_eq!(runs[0], (run(12).finer(), 84));
        assert_eq!(asked, [run(18), run(12), run(12).finer(), run(6), run(6).finer()], "nothing more than it needs");
    }

    #[test]
    fn finer_files_that_come_hour_by_hour_are_looked_for_from_the_start() {
        let gfs = MODELS[model("gfs")];
        let (mut told, now) = (Vec::new(), run(12).ms + 225 * 60_000);
        // The last finer hour that's out is one behind.
        let list = |r: Run| Ok(gfs.leads(r).into_iter().take(if r == run(12).finer() { 19 } else if r == run(12) { 20 } else { 999 }).collect());
        let tell = |found: &[Listed]| {
            assert!(found.iter().filter(|l| l.run.fine).all(|fine| found.iter().any(|l| l.run == Run::new(fine.run.ms))), "radar is only in the others");
            told = found.to_vec();
        };
        let pause = look(gfs, &mut Vec::new(), &[], now, list, tell).unwrap();
        assert_eq!(told[..2].iter().map(|l| (l.run, l.leads.len())).collect::<Vec<_>>(), [(run(12).finer(), 19), (run(12), 20)]);
        assert_eq!(pause, LOOK, "the rest is on its way");
    }

    #[test]
    fn a_missing_run_leaves_those_before_it_and_a_dead_server_is_an_error() {
        let now = run(14).ms;
        let (runs, ..) = found(&mut Vec::new(), now, |r| if r > run(9) { 0 } else { 999 });
        assert_eq!(runs[0].run, run(9));
        let (runs, pause, asked) = found(&mut Vec::new(), now, |_| 0);
        assert!(runs.is_empty() && pause == LOOK && asked <= 8, "asked {asked} times");
        let hrrr = MODELS[model("hrrr")];
        assert!(look(hrrr, &mut Vec::new(), &[], now, |_| Err("no answer".into()), |_| panic!("there's nothing to tell")).is_err());
    }

    #[test]
    fn a_run_is_late_well_after_the_next_should_be_out() {
        let hrrr = MODELS[model("hrrr")];
        assert!(!is_late(hrrr, run(13), run(14).ms + 30 * 60_000));
        assert!(!is_late(hrrr, run(13), run(15).ms + 30 * 60_000));
        assert!(is_late(hrrr, run(9), run(15).ms));
    }

    #[test]
    fn hosts_are_tried_in_turn_and_the_one_that_works_is_kept() {
        let id = model("hrrr");
        assert!(MODELS[id].hosts().len() > 1);
        let asked = RefCell::new(Vec::new());
        let second = |host: &str| {
            asked.borrow_mut().push(host.to_owned());
            if host == MODELS[id].hosts()[1] { Ok(()) } else { Err("down".into()) }
        };
        from_hosts(id, second).unwrap();
        from_hosts(id, second).unwrap();
        assert_eq!(asked.borrow().last(), asked.borrow().get(asked.borrow().len() - 2), "straight to it the second time");
        // A server that can't be reached may have the file that another lacks.
        let busy = || std::io::Error::other("no route");
        let error = from_hosts(id, |host| if host == MODELS[id].hosts()[0] { Err::<(), _>(busy().into()) } else { Err("missing".into()) }).unwrap_err();
        assert!(is_passing(&*error));
    }

    #[test]
    fn the_most_wanted_frame_comes_first_and_only_once() {
        let shared = Shared::default();
        let [a, b, c] = [1, 2, 3].map(|hour| frame(Field::Radar, hour));
        shared.plan().wanted = vec![b, a];
        assert_eq!(shared.take().0, b);
        assert_eq!(shared.take().0, a);
        assert_eq!(shared.plan().waiting().count(), 0, "both are under way");
        shared.plan().wanted = vec![c, a];
        assert!(!shared.wants(&b) && shared.wants(&a), "it can stop fetching the first");
        shared.finish(&b);
        assert_eq!(shared.take().0, c);
        shared.failed(0);
        shared.failed(0);
        assert_eq!(shared.plan().trouble[0].failures, 1, "failures at the same time count once");
        // Another model's servers are none the worse for it.
        let other = Frame { model: 1, ..a };
        shared.plan().wanted = vec![b, other];
        assert_eq!(shared.take().0, other);
        shared.renew();
        assert_eq!(shared.take().0, b);
    }

    // ---- files

    const AS_IS: Part = Part::Value(|value| value);

    fn piece(from: u64, to: u64, part: Part) -> Piece {
        Piece { from, to: Some(to), nth: 0, part }
    }

    #[test]
    fn pieces_close_together_share_a_request() {
        let far = 200 << 10;
        let pieces = [piece(far, far + 50, AS_IS), piece(0, 100, AS_IS), piece(100, 300, AS_IS), piece(1000, 1100, AS_IS)];
        let asked: Vec<_> = spans(&pieces).iter().map(|span| (span.from, span.to)).collect();
        assert_eq!(asked, [(0, Some(1100)), (far, Some(far + 50))]);
        let last = [Piece { to: None, ..piece(500, 0, AS_IS) }, piece(0, 100, AS_IS)];
        assert_eq!(spans(&last).iter().map(|span| (span.from, span.to)).collect::<Vec<_>>(), [(0, None)]);
    }

    #[test]
    fn a_cut_off_or_damaged_answer_is_an_error_not_a_picture() {
        let pieces = [piece(0, 100, AS_IS)];
        let unpacked = |answer: Vec<u8>| unpack(read(&pieces, &mut Vec::new(), |_, _| Ok(Some(answer.clone())))?.unwrap());
        assert!(unpacked(vec![0; 60]).is_err() && unpacked(vec![0; 100]).is_err() && unpacked(b"GRIB".to_vec()).is_err());
        assert!(read(&pieces, &mut Vec::new(), |_, _| Ok(None)).unwrap().is_none(), "nobody wants it any more");
    }

    #[test]
    fn pieces_come_in_the_order_asked_for_not_the_files() {
        const MESSAGE: &[u8] = include_bytes!("../../assets/example-forecast.grib2");
        let (long, far) = (MESSAGE.len() as u64, 200 << 10);
        let share = Part::Share(|share| share);
        // GFS keeps whether it snowed after the total it's a share of.
        let pieces = [piece(far, far + long, share), piece(0, long, AS_IS)];
        let all = unpack(read(&pieces, &mut Vec::new(), |_, _| Ok(Some(MESSAGE.to_vec()))).unwrap().unwrap()).unwrap();
        assert_eq!(all.iter().map(|piece| piece.0).collect::<Vec<_>>(), [share, AS_IS]);
    }

    fn unpack(read: Read) -> Result<Vec<(Part, Message)>> {
        read.into_iter().map(|(part, data)| Ok((part, data.read()?))).collect()
    }

    #[test]
    fn what_is_here_is_not_asked_for_again() {
        let (downloads, asked) = (Downloads::default(), RefCell::new(Vec::new()));
        let get = |url: &'static str, pieces: &[Piece]| {
            let answer = |from: u64, to: Option<u64>| {
                asked.borrow_mut().push((url, from));
                Ok(Some(vec![from as u8; (to.unwrap() - from) as usize]))
            };
            let read = downloads.read(url, pieces, answer).unwrap().unwrap();
            read.into_iter().map(|(_, data)| if let Data::Packed(bytes, _) = data { (bytes[0], bytes.len()) } else { panic!("nothing was worked out") }).collect::<Vec<_>>()
        };
        let far = 20 << 20;
        // The hour after it needs the first of these again, and another.
        assert_eq!(get("a", &[piece(1, 5, AS_IS)]), [(1, 4)]);
        assert_eq!(get("a", &[piece(far, far + 7, AS_IS), piece(1, 5, AS_IS)]), [(0, 7), (1, 4)]);
        assert_eq!(*asked.borrow(), [("a", 1), ("a", far)]);
        for url in ["b", "c", "a", "d", "e"] {
            get(url, &[piece(1, far, AS_IS)]);
        }
        assert!(downloads.held().iter().map(|download| download.bytes).sum::<usize>() <= Downloads::MOST_BYTES);
        assert_eq!(downloads.held().iter().map(|download| download.url.as_str()).collect::<Vec<_>>(), ["c", "a", "d", "e"], "the one unused for longest goes");
        asked.borrow_mut().clear();
        downloads.clear();
        get("a", &[piece(1, 5, AS_IS)]);
        assert_eq!(asked.borrow().len(), 1);
    }

    fn message(from: u16, to: u16, value: f32) -> Message {
        between(Lead::hours(from), Lead::hours(to), value)
    }

    fn between(from: Lead, to: Lead, value: f32) -> Message {
        let grid = Grid::lat_lon(2, 2, [30.0, -100.0], [31.0, -99.0], false).unwrap();
        Message { grid, reference_ms: run(12).ms, from_ms: run(12).at(from), to_ms: run(12).at(to), winds_follow_grid: false, values: vec![value; 4] }
    }

    /// Files each with what fell in the six hours before, an inch for every hour of the day it ends on.
    fn gathered(hour: u16, totals: &Mutex<Totals>, share: bool, read: &RefCell<Vec<u16>>) -> Vec<(Part, Message)> {
        let files = Files {
            find: &|lead| Ok(Some(Found { pieces: vec![piece(0, 1, AS_IS)], earlier: (lead > Lead::hours(6)).then(|| Earlier::Rest(Lead::hours(lead.in_hours() - 6))) })),
            read: &|lead, _| {
                let hour = lead.in_hours();
                read.borrow_mut().push(hour);
                let half = share.then(|| (Part::Share(|percent| percent / 100.0), message(hour - 6, hour, 50.0)));
                Ok(Some(half.into_iter().chain([(AS_IS, message(hour - 6, hour, hour as f32))]).map(|(part, message)| (part, Data::Ready(message))).collect()))
            },
        };
        unpack(files.gather(&frame(Field::Precipitation, hour), totals).unwrap().unwrap()).unwrap()
    }

    #[test]
    fn a_total_in_parts_is_added_up_once_and_carried_on_from_there() {
        let (totals, read) = (Mutex::default(), RefCell::default());
        let all = gathered(24, &totals, false, &read);
        let picture = assemble(Field::Precipitation, run(12), Lead::hours(24), all).unwrap();
        assert!((picture.at(crate::geo::Point::from_lat_lon(30.5, -99.5)).unwrap().value - 60.0).abs() < 0.1, "6, 12, 18 and 24");
        assert_eq!(*read.borrow(), [6, 12, 18, 24]);
        read.borrow_mut().clear();
        let next = gathered(30, &totals, false, &read);
        assert_eq!((next[0].1.values[0], next[0].1.from_ms, next.len()), (90.0, run(12).ms, 1));
        assert_eq!(*read.borrow(), [30], "the rest is already added up");
        for hour in [36, 42, 48] {
            gathered(hour, &totals, false, &read);
        }
        assert_eq!(totals.lock().unwrap().0.len(), 4, "it doesn't hold on to every one");

        let halves = gathered(24, &Mutex::default(), true, &read);
        assert_eq!(halves[0].1.values[0], 30.0, "only the share of each that counts");
    }

    #[test]
    fn a_quarters_rain_is_added_to_the_hours_total() {
        let read = RefCell::new(Vec::new());
        // Each hour's file has the whole total, an inch an hour, and each quarter's only what fell in it.
        let files = Files {
            find: &|lead| Ok(Some(Found { pieces: vec![piece(0, 1, AS_IS)], earlier: (!lead.is_whole()).then(|| Earlier::Rest(lead.quarter_before())) })),
            read: &|lead, _| {
                read.borrow_mut().push(lead.to_string());
                let fell = if lead.is_whole() { between(Lead::hours(0), lead, lead.in_hours() as f32) } else { between(lead.quarter_before(), lead, 0.25) };
                Ok(Some(vec![(AS_IS, Data::Ready(fell))]))
            },
        };
        let totals = Mutex::default();
        let total = |minutes| {
            let at = Frame { lead: Lead::minutes(minutes), ..frame(Field::Precipitation, 0) };
            let all = unpack(files.gather(&at, &totals).unwrap().unwrap()).unwrap();
            assert_eq!((all[0].1.from_ms, all[0].1.to_ms), (run(12).ms, run(12).at(at.lead)));
            (all[0].1.values[0], std::mem::take(&mut *read.borrow_mut()).join(" "))
        };
        assert_eq!(total(345), (5.75, "5:00 5:15 5:30 5:45".to_owned()));
        assert_eq!(total(330), (5.5, String::new()), "it was on the way");
        assert_eq!(total(360), (6.0, "6:00".to_owned()));
        assert_eq!(total(375), (6.25, "6:00 6:15".to_owned()));
    }

    #[test]
    fn a_listed_file_may_have_three_quarters() {
        let hrrr = MODELS[model("hrrr")];
        let run = run(12);
        let shown = |lead: Lead| leads(hrrr, run, &hrrr.contents(run, lead, Field::Radar));
        assert_eq!(shown(Lead::hours(6)), [Lead::hours(6)]);
        assert_eq!(shown(Lead::minutes(345)), [315, 330, 345].map(Lead::minutes));
        let quarters = hrrr.contents(run, Lead::minutes(345), Field::Radar);
        for odd in ["index.html", &quarters.replace("06", "00"), &quarters.replace("06", "65535"), &quarters.replace("subhf06", "sfcf2000")] {
            assert!(leads(hrrr, run, odd).is_empty(), "{odd}");
        }
    }

    #[test]
    fn a_total_that_hour_after_hour_goes_on_from_stays() {
        let mut totals = Totals::default();
        totals.keep(frame(Field::Precipitation, 36), message(0, 36, 1.0));
        for hour in 37..=42 {
            assert!(totals.get(&frame(Field::Precipitation, 36)).is_some(), "hour {hour} needs it");
            totals.keep(frame(Field::Precipitation, hour), message(0, hour, 1.0));
        }
        assert_eq!(totals.0.len(), 4);
    }

    #[test]
    fn parts_that_do_not_fit_are_refused() {
        let six = || Some(message(0, 6, 1.0));
        assert!(add(six(), (AS_IS, message(6, 12, 1.0)), None).is_ok());
        assert!(add(six(), (AS_IS, message(12, 18, 1.0)), None).is_err(), "there's a gap");
        assert!(add(six(), (AS_IS, Message { reference_ms: 0, ..message(6, 12, 1.0) }), None).is_err(), "another run's");
        assert!(add(six(), (AS_IS, message(6, 12, 1.0)), Some(message(0, 6, 1.0))).is_err(), "another part's share");
        let looped = Files { find: &|lead| Ok(Some(Found { pieces: vec![], earlier: Some(Earlier::Rest(lead)) })), read: &|_, _| Ok(Some(Vec::new())) };
        assert!(looped.gather(&frame(Field::Precipitation, 6), &Mutex::default()).is_err(), "it would never end");
    }

    #[test]
    fn what_fell_before_a_step_comes_without_what_was_falling_then() {
        let falling = Part::Falling(|_| Some(Kind::Rain));
        let read = RefCell::new(Vec::new());
        let files = Files {
            find: &|_| Ok(Some(Found { pieces: vec![piece(0, 1, AS_IS), piece(1, 2, falling)], earlier: Some(Earlier::Before(Lead::hours(3))) })),
            read: &|lead, pieces| {
                read.borrow_mut().push((lead.in_hours(), pieces.len()));
                Ok(Some(pieces.iter().map(|p| (p.part, Data::Ready(between(Lead::hours(0), lead, 0.0)))).collect()))
            },
        };
        assert_eq!(files.gather(&frame(Field::Rate, 6), &Mutex::default()).unwrap().unwrap().len(), 3);
        assert_eq!(*read.borrow(), [(6, 2), (3, 1)]);
    }

    /// Fetches totals as the app does, a few hours in a row so that each is carried on from the last, and writes them out to set
    /// beside another decoder's: `MODEL=nbm FIELD=snowfall HOURS=54,60 OUT=/tmp cargo test feed_answers -- --ignored`. They're
    /// from the finer files if `FINE` is set.
    #[test]
    #[ignore = "asks the models' servers"]
    fn feed_answers() {
        let var = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("{name} isn't set"));
        let (id, field) = (model(&var("MODEL")), serde_json::from_value::<Field>(var("FIELD").into()).unwrap());
        let wanted: Vec<Lead> = var("HOURS").split(',').map(|hours| Lead::minutes((hours.parse::<f64>().unwrap() * 60.0) as u16)).collect();
        let (client, shared, model) = (Client::patient(), Shared::default(), MODELS[id]);
        let out = |run: &Run| {
            let list = from_hosts(id, |host| pages(&address(host, &model.listing(*run)), |url| client.text(url))).unwrap();
            let out: Vec<Lead> = list.iter().flat_map(|xml| tags(xml, "Key")).flat_map(|key| leads(model, *run, key)).collect();
            wanted.iter().all(|lead| out.contains(lead))
        };
        let fine = std::env::var("FINE").is_ok();
        let run = started(model, now_ms()).take(12).map(|run| Run { fine, ..run }).find(out).expect("a run with these hours");
        for lead in wanted {
            let frame = Frame { model: id, field, run, lead };
            shared.plan().wanted = vec![frame];
            let start = Instant::now();
            let picture = fetch(&client, &shared, &frame).unwrap().unwrap();
            println!("{} {field:?} +{lead} in {:.1?}", model.id(), start.elapsed());
            let value = |code: &u16| [field.read(*code).map_or(f32::NAN, |read| read.0), 0.0];
            let bytes: Vec<u8> = picture.codes.iter().flat_map(value).flat_map(f32::to_le_bytes).collect();
            std::fs::write(format!("{}/{}-{}-{}-{field:?}.f32", var("OUT"), model.id(), run.stamp("%Y%m%d%H"), lead.to_string().replace(':', "")), bytes).unwrap();
        }
    }
}
