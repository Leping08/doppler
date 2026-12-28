//! Finds out which runs are out, and fetches the times on show and those about to be.
//!
//! One thread lists runs. A few more fetch fields, always the most wanted first, and give one up as soon as nobody
//! wants it. All of them let the radar's and the warnings' requests go first, and none do anything unless a forecast is
//! on show.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use rune::AppHandle;

use super::downloads::{Contents, Downloads, Files, Read, Totals, starts_at};
use super::ensemble::Counted;
use super::field::Field;
use super::picture::{Picture, assemble_since};
use super::runs::Fault;
use super::{HOUR_MS, Lead, MODELS, Model, Piece, Run};
use crate::feed::tags;
use crate::net::{Client, Result, is_missing, is_passing};
use crate::recovery::{Connection, Woke, now_ms, retry_after};
use crate::{State, threads};

const FETCHERS: usize = 5;
/// Between looks for hours of a run that's still coming out, and for the next run once it's all out.
const LOOK: Duration = Duration::from_secs(60);
const LOOK_LATER: Duration = Duration::from_secs(5 * 60);
/// One of the runs before isn't listed again within this. The map may ask twice while an answer is on its way.
const JUST_LISTED: Duration = Duration::from_secs(60);
/// More than any field takes, so that a bad list of contents can't ask for the whole file.
const MOST_BYTES: u64 = 24 << 20;

/// One field at one time in a run. `model` is its place in [`MODELS`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame {
    pub model: usize,
    pub field: Field,
    pub run: Run,
    pub lead: Lead,
    /// When a total begins, which is the run's start unless it's set beside a newer run's. It's always that for other fields.
    pub since: Lead,
}

/// The times in a run that are ready to read, in order.
#[derive(Clone, Debug, PartialEq)]
pub struct Listed {
    pub run: Run,
    pub leads: Vec<Lead>,
}

/// How far a look for runs has come.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Looked {
    /// There may be older ones yet.
    SoFar,
    Through,
}

pub enum Update {
    /// The runs of a model worth showing, newest first, and whether that's all of them.
    Runs(usize, Vec<Listed>, Looked),
    /// Both models' runs have been looked through for those that started together.
    Matched([usize; 2]),
    /// A model's servers can't be reached. The feed keeps trying.
    Offline(usize),
    Got(Frame, Arc<Picture>),
    /// What there is of a run that was asked about by itself, which may be nothing.
    Past(usize, Listed),
    /// It's missing or damaged on every server.
    Bad(Frame, Fault),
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
    /// See what there is of these runs, each of a model, instead of any asked about before.
    Past(Vec<(usize, Run)>),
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
            self.shared.totals.iter().filter_map(|totals| totals.try_lock().ok()).for_each(|mut totals| totals.clear());
        }
        self.shared.plan().wanted = frames;
        self.shared.changed.notify_all();
    }

    /// Looks for these runs in turn, whichever are kept up with.
    pub fn look_back(&self, runs: Vec<(usize, Run)>) {
        self.asks.send(Ask::Past(runs)).ok();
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

    /// One that only notes which runs it's to look for.
    #[cfg(test)]
    pub fn noting() -> (Self, impl Fn() -> Vec<Vec<(usize, Run)>>) {
        let (asks, heard) = mpsc::channel();
        let looks = move || heard.try_iter().filter_map(|ask| if let Ask::Past(runs) = ask { Some(runs) } else { None }).collect();
        (Self { asks, shared: Arc::default() }, looks)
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
    threads::start("forecast runs", move || keep_listing(&heard, &renewed, lister));
    for i in 0..FETCHERS {
        let (publish, shared) = (publish(app.clone()), shared.clone());
        threads::start(format!("forecast {i}"), move || keep_fetching(&shared, publish));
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
pub fn started(model: &dyn Model, now_ms: i64) -> impl Iterator<Item = Run> {
    const DAY_MS: i64 = 24 * HOUR_MS;
    let today = now_ms.div_euclid(DAY_MS);
    let starts = model.runs();
    (0..)
        .flat_map(move |back| starts.iter().rev().map(move |hour| Run::new((today - back) * DAY_MS + *hour as i64 * HOUR_MS)))
        .filter(move |run| run.ms <= now_ms)
}

/// The times that a listed file shows are ready to read.
pub fn leads(model: &dyn Model, run: Run, key: &str) -> Vec<Lead> {
    // HRRR has quarters for the start itself, and a name could hold any number.
    let is_known = |hour: &u16| model.hours(run).contains(hour);
    let quarters = model.listed_quarters(run, key).filter(is_known).into_iter().flat_map(Lead::quarters_before);
    model.listed_hours(run, key).into_iter().filter(is_known).map(Lead::hours).chain(quarters).collect()
}

/// Whether the run after this one should have been out for a while.
pub fn is_late(model: &dyn Model, newest: Run, now_ms: i64) -> bool {
    const LEEWAY_MINUTES: i64 = 60;
    let next = started(model, now_ms).take_while(|run| run.ms > newest.ms).last();
    next.is_some_and(|run| (now_ms - run.ms) / 60_000 > model.ready_minutes(run) + LEEWAY_MINUTES)
}

/// Whether nothing of a run's files is out yet.
pub fn is_too_soon(model: &dyn Model, run: Run, now_ms: i64) -> bool {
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

/// Puts what a listing shows of a run in order, without what the model never has.
fn known_of(model: &dyn Model, run: Run, mut leads: Vec<Lead>) -> Listed {
    let all = model.leads(run);
    leads.retain(|lead| all.contains(lead));
    leads.sort();
    leads.dedup();
    Listed { run, leads }
}

/// Finds the runs worth showing: the newest, those that cover hours it doesn't yet, and always one more to fall back on.
/// Where a run has finer files, those come before its others, which fill in until they're all out.
/// `known` holds those found before, and `also` starts of more that are wanted if they're there. Says how long until it's worth
/// looking again.
fn look(
    model: &dyn Model,
    known: &mut Vec<Listed>,
    also: &[Run],
    now_ms: i64,
    mut list: impl FnMut(Run) -> Result<Vec<Lead>>,
    mut tell: impl FnMut(&[Listed], Looked),
) -> Result<Duration> {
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
                    let listed = known_of(model, run, list(run)?);
                    waiting |= listed.leads.len() < leads.len() && is_newest;
                    listed
                }
            };
            if listed.leads.is_empty() {
                break;
            }
            found.insert(before, listed);
        }
        // Told of together, as the finer files may lack a field that the others have.
        if first_time && found.len() > before {
            tell(&found, Looked::SoFar);
        }
    }
    tell(&found, Looked::Through);
    *known = found;
    Ok(if waiting || known.is_empty() { LOOK } else { LOOK_LATER })
}

/// The times of a run that are out.
fn list(client: &Client, model: usize, run: Run) -> Result<Vec<Lead>> {
    from_hosts(model, |host| {
        let (first, model) = (address(host, &MODELS[model].listing(run)), MODELS[model]);
        Ok(pages(&first, |url| client.text(url))?.iter().flat_map(|xml| tags(xml, "Key")).flat_map(|key| leads(model, run, key)).collect())
    })
}

fn keep_listing(asks: &Receiver<Ask>, shared: &Shared, publish: impl Fn(Update)) {
    const IDLE: Duration = Duration::from_secs(3600);
    let mut connection = Connection::patient_unnamed();
    let mut following: Vec<usize> = Vec::new();
    let mut known: Vec<Vec<Listed>> = vec![Vec::new(); MODELS.len()];
    // The runs of the model beside it that each was last looked through for.
    let mut sought: Vec<Vec<Run>> = vec![Vec::new(); MODELS.len()];
    // When it's worth looking at each model again, and its failures in a row.
    let mut due: Vec<Option<Instant>> = vec![None; MODELS.len()];
    let mut failures = vec![0; MODELS.len()];
    let mut matched = false;
    // The runs to look for by themselves, those that were a moment ago, and how that's going.
    let mut past: Vec<(usize, Run)> = Vec::new();
    let mut just_listed: Vec<((usize, Run), Instant)> = Vec::new();
    let mut trouble = Trouble::default();
    loop {
        // The first of a pair takes another turn, once it's known when the second's runs started.
        let turns: Vec<usize> = following.iter().chain(following.get(1).and(following.first())).copied().collect();
        for id in turns {
            let model = MODELS[id];
            let started: Vec<Run> = following
                .iter()
                .filter(|other| **other != id)
                .flat_map(|other| &known[*other])
                .map(|listed| Run::new(listed.run.ms))
                .filter(|run| model.runs().contains(&run.hour()))
                .collect();
            let more = started.iter().any(|run| !sought[id].contains(run) && !known[id].iter().any(|listed| listed.run.ms == run.ms));
            // One that can't be reached is still left alone for a while.
            if due[id].is_some_and(|at| at > Instant::now()) && (!more || failures[id] > 0) {
                continue;
            }
            let pause = match look(
                model,
                &mut known[id],
                &started,
                now_ms(),
                |run| list(&connection.client, id, run),
                |found, looked| publish(Update::Runs(id, found.to_vec(), looked)),
            ) {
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
        just_listed.retain(|listed| listed.1.elapsed() < JUST_LISTED);
        past.retain(|asked| !just_listed.iter().any(|listed| listed.0 == *asked));
        // One at a time, so that another choice is heard in between.
        if let Some(&(id, run)) = past.first().filter(|_| trouble.resume.is_none_or(|at| at <= Instant::now())) {
            match list(&connection.client, id, run) {
                Ok(leads) => {
                    trouble = Trouble::default();
                    just_listed.push((past.remove(0), Instant::now()));
                    publish(Update::Past(id, known_of(MODELS[id], run, leads)));
                }
                Err(error) => {
                    eprintln!("forecast: {} run {}: {error}", MODELS[id].name(), run.stamp("%Y%m%d%H"));
                    trouble.failures += 1;
                    trouble.resume = Some(Instant::now() + retry_after(trouble.failures));
                    publish(Update::Offline(id));
                }
            }
        }
        let next_past = (!past.is_empty()).then(|| trouble.resume.unwrap_or_else(Instant::now));
        let pause = following.iter().filter_map(|id| due[*id]).chain(next_past).map(|at| at.saturating_duration_since(Instant::now())).min().unwrap_or(IDLE);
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
                Ask::Past(runs) => past = runs,
                Ask::Again => {
                    connection.reconnect();
                    failures.fill(0);
                    due.fill(None);
                    trouble = Trouble::default();
                }
            }
        }
    }
}

// ---- pictures

fn keep_fetching(shared: &Shared, publish: impl Fn(Update)) {
    let (mut client, mut made) = (Client::patient_unnamed(), 0);
    loop {
        let (frame, renewed) = shared.take();
        if renewed != made {
            (client, made) = (Client::patient_unnamed(), renewed);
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
                    publish(Update::Bad(frame, if is_missing(&*error) { Fault::Missing } else { Fault::Damaged }));
                }
            }
        }
    }
}

/// A frame from its model's servers. `None` once it's no longer wanted.
fn fetch(client: &Client, shared: &Shared, frame: &Frame) -> Result<Option<Picture>> {
    let &Frame { model: id, field, run, lead, since } = frame;
    let (model, wanted) = (MODELS[id], || shared.wants(frame));
    from_hosts(id, |host| {
        let read = |path: &str, pieces: &[Piece]| {
            let url = address(host, path);
            shared.downloads.read(&url, pieces, |from, to| client.range_while(&url, from, to, MOST_BYTES, wanted))
        };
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
            read: &|lead, pieces| read(&model.file(run, lead, field), pieces),
        };
        let beside = || {
            let Some([file, contents]) = model.beside(run, lead, field).filter(|_| wanted()) else { return Ok(Some(Vec::new())) };
            let url = address(host, &contents);
            let pieces = model.find_beside(&shared.contents.get(client, &url)?, run, lead, field).inspect_err(|_| shared.contents.forget(&url))?;
            read(&file, &pieces)
        };
        let picture = || {
            let Some(mut pieces) = beside()? else { return Ok(None) };
            let Some(own) = files.gather(frame, &shared.totals[id])? else { return Ok(None) };
            pieces.extend(own);
            // One that doesn't come in parts that begin then has what fell before taken away.
            let mut before = None;
            if since > Lead::START && !starts_at(&pieces, run.at(since)) {
                before = files.gather(&Frame { lead: since, since: Lead::START, ..*frame }, &shared.totals[id])?;
                if before.is_none() {
                    return Ok(None);
                }
            }
            let _turn = shared.unpacking.lock().unwrap_or_else(|e| e.into_inner());
            if !wanted() {
                return Ok(None);
            }
            // What's taken away from a total has to be of as many forecasts as the rest, so both are looked at.
            let forecasts = Counted::new(model, field);
            let unpacked = |read: Read| read.into_iter().map(|(part, data)| forecasts.check((part, data.read()?)));
            let picture = assemble_since(field, run, [since, lead], unpacked(pieces), before.map(unpacked))?;
            Ok(Some(forecasts.sign(picture)))
        };
        // The next try reads damaged ones again.
        picture().inspect_err(|_| shared.downloads.clear())
    })
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use super::*;

    const DAY: i64 = 20_800 * 24 * HOUR_MS;

    fn run(hour: i64) -> Run {
        Run::new(DAY + hour * HOUR_MS)
    }

    fn model(id: &str) -> usize {
        MODELS.iter().position(|model| model.id() == id).unwrap()
    }

    fn frame(field: Field, hour: u16) -> Frame {
        Frame { model: 0, field, run: run(12), lead: Lead::hours(hour), since: Lead::START }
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
        let pause = look(hrrr, known, &[], now_ms, list, |found, _| *told.borrow_mut() = found.to_vec()).unwrap();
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
        let pause = look(euro, &mut Vec::new(), &[], now, list, |found, _| told = found.to_vec()).unwrap();
        assert_eq!(
            told.iter().map(|l| (l.run, l.leads.last().unwrap().in_hours())).collect::<Vec<_>>(),
            [(run(12), 30), (run(6).finer(), 144), (run(6), 144), (run(0).finer(), 360), (run(0), 360)]
        );
        assert_eq!(pause, LOOK, "the rest is on its way");
        assert!(!is_late(euro, run(12), now));
    }

    #[test]
    fn a_run_that_started_with_another_models_is_found_however_far_back() {
        let (hrrr, now) = (MODELS[model("hrrr")], run(23).ms);
        let listed = |also: &[Run]| {
            let mut told = Vec::new();
            look(hrrr, &mut Vec::new(), also, now, |r| Ok(hrrr.leads(r)), |found, _| told = found.iter().map(|l| l.run).collect()).unwrap();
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
                Ok(euro
                    .leads(r)
                    .into_iter()
                    .take(if r == run(12).finer() {
                        fine
                    } else if r > run(12) {
                        0
                    } else {
                        99
                    })
                    .collect())
            };
            let pause = look(euro, &mut Vec::new(), &[], now, list, |found, _| told = found.to_vec()).unwrap();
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
        let list = |r: Run| {
            Ok(gfs
                .leads(r)
                .into_iter()
                .take(if r == run(12).finer() {
                    19
                } else if r == run(12) {
                    20
                } else {
                    999
                })
                .collect())
        };
        let tell = |found: &[Listed], _| {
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
        assert!(look(hrrr, &mut Vec::new(), &[], now, |_| Err("no answer".into()), |_, _| panic!("there's nothing to tell")).is_err());
    }

    #[test]
    fn a_new_run_with_only_past_hours_out_is_not_the_last_word() {
        // At 14:55 only the first quarters of 14Z are out, and they've all come.
        let (hrrr, now) = (MODELS[model("hrrr")], run(14).ms + 55 * 60_000);
        let mut told = Vec::new();
        let list = |r: Run| Ok(hrrr.leads(r).into_iter().take(if r == run(14) { 3 } else { 999 }).collect());
        look(hrrr, &mut Vec::new(), &[], now, list, |found, looked| {
            told.push((found.iter().any(|l| l.leads.iter().any(|lead| l.run.at(*lead) > now)), looked))
        })
        .unwrap();
        assert_eq!((told[0], told[told.len() - 1]), ((false, Looked::SoFar), (true, Looked::Through)));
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

    /// Fetches totals as the app does, a few hours in a row so that each is carried on from the last, and writes them out to set
    /// beside another decoder's: `MODEL=nbm FIELD=snowfall HOURS=54,60 OUT=/tmp cargo test feed_answers -- --ignored`. A field of
    /// `all` is every one the model has. They're from the finer files if `FINE` is set, from the run `RUNS_BACK` before the newest,
    /// and count from `SINCE` hours after its start. Where the wind blows from, and what lines follow, go in files beside them.
    #[test]
    #[ignore = "asks the models' servers"]
    fn feed_answers() {
        let var = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("{name} isn't set"));
        let (id, named) = (model(&var("MODEL")), var("FIELD"));
        let fields: Vec<Field> =
            MODELS[id].fields().iter().copied().filter(|field| named == "all" || serde_json::to_value(field).unwrap() == named.as_str()).collect();
        let wanted: Vec<Lead> = var("HOURS").split(',').map(|hours| Lead::minutes((hours.parse::<f64>().unwrap() * 60.0) as u16)).collect();
        let (client, shared, model) = (Client::patient_unnamed(), Shared::default(), MODELS[id]);
        let out = |run: &Run| {
            let out = list(&client, id, *run).unwrap();
            wanted.iter().all(|lead| out.contains(lead))
        };
        let fine = std::env::var("FINE").is_ok();
        let number = |name: &str| std::env::var(name).map_or(0, |number| number.parse::<u16>().unwrap());
        let since = Lead::hours(number("SINCE"));
        let run =
            started(model, now_ms()).take(24).map(|run| Run { fine, ..run }).filter(out).nth(number("RUNS_BACK") as usize).expect("a run with these hours");
        for (field, lead) in fields.iter().flat_map(|field| wanted.iter().map(|lead| (*field, *lead))).filter(|(field, lead)| model.has(run, *lead, *field)) {
            let frame = Frame { model: id, field, run, lead, since };
            shared.plan().wanted = vec![frame];
            let start = Instant::now();
            let picture = fetch(&client, &shared, &frame).unwrap().unwrap();
            println!("{} {} {field:?} {since} to {lead} of {:?} in {:.1?}", model.id(), run.stamp("%Y%m%d%H"), picture.members, start.elapsed());
            let value = |code: &u16| [field.read(*code).map_or(f32::NAN, |read| read.0), 0.0];
            let write = |what: &str, values: Vec<f32>| {
                let bytes: Vec<u8> = values.into_iter().flat_map(f32::to_le_bytes).collect();
                std::fs::write(
                    format!("{}/{}-{}-{}-{field:?}{what}.f32", var("OUT"), model.id(), run.stamp("%Y%m%d%H"), format!("{since}-{lead}").replace(':', "")),
                    bytes,
                )
                .unwrap();
            };
            write("", picture.codes.iter().flat_map(value).collect());
            if !picture.bearings.is_empty() {
                write("-from", picture.bearings.iter().map(|from| *from as f32 / 256.0 * 360.0).collect());
            }
            if let Some(lines) = picture.isobars {
                write(&format!("-lines-{}-{}", lines.cols, lines.every), lines.smooth);
            }
        }
    }
}
