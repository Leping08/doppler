//! How a forecast changed from one run of its model to the next: an older run on show, a step to the run before or after, and
//! all of them played from the oldest to the newest.
//!
//! The time on show stays put and only the run changes. A run that has nothing for that time is passed over and says why, and
//! never gives way to another unsaid. Totals all begin when the newest run did, or a longer one would only look wetter. What's
//! newest is settled when it's left, so runs that come out meanwhile move nothing on show.
//!
//! Older runs are only for a single map: in two halves, which of them moved would be a riddle.

use std::collections::BTreeMap;
use std::sync::Arc;

use super::feed::{Frame, Listed, is_too_soon, started};
use super::field::Field;
use super::picture::Picture;
use super::view::{Forecast, Source, Step};
use super::{HOUR_MS, Lead, MODELS, Run};
use crate::State;
use crate::compare::Side;
use crate::playback::Way;
use crate::recovery::now_ms;

/// Runs to go through for one time, the newest among them.
pub const MOST: usize = 10;
/// How long playing rests on each, in seconds.
pub const RUN_SECONDS: f64 = 0.8;
/// A run that wasn't all out is looked at again after this.
const LOOK_AGAIN_MS: i64 = 5 * 60_000;

/// Why a file has no picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    /// It isn't on any of the servers.
    Missing,
    Damaged,
}

/// Why a run has nothing to show for a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// None of it is on the servers, which keep some models for only a few days.
    Gone,
    /// It's there without this time.
    Lacks,
    Damaged,
    /// Its total can't be counted from when the newest run's begins, in Unix milliseconds.
    NoTotalFrom(i64),
    /// Its rate is the average of other hours.
    OtherHours,
    /// All its hours have passed.
    Over,
}

/// A run that should have a time, and what it has for it: `None` until its files have been looked for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stand {
    /// When the run started.
    pub ms: i64,
    pub has: Option<Result<Source, Why>>,
}

impl Stand {
    /// It's known to have nothing for the time.
    fn is_ruled_out(&self) -> bool {
        matches!(self.has, Some(Err(_)))
    }
}

/// Word of a run, and when that came.
struct Heard {
    model: usize,
    listed: Listed,
    at_ms: i64,
}

/// The run on show in place of the newest.
struct Chosen {
    ms: i64,
    /// The newest runs as they were when they were left.
    newest: Vec<Listed>,
}

/// What a step or playing moves through.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Through {
    #[default]
    Hours,
    /// The runs that have the time on show.
    Runs,
}

#[derive(Default)]
pub struct Older {
    chosen: Option<Chosen>,
    pub(super) through: Through,
    /// Playing the runs waits for the oldest one's picture, with what was on show still there.
    pub(super) starting: bool,
    /// Playing the runs was paused part of the way.
    paused: bool,
    /// Steps still to take, back in time if negative, once it's known which runs there are.
    steps: i32,
    /// The list of runs is open in its card.
    pub listing: bool,
    /// Every run there has been word of.
    heard: Vec<Heard>,
    /// What the feed was last told to look for.
    asked: Vec<(usize, Run)>,
}

impl Older {
    /// A step or playing was asked for and has yet to begin.
    pub fn is_waiting(&self) -> bool {
        self.starting || self.steps != 0
    }

    /// It isn't known yet which runs there are.
    pub fn is_looking(&self) -> bool {
        self.steps != 0 || !self.asked.is_empty()
    }
}

/// All the times that runs are meant to have, worked out once for a whole timeline.
type Schedules = Vec<(Run, Vec<Lead>)>;

/// When the average that a rate is begins: at the time its run has before.
fn average_begins(model: usize, from: Source, schedules: &mut Schedules) -> i64 {
    let at = schedules.iter().position(|(run, _)| *run == from.run).unwrap_or_else(|| {
        schedules.push((from.run, MODELS[model].leads(from.run)));
        schedules.len() - 1
    });
    let leads = &schedules[at].1;
    let before = leads.partition_point(|lead| *lead < from.lead).checked_sub(1);
    from.run.at(before.map_or(Lead::START, |i| leads[i]))
}

/// What a run's files have of a field at a moment.
fn source_at(model: usize, listed: &Listed, field: Field, at: i64) -> Option<Source> {
    let lead = listed.run.lead_to(at)?;
    (listed.leads.binary_search(&lead).is_ok() && MODELS[model].has(listed.run, lead, field)).then(|| Source::new(listed.run, lead))
}

impl Forecast {
    // ---- what's on show

    /// The start of the run that was chosen, and `None` while each hour comes from the newest that has it.
    pub fn chosen_run(&self) -> Option<i64> {
        self.older.chosen.as_ref().map(|chosen| chosen.ms)
    }

    /// The same, if a newer run has the time on show. Playing the runs ends on one that none is newer than.
    pub fn older_run(&self, now_ms: i64) -> Option<i64> {
        let chosen = self.chosen_run()?;
        let is_newest = || self.time_on_show(now_ms).and_then(|at| self.newest_at(at)).is_some_and(|newest| newest.run.ms <= chosen);
        (!(self.goes_by_runs() && is_newest())).then_some(chosen)
    }

    /// The run that a half is on, even if it has nothing for the time.
    pub fn run_in(&self, side: Side, step: &Step) -> Option<Run> {
        self.source_in(side, step).map(|from| from.run).or(self.chosen_run().map(Run::new))
    }

    /// The run that a half is meant to be on, whichever's picture is up. An older one that was chosen is kept to even at a time
    /// that it has nothing for.
    pub fn run_meant(&self, side: Side, step: &Step) -> Option<Run> {
        step.source(side).map(|from| from.run).or(self.chosen_run().map(Run::new))
    }

    /// It's runs that go by, played or in steps, rather than hours.
    pub fn goes_by_runs(&self) -> bool {
        self.older.through == Through::Runs
    }

    pub fn plays_runs(&self) -> bool {
        self.is_playing() && self.goes_by_runs()
    }

    /// Pictures must be from the very run they're said to be, or going through the runs would show some twice.
    pub(super) fn is_exact(&self) -> bool {
        self.older.chosen.is_some() || self.goes_by_runs()
    }

    fn newest_runs(&self) -> &[Listed] {
        self.older.chosen.as_ref().map_or(self.runs[self.model].as_slice(), |chosen| &chosen.newest)
    }

    /// What the newest run with a time has for it, which the others are set beside.
    pub fn newest_at(&self, at: i64) -> Option<Source> {
        let field = self.field();
        let is_live = self.older.chosen.is_none();
        self.newest_runs()
            .iter()
            .filter_map(|listed| source_at(self.model, listed, field, at))
            .find(|from| !is_live || self.fault(&self.frame(self.model, *from)).is_none())
    }

    /// When the run that a time comes from started: the one that was chosen, or else the newest that has it.
    pub fn run_on_show(&self, at: i64) -> Option<i64> {
        self.chosen_run().or(self.newest_at(at).map(|newest| newest.run.ms))
    }

    // ---- one run

    /// The files a run may have by now, the finer first.
    fn files(&self, ms: i64, now_ms: i64) -> impl Iterator<Item = Run> {
        let (run, model) = (Run::new(ms), MODELS[self.model]);
        [run.finer(), run].into_iter().filter(move |run| !run.fine || !is_too_soon(model, *run, now_ms))
    }

    fn listed(&self, run: Run) -> Option<&Listed> {
        let heard = self.older.heard.iter().filter(|heard| heard.model == self.model).map(|heard| &heard.listed);
        heard.chain(&self.runs[self.model]).find(|listed| listed.run == run)
    }

    /// Whether a run is meant to have a field at a moment.
    fn should_have(&self, ms: i64, field: Field, at: i64) -> bool {
        let (model, run) = (MODELS[self.model], Run::new(ms));
        run.lead_to(at)
            .is_some_and(|lead| model.leads(run).binary_search(&lead).is_ok() && (model.has(run, lead, field) || model.has(run.finer(), lead, field)))
    }

    /// Where a run's total begins so that it's for the same hours as the newest run's. Other fields begin with the run, but an
    /// average must be of the same hours too.
    fn beside_newest(&self, listed: &Listed, mut from: Source, field: Field, schedules: &mut Schedules) -> Result<Source, Why> {
        if !field.is_total() && field != Field::Rate {
            return Ok(from);
        }
        let Some(newest) = self.newest_at(from.run.at(from.lead)) else { return Ok(from) };
        if field == Field::Rate {
            let mut begins = |from: Source| average_begins(self.model, from, schedules);
            return if begins(newest) == begins(from) { Ok(from) } else { Err(Why::OtherHours) };
        }
        let start = newest.run.ms;
        if start != from.run.ms {
            from.since = source_at(self.model, listed, field, start).ok_or(Why::NoTotalFrom(start))?.lead;
        }
        Ok(from)
    }

    /// What a run has for a moment, or why it has nothing. `None` until its files have been looked for.
    pub fn stand(&self, ms: i64, at: i64, now_ms: i64) -> Option<Result<Source, Why>> {
        let field = self.field();
        if self.listed(Run::new(ms))?.leads.is_empty() {
            return Some(Err(Why::Gone));
        }
        let mut files: Vec<&Listed> = Vec::new();
        for run in self.files(ms, now_ms) {
            files.push(self.listed(run)?);
        }
        let mut why = Why::Lacks;
        for found in files.into_iter().filter_map(|listed| self.found_in(listed, field, at)) {
            match found {
                Ok(from) => return Some(Ok(from)),
                Err(reason) => why = reason,
            }
        }
        Some(Err(why))
    }

    /// What one of a run's files has for a moment, or why that can't be shown. `None` if it lacks that moment.
    fn found_in(&self, listed: &Listed, field: Field, at: i64) -> Option<Result<Source, Why>> {
        let from = source_at(self.model, listed, field, at)?;
        let from = self.beside_newest(listed, from, field, &mut Schedules::new());
        Some(from.and_then(|from| match self.fault(&self.frame(self.model, from)) {
            None => Ok(from),
            Some(Fault::Missing) => Err(Why::Gone),
            Some(Fault::Damaged) => Err(Why::Damaged),
        }))
    }

    /// The hours a chosen run has for itself. The one on show stays even if the run has nothing for it, to say so.
    pub(super) fn own_steps(&self, ms: i64, now_ms: i64) -> Vec<Step> {
        let field = self.field();
        let mut own: BTreeMap<i64, Option<Source>> = BTreeMap::new();
        let mut schedules = Schedules::new();
        for listed in self.files(ms, now_ms).filter_map(|run| self.listed(run)) {
            for at in listed.leads.iter().map(|lead| listed.run.at(*lead)).filter(|at| *at > now_ms) {
                let from = source_at(self.model, listed, field, at)
                    .filter(|_| !own.contains_key(&at))
                    .and_then(|from| self.beside_newest(listed, from, field, &mut schedules).ok());
                if let Some(from) = from.filter(|from| self.fault(&self.frame(self.model, *from)).is_none()) {
                    own.insert(at, Some(from));
                }
            }
        }
        if let Some(at) = self.at.filter(|at| *at > now_ms && self.should_have(ms, field, *at)) {
            own.entry(at).or_insert(None);
        }
        own.into_iter().map(|(ms, from)| Step { ms, from: [from, None] }).collect()
    }

    // ---- the runs for one time

    /// The runs that should have a time, newest first: as far back as the model's runs reach it, up to a limit.
    pub fn stands(&self, at: i64, now_ms: i64) -> Vec<Stand> {
        let (model, field) = (MODELS[self.model], self.field());
        let mut starts: Vec<i64> = Vec::new();
        if let Some(newest) = self.newest_at(at) {
            let reach = model.furthest() as i64 * HOUR_MS;
            let near = started(model, now_ms).map(|run| run.ms).skip_while(|ms| *ms > newest.run.ms).take_while(|ms| at - ms <= reach);
            starts.extend(near.filter(|ms| self.should_have(*ms, field, at)).take(MOST));
        }
        // From another time it may be further back than these.
        if let Some(chosen) = self.chosen_run().filter(|chosen| !starts.contains(chosen)) {
            starts.push(chosen);
            starts.sort_by(|a, b| b.cmp(a));
        }
        starts.into_iter().map(|ms| Stand { ms, has: self.stand(ms, at, now_ms) }).collect()
    }

    /// The runs that the user wants to know about. Nobody else's are worth asking the servers for.
    fn sought(&self, at: i64, list_shows: bool, now_ms: i64) -> Vec<Stand> {
        let mut stands = self.stands(at, now_ms);
        if !(list_shows && self.older.listing || self.older.steps != 0 || self.goes_by_runs()) {
            stands.retain(|stand| Some(stand.ms) == self.chosen_run());
        }
        stands
    }

    /// The runs to look for, newest first: those there's no word of, or that weren't all out a while ago.
    fn to_look_for(&self, list_shows: bool, now_ms: i64) -> Vec<(usize, Run)> {
        let Some(at) = self.time_on_show(now_ms).filter(|_| self.on && self.beside.is_none()) else { return Vec::new() };
        let mut sought = Vec::new();
        for stand in self.sought(at, list_shows, now_ms) {
            // A run that isn't there has no finer files either.
            let is_gone = self.listed(Run::new(stand.ms)).is_some_and(|listed| listed.leads.is_empty());
            let mut files: Vec<Run> = self.files(stand.ms, now_ms).filter(|run| !(run.fine && is_gone)).collect();
            files.reverse();
            sought.extend(files.into_iter().filter(|run| !self.is_known(*run, now_ms)).map(|run| (self.model, run)));
        }
        sought
    }

    /// Whether there's no need to look for a run: the feed keeps up with it by itself, or there was word of all of it, or of some
    /// just now.
    fn is_known(&self, run: Run, now_ms: i64) -> bool {
        let is_whole = |listed: &Listed| listed.leads.len() == MODELS[self.model].leads(run).len();
        self.runs[self.model].iter().any(|listed| listed.run == run)
            || self
                .older
                .heard
                .iter()
                .any(|heard| heard.model == self.model && heard.listed.run == run && (now_ms - heard.at_ms < LOOK_AGAIN_MS || is_whole(&heard.listed)))
    }

    /// Where the run on show comes among those that have its time, from the oldest, and how many there are.
    pub fn run_position(&self, now_ms: i64) -> Option<(usize, usize)> {
        let at = self.time_on_show(now_ms)?;
        let stands = self.stands(at, now_ms);
        let on_show = self.run_on_show(at)?;
        if stands.iter().any(|stand| stand.has.is_none()) {
            return None;
        }
        let have: Vec<i64> = stands.iter().rev().filter(|stand| matches!(stand.has, Some(Ok(_)))).map(|stand| stand.ms).collect();
        Some((have.iter().position(|ms| *ms == on_show)? + 1, have.len()))
    }

    /// There may be a run before the one on show with its time.
    pub fn may_have_older(&self, now_ms: i64) -> bool {
        let Some(at) = self.time_on_show(now_ms) else { return false };
        let Some(on_show) = self.run_on_show(at) else { return false };
        self.stands(at, now_ms).iter().any(|stand| stand.ms < on_show && !stand.is_ruled_out())
    }

    /// What playing and loading go through, in order, and where in that the map is.
    pub(super) fn reel(&self, now_ms: i64) -> (Vec<Step>, usize) {
        let steps = self.steps(now_ms);
        let index = self.index(&steps);
        let Some(at) = steps.get(index).map(|step| step.ms).filter(|_| self.goes_by_runs()) else { return (steps, index) };
        let runs: Vec<Step> = self.stands(at, now_ms).iter().rev().filter_map(|stand| Some(Step::alone(Side::Left, at, stand.has?.ok()?))).collect();
        let on_show = self.chosen_run().unwrap_or(i64::MAX);
        let before = runs.partition_point(|step| step.source(Side::Left).is_some_and(|from| from.run.ms < on_show));
        let index = if self.older.starting { 0 } else { before.min(runs.len().saturating_sub(1)) };
        (runs, index)
    }

    /// The timeline to draw. While the runs play it's the newest's, so that only the map moves.
    pub fn timeline(&self, now_ms: i64) -> Vec<Step> {
        match &self.older.chosen {
            Some(chosen) if self.plays_runs() => {
                self.newest_of(self.model, &chosen.newest, now_ms).into_iter().map(|(ms, from)| Step::alone(Side::Left, ms, from)).collect()
            }
            _ => self.steps(now_ms),
        }
    }

    // ---- moving from run to run

    /// Shows a run's forecast for a moment, or the newest if that's the one.
    pub(super) fn show_run(&mut self, ms: i64, at: i64, now_ms: i64) {
        let is_newest = self.newest_at(at).is_some_and(|newest| newest.run.ms == ms);
        self.at = Some(at);
        if is_newest && !self.is_playing() {
            return self.forget_run(now_ms);
        }
        let newest = self.older.chosen.take().map_or_else(|| self.settled_runs(), |chosen| chosen.newest);
        self.older.chosen = Some(Chosen { ms, newest });
    }

    /// The newest runs without the hours that couldn't be read, since what's newest at each is settled as they're left.
    fn settled_runs(&self) -> Vec<Listed> {
        let field = self.field();
        let can_be_read = |run: Run, lead: Lead| self.fault(&Frame { model: self.model, field, run, lead, since: Lead::START }).is_none();
        let settled = |listed: &Listed| Listed { run: listed.run, leads: listed.leads.iter().copied().filter(|lead| can_be_read(listed.run, *lead)).collect() };
        self.runs[self.model].iter().map(settled).collect()
    }

    /// Goes back to the newest run for each hour, with nothing left of the older ones but what's known of them.
    pub(super) fn forget_run(&mut self, now_ms: i64) {
        (self.older.chosen, self.older.through) = (None, Through::Hours);
        (self.older.starting, self.older.paused, self.older.steps) = (false, false, 0);
        // The first hour goes on with the clock, as it does before any is chosen. Until it's known which that is, the time stays.
        let steps = self.steps(now_ms);
        self.at = self.at.filter(|_| steps.is_empty() || self.index(&steps) > 0);
    }

    /// Leaves off playing the runs, on the one that's on show.
    pub(super) fn rest_on_run(&mut self, now_ms: i64) {
        self.older.starting = false;
        if self.goes_by_runs() && self.older_run(now_ms).is_none() {
            self.forget_run(now_ms);
        }
        self.older.paused = self.older.chosen.is_some();
    }

    /// From now on it's hours that go by, of whichever run is on show.
    pub(super) fn go_by_hours(&mut self, now_ms: i64) {
        self.rest_on_run(now_ms);
        (self.older.through, self.older.paused, self.older.steps) = (Through::Hours, false, 0);
    }

    /// Takes the steps asked for, as far as it's known which runs there are. Says whether there was none to go back to.
    fn take_steps(&mut self, now_ms: i64) -> bool {
        while self.older.steps != 0 {
            let Some(at) = self.time_on_show(now_ms) else { return false };
            let Some(on_show) = self.run_on_show(at) else { return false };
            let goes_back = self.older.steps < 0;
            let Some(next) = self.next_run(on_show, goes_back, at, now_ms) else {
                self.older.steps = 0;
                if !goes_back || self.older.chosen.is_none() {
                    self.forget_run(now_ms);
                }
                return goes_back;
            };
            if next.has.is_none() {
                return false;
            }
            self.older.steps -= self.older.steps.signum();
            self.show_run(next.ms, at, now_ms);
        }
        false
    }

    /// The nearest run before or after another for a time. Those with nothing for it are passed over, but one that hasn't been
    /// looked for might have it.
    fn next_run(&self, from: i64, goes_back: bool, at: i64, now_ms: i64) -> Option<Stand> {
        let mut stands = self.stands(at, now_ms).into_iter().filter(|stand| !stand.is_ruled_out());
        if goes_back { stands.find(|stand| stand.ms < from) } else { stands.rfind(|stand| stand.ms > from) }
    }

    // ---- what's heard

    pub(super) fn hear_of_run(&mut self, model: usize, listed: &Listed, now_ms: i64) {
        self.older.heard.retain(|heard| (heard.model, heard.listed.run) != (model, listed.run));
        self.older.heard.push(Heard { model, listed: listed.clone(), at_ms: now_ms });
        self.older.asked.retain(|asked| *asked != (model, listed.run));
    }

    /// Drops runs whose last hour has passed.
    pub(super) fn tidy_runs(&mut self, now_ms: i64) {
        self.older.heard.retain(|heard| heard.listed.run.at(Lead::hours(MODELS[heard.model].furthest())) > now_ms);
    }
}

impl State {
    /// Whether the map can change runs at all: there's one forecast on it, with a time to show.
    pub fn can_change_run(&self) -> bool {
        self.forecast.on && !self.forecast.is_split() && self.forecast.step(now_ms()).is_some()
    }

    /// Shows a run's own forecast, for the time that's on show.
    pub fn choose_run(&mut self, ms: i64) {
        let now = now_ms();
        let Some(at) = self.forecast.time_on_show(now).filter(|_| self.can_change_run()) else { return };
        self.forecast.next_frame = None;
        self.forecast.go_by_hours(now);
        self.forecast.show_run(ms, at, now);
        self.steer_forecast();
    }

    /// Goes to the run before or after the one on show that has the same time, once it's known which that is.
    pub fn step_run(&mut self, by: i32) {
        if !self.forecast.on || self.forecast.is_split() {
            return;
        }
        self.pause_forecast();
        (self.forecast.older.through, self.forecast.older.paused, self.forecast.way) = (Through::Runs, false, Way::Onward);
        self.forecast.older.steps = (self.forecast.older.steps + by).clamp(-(MOST as i32), MOST as i32);
        self.steer_forecast();
    }

    /// Another model, or a second one beside it, has runs of its own.
    pub(super) fn leave_runs(&mut self) {
        if self.forecast.plays_runs() {
            self.forecast.next_frame = None;
        }
        self.forecast.forget_run(now_ms());
    }

    pub fn show_newest_run(&mut self) {
        self.forecast.next_frame = None;
        self.forecast.forget_run(now_ms());
        self.steer_forecast();
    }

    /// Plays the runs for the time on show, or pauses them.
    pub fn play_runs(&mut self) {
        if !self.can_change_run() {
            return;
        }
        if self.forecast.plays_runs() {
            self.pause_forecast()
        } else {
            self.go_through_runs()
        }
        self.steer_forecast();
    }

    /// From the oldest run, or from where they were paused.
    fn go_through_runs(&mut self) {
        let resumes = self.forecast.older.paused;
        // One hour's playing gives way to the other's.
        let rest = if resumes { RUN_SECONDS / self.playback.pace.speed.times() } else { 0.0 };
        (self.forecast.next_frame, self.forecast.rounds, self.forecast.way) = (Some(self.now + rest), 0, Way::Onward);
        (self.forecast.older.through, self.forecast.older.starting) = (Through::Runs, !resumes);
        (self.forecast.older.paused, self.forecast.older.steps) = (false, 0);
    }

    /// Starts playing the runs once they've been looked for and the oldest one's picture is here. Says whether anything changed.
    pub(super) fn start_runs(&mut self) -> bool {
        let now = now_ms();
        if !self.forecast.to_look_for(false, now).is_empty() {
            return false;
        }
        let (runs, _) = self.forecast.reel(now);
        let [oldest, _, ..] = &runs[..] else {
            self.pause_forecast();
            self.say("Only one run has this time");
            return true;
        };
        if !self.forecast.can_show(oldest) {
            return false;
        }
        self.forecast.older.starting = false;
        self.show_reel(&runs, 0);
        self.rest_on_step();
        true
    }

    /// Takes the steps between runs that wait to be taken, and has the feed look for those there's no word of.
    pub(super) fn steer_runs(&mut self, looking: bool) {
        let now = now_ms();
        if self.forecast.take_steps(now) {
            self.say("No older run has this time");
        }
        let list_shows = self.is_open(crate::menus::Open::Models);
        let sought = if looking { self.forecast.to_look_for(list_shows, now) } else { Vec::new() };
        if sought != self.forecast.older.asked {
            if let Some(feed) = &self.forecast.feed {
                feed.look_back(sought.clone());
            }
            self.forecast.older.asked = sought;
        }
    }

    /// Has the servers no longer hold a run, for a scene.
    pub fn show_example_runs_gone(&mut self, ms: i64) {
        self.show_example_runs(vec![Listed { run: Run::new(ms), leads: Vec::new() }]);
    }

    /// Adds made-up runs to a scene's, each with its own picture for the time on show if it has one.
    pub fn show_example_runs(&mut self, runs: Vec<Listed>) {
        let (now, forecast) = (now_ms(), &mut self.forecast);
        runs.iter().for_each(|listed| forecast.hear_of_run(forecast.model, listed, now));
        let Some(at) = forecast.time_on_show(now) else { return };
        for from in forecast.stands(at, now).iter().filter_map(|stand| stand.has?.ok()) {
            let frame = forecast.frame(forecast.model, from);
            if !forecast.holds(&frame) {
                forecast.held.push((frame, Arc::new(Picture::example(frame.field, from.run, from.lead))));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Link;
    use crate::forecast::feed::{Feed, Looked, Update};
    use crate::forecast::grid::Grid;
    use crate::forecast::view::{Kept, Status};
    use crate::playback::{Ending, Pace, Speed};

    /// Noon in UTC, when the HRRR starts one of its long runs.
    const NOON: i64 = 20_800 * 24 * HOUR_MS + 12 * HOUR_MS;
    /// By when that run is out.
    const NOW: i64 = NOON + 2 * HOUR_MS;
    const ONCE: Pace = Pace { speed: Speed::Normal, ending: Ending::Stop };

    fn hours(after: i64) -> i64 {
        NOON + after * HOUR_MS
    }

    fn model(id: &str) -> usize {
        MODELS.iter().position(|model| model.id() == id).unwrap()
    }

    /// All there ever is of a run.
    fn whole(id: &str, after: i64) -> Listed {
        let run = Run::new(hours(after));
        Listed { run, leads: MODELS[model(id)].leads(run) }
    }

    /// A forecast whose feed follows the first two of these runs, and has been asked about all of them.
    fn forecast(id: &str, field: Field, runs: Vec<Listed>) -> Forecast {
        let mut f = Forecast::kept(&Kept { model: id.into(), field });
        f.on = true;
        runs.iter().for_each(|listed| f.hear_of_run(f.model, listed, NOW));
        f.runs[model(id)] = runs.into_iter().take(2).collect();
        f
    }

    /// The HRRR's last ten runs, with the time on show so many minutes after noon.
    fn hrrr(field: Field, minutes: i64) -> Forecast {
        let mut f = forecast("hrrr", field, (0..MOST as i64).map(|back| whole("hrrr", -back)).collect());
        f.at = Some(NOON + minutes * 60_000);
        f
    }

    fn step(f: &mut Forecast, by: i32) -> bool {
        f.older.through = Through::Runs;
        f.older.steps += by;
        f.take_steps(NOW)
    }

    /// The time on show in minutes after noon, and how many hours after noon its run started.
    fn shown(f: &Forecast) -> (i64, Option<i64>) {
        let step = f.step(NOW).unwrap();
        ((step.ms - NOON) / 60_000, step.source(Side::Left).map(|from| (from.run.ms - NOON) / HOUR_MS))
    }

    #[test]
    fn a_step_changes_the_run_and_never_the_time_even_on_a_quarter_hour() {
        for minutes in [5 * 60, 5 * 60 + 15] {
            let mut f = hrrr(Field::Wind, minutes);
            let before = f.steps(NOW);
            assert_eq!((shown(&f), f.older_run(NOW)), ((minutes, Some(0)), None));
            for back in 1..4 {
                assert!(!step(&mut f, -1));
                assert_eq!((shown(&f), f.older_run(NOW)), ((minutes, Some(-back)), Some(hours(-back))));
                assert!(f.steps(NOW).iter().all(|step| step.source(Side::Left).unwrap().run.ms == hours(-back)), "only its own hours");
            }
            step(&mut f, 2);
            assert_eq!(shown(&f), (minutes, Some(-1)));
            step(&mut f, 5);
            assert_eq!((shown(&f), f.chosen_run()), ((minutes, Some(0)), None), "the newest is as far as it goes");
            assert_eq!(f.steps(NOW), before);
        }
    }

    #[test]
    fn a_run_without_the_time_is_passed_over_and_never_swapped_for_another() {
        let mut f = hrrr(Field::Wind, 5 * 60);
        // One is gone, one stops short, and one can't be read.
        f.hear_of_run(0, &Listed { run: Run::new(hours(-1)), leads: Vec::new() }, NOW);
        f.hear_of_run(0, &Listed { leads: vec![Lead::hours(3)], ..whole("hrrr", -2) }, NOW);
        f.hear(Update::Bad(f.frame(0, Source::new(Run::new(hours(-3)), Lead::hours(8))), Fault::Missing), NOW, ONCE);
        let has: Vec<_> = f.stands(hours(5), NOW).iter().map(|stand| stand.has.unwrap().err()).collect();
        assert_eq!(has[..5], [None, Some(Why::Gone), Some(Why::Lacks), Some(Why::Gone), None]);
        step(&mut f, -1);
        assert_eq!(shown(&f), (5 * 60, Some(-4)));
        // Chosen all the same, it says why it's empty and shows nothing of the others.
        for (back, why) in [(1, Why::Gone), (2, Why::Lacks), (3, Why::Gone)] {
            f.show_run(hours(-back), hours(5), NOW);
            assert_eq!((shown(&f), f.status_in(Side::Left, NOW)), ((5 * 60, None), Status::Cannot(why)));
            assert!(!f.has(&f.step(NOW).unwrap()) && f.run_meant(Side::Left, &f.step(NOW).unwrap()) == Some(Run::new(hours(-back))));
        }
    }

    #[test]
    fn only_runs_that_reach_the_time_are_on_offer_and_not_too_many() {
        let starts = |f: &Forecast, at| f.stands(hours(at), NOW).iter().map(|stand| (stand.ms - NOON) / HOUR_MS).collect::<Vec<_>>();
        let f = hrrr(Field::Wind, 60);
        assert_eq!(starts(&f, 5), (0..MOST as i64).map(|back| -back).collect::<Vec<_>>());
        assert_eq!(starts(&f, 30), [0, -6, -12, -18], "the runs in between end after 18 hours");
        assert_eq!(starts(&f, 14)[..6], [0, -1, -2, -3, -4, -6]);
        let f = forecast("gfs", Field::Wind, vec![whole("gfs", -6), whole("gfs", -12)]);
        assert_eq!(starts(&f, 48).len(), MOST);
        assert_eq!(starts(&f, 48)[..3], [-6, -12, -18]);
    }

    #[test]
    fn totals_all_begin_when_the_newest_runs_does_or_say_why_not() {
        let mut f = hrrr(Field::Precipitation, 5 * 60);
        for stand in f.stands(hours(5), NOW) {
            let from = stand.has.unwrap().unwrap();
            assert_eq!([from.run.at(from.since), from.run.at(from.lead)], [hours(0), hours(5)]);
        }
        // Without the hour that the newest began, there's nothing to take away.
        let mut without = whole("hrrr", -2);
        without.leads.retain(|lead| *lead != Lead::hours(2));
        f.hear_of_run(0, &without, NOW);
        assert_eq!(f.stand(hours(-2), hours(5), NOW), Some(Err(Why::NoTotalFrom(hours(0)))));
        f.show_run(hours(-2), hours(5), NOW);
        assert_eq!((shown(&f), f.status_in(Side::Left, NOW)), ((5 * 60, None), Status::Cannot(Why::NoTotalFrom(hours(0)))));
        // Nor does the run's own total, which is for longer, stand in.
        f.held.push((f.frame(0, Source::new(without.run, Lead::hours(7))), picture(f.field(), without.run, 7, 1)));
        assert!(f.picture_in(Side::Left, &f.step(NOW).unwrap()).is_none());
        f.chosen = Field::Wind;
        assert_eq!(shown(&f), (5 * 60, Some(-2)), "other fields have no such trouble");
    }

    #[test]
    fn a_total_from_part_of_a_run_never_stands_in_for_all_of_it() {
        let mut f = hrrr(Field::Precipitation, 5 * 60);
        let from = Source { run: Run::new(hours(-1)), lead: Lead::hours(6), since: Lead::hours(1) };
        f.held.push((f.frame(0, from), picture(f.field(), from.run, 6, 1)));
        let newest = f.step(NOW).unwrap();
        assert!(f.picture_in(Side::Left, &newest).is_none());
        step(&mut f, -1);
        let step = f.step(NOW).unwrap();
        assert!(f.picture_in(Side::Left, &step).is_some() && f.source_in(Side::Left, &step) == Some(from));
    }

    #[test]
    fn rates_are_only_set_beside_those_that_average_the_same_hours() {
        // Past six days the Euro's hours are six apart, and its shorter runs end.
        let euro = (0..7).flat_map(|back| [whole("ifs", -6 * back), Listed { run: Run::new(hours(-6 * back)).finer(), ..whole("ifs", -6 * back) }]).collect();
        let mut f = forecast("ifs", Field::Rate, euro);
        f.at = Some(hours(24));
        assert!(f.stands(hours(24), NOW).iter().take(6).all(|stand| matches!(stand.has, Some(Ok(_)))));
        // The run of midnight goes from three hours apart to six just before this, and the one of noon hasn't yet.
        let at = hours(144);
        let others: Vec<_> = f.stands(at, NOW).into_iter().map(|stand| ((stand.ms - NOON) / HOUR_MS, stand.has.map(|has| has.err()))).collect();
        assert_eq!(others[..2], [(0, Some(None)), (-12, Some(Some(Why::OtherHours)))], "{others:?}");
    }

    #[test]
    fn another_model_keeps_the_time_even_before_its_hours_are_known() {
        let mut s = State::new();
        s.show_forecast();
        let at = now_ms() + 24 * HOUR_MS;
        s.show_forecast_at(at);
        s.choose_model(model("gfs"));
        s.toggle_beside();
        s.choose_model(model("refs"));
        assert_eq!(s.forecast.at, Some(at));
    }

    #[test]
    fn many_forecasts_keep_their_view_and_the_same_hours_from_run_to_run() {
        for (id, model) in MODELS.iter().enumerate().filter(|(_, model)| model.members().is_some()) {
            for field in model.fields() {
                let mut f = forecast(model.id(), *field, [0, -12, -24].map(|start| whole(model.id(), start)).into());
                let at = hours(36);
                f.at = Some(at);
                for back in 1..=2 {
                    // REFS stops at 60 hours.
                    if !model.leads(Run::new(hours(-12 * back))).contains(&Lead::hours((36 + 12 * back) as u16)) {
                        continue;
                    }
                    f.show_run(hours(-12 * back), at, NOW);
                    let step = f.step(NOW).unwrap();
                    let from = f.source_in(Side::Left, &step).unwrap_or_else(|| step.source(Side::Left).unwrap());
                    assert_eq!((f.field(), f.model, from.run.ms, step.ms), (*field, id, hours(-12 * back), at));
                    // A chance is for the hours up to the time on show, whichever run it's from. A total begins with the newest run.
                    let begins = if field.is_total() { hours(0) } else { from.run.ms };
                    assert_eq!(from.run.at(from.since), begins, "{} {field:?}", model.id());
                }
            }
        }
    }

    #[test]
    fn a_new_run_that_comes_out_leaves_an_older_one_as_it_was() {
        let mut f = hrrr(Field::Precipitation, 5 * 60);
        f.show_run(hours(-2), hours(5), NOW);
        let (before, stands) = (f.steps(NOW), f.stands(hours(5), NOW));
        let newer = whole("hrrr", 1);
        f.hear(Update::Runs(0, vec![newer.clone(), whole("hrrr", 0)], Looked::Through), NOW, ONCE);
        assert_eq!((f.steps(NOW), f.stands(hours(5), NOW)), (before, stands), "the totals still begin at noon");
        f.forget_run(NOW);
        assert_eq!(shown(&f), (5 * 60, Some(1)), "and the newest is the newest there is");
        // The feed leaving a run behind doesn't take it off the map.
        f.show_run(hours(-1), hours(5), NOW);
        f.hear(Update::Runs(0, vec![newer], Looked::Through), NOW, ONCE);
        assert_eq!(shown(&f), (5 * 60, Some(-1)));
    }

    // ---- looking for them

    #[test]
    fn older_runs_are_only_looked_for_once_the_user_wants_them_and_each_once() {
        let mut s = State::new();
        let (feed, looks) = Feed::noting();
        s.forecast.feed = Some(feed);
        s.show_forecast();
        let newest = Run::new(now_ms() / HOUR_MS * HOUR_MS - HOUR_MS);
        let listed = |run: Run| Listed { run, leads: MODELS[0].leads(run) };
        s.hear_forecast(Update::Runs(0, vec![listed(newest)], Looked::Through));
        s.show_forecast_at(newest.ms + 5 * HOUR_MS);
        s.open = Some(crate::menus::Open::Models);
        s.steer_forecast();
        assert!(looks().is_empty(), "the card alone doesn't need them");
        s.forecast.older.listing = true;
        s.steer_forecast();
        let asked = looks().pop().unwrap();
        assert_eq!(asked, (1..MOST as i64).map(|back| (0, Run::new(newest.ms - back * HOUR_MS))).collect::<Vec<_>>(), "all but the one that's known");
        asked.into_iter().for_each(|(id, run)| s.hear_forecast(Update::Past(id, listed(run))));
        s.step_run(-1);
        s.step_run(-1);
        assert!(looks().is_empty() && s.forecast.chosen_run() == Some(newest.ms - 2 * HOUR_MS), "what's known isn't asked for again");
        assert!(s.forecast.stands(newest.ms + 5 * HOUR_MS, now_ms()).iter().all(|stand| matches!(stand.has, Some(Ok(_)))));
    }

    #[test]
    fn a_step_waits_until_it_is_known_which_run_that_is() {
        let mut f = hrrr(Field::Wind, 5 * 60);
        f.older.heard.retain(|heard| heard.listed.run.ms != hours(-1));
        f.runs[0].truncate(1);
        assert!(!step(&mut f, -1));
        assert_eq!((shown(&f), f.older.steps, f.chosen_run()), ((5 * 60, Some(0)), -1, None));
        assert_eq!(f.to_look_for(false, NOW), [(0, Run::new(hours(-1)))]);
        f.hear(Update::Past(0, Listed { run: Run::new(hours(-1)), leads: Vec::new() }), NOW, ONCE);
        assert!(!f.take_steps(NOW) && f.older.steps == 0);
        assert_eq!(shown(&f), (5 * 60, Some(-2)), "that one's gone, so it's the one before");
        // The oldest is as far as it goes, and it says so.
        assert!(step(&mut f, -20) && shown(&f) == (5 * 60, Some(1 - MOST as i64)) && f.older.steps == 0);
    }

    // ---- playing them

    fn picture(field: Field, run: Run, at: u16, mb: usize) -> Arc<Picture> {
        let grid = Grid::lat_lon(2, 2, [30.0, -100.0], [31.0, -99.0], false).unwrap();
        Arc::new(Picture { codes: vec![1; mb << 19], ..Picture::new(field, run, Lead::hours(at), grid, vec![1; 4], Vec::new()) })
    }

    /// Plays the runs with pictures so large that maybe not all fit, and gives those fetched and those shown.
    fn play_large(pace: Pace, mb: usize, turns: usize) -> (Vec<Run>, Vec<Run>) {
        let mut f = hrrr(Field::Wind, 5 * 60);
        let size = |f: &Forecast| f.held.iter().map(|held| held.1.bytes()).sum::<usize>();
        let (mut fetched, mut played) = (Vec::new(), Vec::new());
        let mut fetch = |f: &mut Forecast| {
            while let Some(frame) = f.to_fetch(NOW, pace).first().copied() {
                fetched.push(frame.run);
                f.keep(frame, picture(Field::Wind, frame.run, frame.lead.in_hours(), mb), NOW, pace);
                assert!(size(f) <= 128 << 20, "{} MB", size(f) >> 20);
            }
        };
        let newest = f.frame(0, f.step(NOW).unwrap().source(Side::Left).unwrap());
        f.held.push((newest, picture(Field::Wind, newest.run, 5, mb)));
        (f.older.through, f.older.starting, f.next_frame) = (Through::Runs, true, Some(0.0));
        fetch(&mut f);
        assert!(f.has(&f.step(NOW).unwrap()), "what was on show is, until there's something to start with");
        f.older.starting = false;
        let mut index = 0;
        for _ in 0..turns {
            let (runs, _) = f.reel(NOW);
            f.show_run(runs[index].source(Side::Left).unwrap().run.ms, runs[index].ms, NOW);
            fetch(&mut f);
            assert!(f.reel(NOW).1 == index && f.has(&f.step(NOW).unwrap()) && shown(&f).0 == 5 * 60);
            played.push(f.step(NOW).unwrap().source(Side::Left).unwrap().run);
            let Some((next, way)) = pace.ending.after(index, runs.len(), f.way) else { break };
            (index, f.way) = (next, way);
        }
        fetched.push(newest.run);
        (fetched, played)
    }

    #[test]
    fn playing_the_runs_keeps_to_the_memory_there_is_and_fetches_none_twice() {
        for mb in [4, 16] {
            let (fetched, played) = play_large(ONCE, mb, 99);
            let oldest_first: Vec<Run> = (0..MOST as i64).rev().map(|back| Run::new(hours(-back))).collect();
            assert_eq!(played, oldest_first);
            for run in oldest_first {
                let times = fetched.iter().filter(|other| **other == run).count();
                // The newest was here already, and may have had to make room.
                assert!(times == 1 || run.ms == NOON && mb > 12 && times == 2, "{run:?} was fetched {times} times at {mb} MB");
            }
        }
        for ending in [Ending::StartOver, Ending::Rock] {
            assert_eq!(play_large(Pace { ending, ..ONCE }, 4, 60).0.len(), MOST, "all fit, so going round again takes nothing");
            let (fetched, played) = play_large(Pace { ending, ..ONCE }, 16, 60);
            assert!(fetched.len() < played.len(), "{ending:?}: {} fetched for {} shown", fetched.len(), played.len());
        }
    }

    /// The HRRR's newest runs as a scene has them, with their pictures for one time.
    fn staged() -> (State, i64, i64) {
        let mut s = State::new();
        let run = Run::new((now_ms() / HOUR_MS - 2) * HOUR_MS);
        s.show_example_forecast(0, run, MODELS[0].leads(run), vec![Picture::example(Field::Wind, run, Lead::hours(7))]);
        s.show_example_runs((0..MOST as i64).map(|back| Run::new(run.ms - back * HOUR_MS)).map(|run| Listed { run, leads: MODELS[0].leads(run) }).collect());
        (s, run.ms, run.ms + 7 * HOUR_MS)
    }

    /// How many hours before the newest the run on show is, over so many turns.
    fn turns(s: &mut State, count: usize) -> Vec<i64> {
        (0..count)
            .map(|_| {
                s.now += 2.0;
                s.play_on();
                let step = s.forecast.step(now_ms()).unwrap();
                (s.forecast.runs[0][0].run.ms - step.source(Side::Left).unwrap().run.ms) / HOUR_MS
            })
            .collect()
    }

    #[test]
    fn the_runs_play_from_the_oldest_and_rest_on_the_newest() {
        let (mut s, newest, at) = staged();
        s.set_ending(Ending::Stop);
        s.play_runs();
        assert_eq!(turns(&mut s, MOST + 2), [9, 8, 7, 6, 5, 4, 3, 2, 1, 0, 0, 0]);
        assert!(!s.forecast.is_playing() && s.forecast.chosen_run().is_none() && s.forecast.older_run(now_ms()).is_none(), "it's back on the newest");
        assert_eq!(s.forecast.step(now_ms()).unwrap().ms, at);
        s.set_ending(Ending::StartOver);
        s.play_runs();
        assert_eq!(turns(&mut s, MOST + 2)[8..], [1, 0, 9, 8]);
        assert_eq!(s.forecast.run_position(now_ms()), Some((2, MOST)));
        s.set_ending(Ending::Rock);
        assert_eq!(turns(&mut s, 10)[6..], [1, 0, 1, 2]);
        // Paused, it goes on from there.
        s.play_runs();
        assert_eq!((s.forecast.is_playing(), s.forecast.older_run(now_ms())), (false, Some(newest - 2 * HOUR_MS)));
        s.set_ending(Ending::Stop);
        s.play_runs();
        assert_eq!(turns(&mut s, 3), [1, 0, 0]);
        // At twice the speed each gets half as long.
        s.set_speed(Speed::Double);
        s.play_runs();
        s.play_on();
        assert!((s.forecast.next_frame.unwrap() - s.now - RUN_SECONDS / 2.0).abs() < 1e-9);
    }

    #[test]
    fn playing_waits_for_a_run_that_has_not_come_and_passes_over_one_that_never_will() {
        let (mut s, newest, _) = staged();
        s.set_ending(Ending::Stop);
        s.show_example_runs_gone(newest - 5 * HOUR_MS);
        s.forecast.held.retain(|(frame, _)| frame.run.ms != newest - 7 * HOUR_MS);
        s.play_runs();
        assert_eq!(turns(&mut s, 4), [9, 8, 8, 8]);
        s.show_example_runs(Vec::new());
        assert_eq!(turns(&mut s, 4), [7, 6, 4, 3]);
    }

    #[test]
    fn the_hours_and_the_runs_never_play_at_once() {
        let (mut s, newest, at) = staged();
        s.play_runs();
        turns(&mut s, 3);
        s.play_forecast();
        assert!(!s.forecast.is_playing() && s.forecast.older_run(now_ms()) == Some(newest - 7 * HOUR_MS), "either button pauses it");
        s.play_forecast();
        assert!(s.forecast.is_playing() && !s.forecast.plays_runs() && s.forecast.chosen_run() == Some(newest - 7 * HOUR_MS), "that run's own hours play");
        s.play_runs();
        assert!(s.forecast.plays_runs());
        s.step_forecast(1);
        assert!(!s.forecast.is_playing() && s.forecast.step(now_ms()).unwrap().ms > at);
    }

    #[test]
    fn one_run_alone_is_not_played() {
        let (mut s, newest, _) = staged();
        (1..MOST as i64).for_each(|back| s.show_example_runs_gone(newest - back * HOUR_MS));
        s.play_runs();
        s.play_on();
        assert!(!s.forecast.is_playing() && s.forecast.chosen_run().is_none() && s.notice().is_some());
        s.step_run(-1);
        assert!(s.forecast.chosen_run().is_none() && s.notice() == Some("No older run has this time"));
    }

    // ---- leaving them

    #[test]
    fn going_back_to_the_newest_leaves_nothing_of_the_older_run() {
        let ways: [fn(&mut State); 6] = [
            State::show_newest_run,
            |s| s.choose_run(s.forecast.newest_at(s.forecast_ms().unwrap()).unwrap().run.ms),
            |s| s.step_run(MOST as i32),
            State::toggle_beside,
            |s| s.choose_model(1),
            |s| _ = s.drop_forecast(),
        ];
        for (i, leave) in ways.into_iter().enumerate() {
            let (mut s, newest, at) = staged();
            let before = s.forecast.steps(now_ms());
            s.step_run(-3);
            assert_eq!(s.forecast.older_run(now_ms()), Some(newest - 3 * HOUR_MS));
            if i % 2 == 0 {
                s.play_runs();
            }
            leave(&mut s);
            let older = &s.forecast.older;
            assert!(s.forecast.chosen_run().is_none() && older.through == Through::Hours && older.steps == 0 && !older.starting && !older.paused, "{i}");
            if i < 3 {
                assert_eq!((s.forecast.steps(now_ms()), s.forecast_ms(), s.forecast.is_playing()), (before, Some(at), false), "{i}");
            }
        }
    }

    #[test]
    fn another_field_keeps_the_run_and_the_time() {
        let (mut s, newest, at) = staged();
        s.choose_run(newest - 3 * HOUR_MS);
        s.choose_field(Field::Precipitation);
        let step = s.forecast.step(now_ms()).unwrap();
        assert_eq!(
            (step.ms, step.source(Side::Left).unwrap()),
            (at, Source { run: Run::new(newest - 3 * HOUR_MS), lead: Lead::hours(10), since: Lead::hours(3) })
        );
    }

    #[test]
    fn a_split_map_keeps_to_the_newest_runs() {
        let (mut s, newest, _) = staged();
        s.toggle_beside();
        s.step_run(-1);
        s.choose_run(newest - HOUR_MS);
        s.play_runs();
        assert!(s.forecast.is_split() && !s.can_change_run() && s.forecast.chosen_run().is_none() && !s.forecast.is_playing());
    }

    #[test]
    fn a_lost_connection_keeps_what_is_here_and_tries_the_rest_again() {
        let mut f = hrrr(Field::Wind, 5 * 60);
        f.older.heard.retain(|heard| heard.listed.run.ms > hours(-2));
        step(&mut f, -2);
        assert_eq!((shown(&f), f.older.steps), ((5 * 60, Some(-1)), -1));
        f.hear(Update::Offline(0), NOW, ONCE);
        assert!(!f.take_steps(NOW) && f.links[0] == Link::Offline && f.older.is_waiting(), "it doesn't pass for the oldest there is");
        assert_eq!((f.run_position(NOW), f.status_in(Side::Left, NOW)), (None, Status::Offline));
        f.hear(Update::Past(0, whole("hrrr", -2)), NOW, ONCE);
        f.take_steps(NOW);
        assert!(shown(&f) == (5 * 60, Some(-2)) && f.links[0] == Link::Live);
    }
}
