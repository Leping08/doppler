//! The forecast on show: which model, field and hour, and what there is to see of it.
//!
//! It takes the radar's place on the map, and the timeline runs ahead from now instead of back over the past hour. Each
//! hour comes from the newest run that covers it, and always says which. Some models have the first hours every 15 minutes.
//!
//! Two models can go side by side, one in each half of the map, always with the same field at the same time. Only what
//! both have is on offer, except that past where one ends, the other goes on alone and the first says so. A total counts
//! from its run's start, so two of them are only set side by side from runs that started together.
//!
//! `runs.rs` puts an older run on show instead.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::ensemble::View;
use super::feed::{Feed, Frame, Listed, Looked, Update, is_late};
use super::field::Field;
use super::picture::Picture;
use super::runs::{Fault, Older, RUN_SECONDS, Through, Why};
use super::{HOUR_MS, Lead, MODELS, Model, Run};
use crate::compare::Side;
use crate::playback::{Ending, LOOP_REST_SECONDS, Pace, Way};
use crate::recovery::now_ms;
use crate::{Link, State};

/// How long a playing forecast rests on each hour or longer step.
const FRAME_SECONDS: f64 = 0.45;
/// How long it takes over an hour that comes in quarters, and over the hours after them, so that time goes by evenly. Two models take
/// twice as long, since there's twice as much to fetch.
const HOUR_SECONDS: f64 = 0.8;
/// The most that pictures kept in memory may take.
const MOST_BYTES: usize = crate::limits::HERE.forecasts;
/// A frame that's missing or damaged is asked for again after this.
const BAD_MS: i64 = 5 * 60_000;
/// How long pictures are kept after the forecast leaves the map.
const LINGER_MS: i64 = 5 * 60_000;
/// Steps fetched past the one on show, and the seconds' worth while it plays. At a high speed that would be more than can come in
/// time, and pausing would waste them.
const AHEAD: usize = 2;
const AHEAD_SECONDS: f64 = 2.7;
const MOST_AHEAD: usize = 16;
/// A loop that's left alone stops after so many times through. A long one doesn't fit in memory, so each time takes hundreds of
/// megabytes from free services.
const MOST_ROUNDS: u32 = 10;

/// What settings remember. A forecast is never on when Doppler opens.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Kept {
    pub model: String,
    pub field: Field,
}

impl Default for Kept {
    fn default() -> Self {
        Self { model: MODELS[0].id().into(), field: Field::default() }
    }
}

/// A time in a run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Source {
    pub run: Run,
    pub lead: Lead,
    /// Where a total begins. See [`Frame::since`].
    pub since: Lead,
}

impl Source {
    /// With any total from the start of the run.
    pub fn new(run: Run, lead: Lead) -> Self {
        Self { run, lead, since: Lead::START }
    }
}

/// A time on the timeline, and what each half of the map has for it, left first. A whole map is a left half.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Step {
    pub ms: i64,
    pub from: [Option<Source>; 2],
}

impl Step {
    pub fn source(&self, side: Side) -> Option<Source> {
        self.from[side as usize]
    }
}

/// The model in the half that the bar and the keys don't act on.
#[derive(Clone, Copy)]
pub(super) struct Beside {
    focus: Side,
    model: usize,
}

/// What there is to say about a model's forecast on show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Shown,
    Loading,
    /// Its servers can't be reached, and this hour isn't here.
    Offline,
    /// They answered, and have no run that still reaches past now.
    NoRuns,
    /// The model beside it goes on, but its own forecast ends at this time.
    Ended(i64),
    /// No run of it started with one of the model beside it, so their totals can't be compared.
    Unmatched,
    /// The older run that was chosen has nothing for this time.
    Cannot(Why),
}

pub struct Forecast {
    /// It's on the map, in place of the radar.
    pub on: bool,
    /// Its place in [`MODELS`]. In a split map, the one in the half in focus.
    pub model: usize,
    pub(super) beside: Option<Beside>,
    /// The pair whose runs have been looked through for those that started together.
    matched: Option<[usize; 2]>,
    /// What the user chose, which not every model has.
    pub(super) chosen: Field,
    /// Whether each model's servers answer.
    pub links: Vec<Link>,
    /// Each model's runs, newest first.
    pub(super) runs: Vec<Vec<Listed>>,
    /// The run chosen in place of the newest, and playing through them.
    pub older: Older,
    /// How far the look for each model's has come.
    looked: Vec<Looked>,
    pub(super) held: Vec<(Frame, Arc<Picture>)>,
    /// Those that couldn't be read, why, and when that was.
    bad: Vec<(Frame, Fault, i64)>,
    /// The time chosen, in Unix milliseconds; `None` is the next there is.
    pub(super) at: Option<i64>,
    /// When a playing forecast moves on.
    pub next_frame: Option<f64>,
    pub way: Way,
    /// How many times a playing forecast has been through to its end.
    pub(super) rounds: u32,
    pub credit_open: bool,
    pub feed: Option<Feed>,
    /// What the feed was last told.
    following: Vec<usize>,
    wanted: Vec<Frame>,
    closed_ms: Option<i64>,
}

impl Forecast {
    pub fn kept(kept: &Kept) -> Self {
        Self {
            on: false,
            model: MODELS.iter().position(|model| model.id() == kept.model).unwrap_or(0),
            beside: None,
            matched: None,
            chosen: kept.field,
            links: vec![Link::Connecting; MODELS.len()],
            runs: vec![Vec::new(); MODELS.len()],
            older: Older::default(),
            looked: vec![Looked::Through; MODELS.len()],
            held: Vec::new(),
            bad: Vec::new(),
            at: None,
            next_frame: None,
            way: Way::default(),
            rounds: 0,
            credit_open: false,
            feed: None,
            following: Vec::new(),
            wanted: Vec::new(),
            closed_ms: None,
        }
    }

    pub fn to_keep(&self) -> Kept {
        Kept { model: self.model().id().into(), field: self.chosen }
    }

    pub fn model(&self) -> &'static dyn Model {
        MODELS[self.model]
    }

    // ---- two models side by side

    pub fn is_split(&self) -> bool {
        self.on && self.beside.is_some()
    }

    /// The half that the bar and the keys act on.
    pub fn focus(&self) -> Side {
        self.beside.map_or(Side::Left, |beside| beside.focus)
    }

    /// The halves there are. A whole map is a left half.
    pub fn sides(&self) -> &'static [Side] {
        if self.beside.is_some() { &Side::BOTH } else { &Side::BOTH[..1] }
    }

    /// The model in a half, as its place in [`MODELS`].
    pub fn model_in(&self, side: Side) -> usize {
        self.beside.filter(|beside| beside.focus != side).map_or(self.model, |beside| beside.model)
    }

    /// The models on show, left first.
    pub fn models(&self) -> impl Iterator<Item = usize> {
        self.sides().iter().map(|side| self.model_in(*side))
    }

    /// What goes best beside the model on show: one that reaches the hour, then one with the same field, then the nearest in
    /// detail, going by the files that every run starts with.
    fn best_beside(&self, now_ms: i64) -> usize {
        let field = self.field();
        let ahead = (self.step(now_ms).map_or(now_ms, |step| step.ms) - now_ms) / HOUR_MS;
        let detail = |id: usize| (MODELS[id].run_km(Run::new(0)) / self.model().run_km(Run::new(0))).ln().abs();
        let short_of = |id: usize| {
            let (model, reach) = (MODELS[id], MODELS[id].furthest() as i64 - MODELS[id].ready_minutes(Run::new(0)) / 60);
            (reach < ahead, !model.fields().contains(&field))
        };
        let others = (0..MODELS.len()).filter(|id| *id != self.model && share_a_field(*id, self.model));
        others.min_by(|a, b| short_of(*a).cmp(&short_of(*b)).then(detail(*a).total_cmp(&detail(*b)))).unwrap_or(self.model)
    }

    /// Whether a model can take the place of the one in focus. In a split map it needs something in common with the other.
    pub fn can_choose(&self, model: usize) -> bool {
        self.beside.is_none_or(|beside| beside.model == model || share_a_field(beside.model, model))
    }

    pub fn focus_on(&mut self, side: Side) {
        if let Some(beside) = self.beside.as_mut().filter(|beside| beside.focus != side) {
            beside.focus = side;
            std::mem::swap(&mut beside.model, &mut self.model);
        }
    }

    /// What there is to show: what the model has, or both have.
    pub fn fields(&self) -> Vec<Field> {
        Field::ALL.into_iter().filter(|field| self.all_have(*field)).collect()
    }

    fn all_have(&self, field: Field) -> bool {
        self.models().all(|id| MODELS[id].fields().contains(&field))
    }

    /// What the user chose, or the nearest thing there is: of many forecasts, first another field looked at in the same way.
    pub fn field(&self) -> Field {
        let plain = self.chosen.plain();
        let instead = match plain {
            Field::Radar => Field::Rate,
            Field::Rate => Field::Radar,
            Field::Gusts => Field::Wind,
            other => other,
        };
        let alike = Field::ALL.into_iter().filter(|field| field.view() != View::Average && field.view() == self.chosen.view());
        let shared = [self.chosen].into_iter().chain(alike).chain([plain, instead]).chain(Field::ALL).find(|field| self.all_have(*field));
        shared.expect("models that share nothing are never side by side")
    }

    pub fn chosen(&self) -> Field {
        self.chosen
    }

    /// The model on show that lacks what the user chose, if one does.
    pub fn lacks_chosen(&self) -> Option<(usize, Field)> {
        self.models().find(|id| !MODELS[*id].fields().contains(&self.chosen)).map(|id| (id, self.chosen))
    }

    pub fn is_playing(&self) -> bool {
        self.next_frame.is_some()
    }

    // ---- the timeline

    /// What a run has of the field, for times to come. Hours that couldn't be read are left out.
    fn usable<'a>(&'a self, model: usize, listed: &'a Listed, now_ms: i64) -> impl Iterator<Item = (i64, Source)> + 'a {
        let field = self.field();
        let sources = listed.leads.iter().map(|lead| Source::new(listed.run, *lead));
        let sources = sources.map(|from| (from.run.at(from.lead), from));
        // The field is worked out once: a run has hundreds of hours, and this runs several times a frame.
        let is_bad = move |from: &Source| self.is_bad(&Frame { model, field, run: from.run, lead: from.lead, since: from.since });
        sources.filter(move |(ms, from)| *ms > now_ms && MODELS[model].has(from.run, from.lead, field) && !is_bad(from))
    }

    /// Every time to come that one model has the field for, each from the newest run that does.
    fn sources(&self, model: usize, now_ms: i64) -> BTreeMap<i64, Source> {
        self.newest_of(model, &self.runs[model], now_ms)
    }

    pub(super) fn newest_of(&self, model: usize, runs: &[Listed], now_ms: i64) -> BTreeMap<i64, Source> {
        let mut sources = BTreeMap::new();
        for listed in runs {
            fill_in(&mut sources, self.usable(model, listed, now_ms));
        }
        sources
    }

    /// Times that two models have a total for, each from the newest run of both that started at the same time.
    fn matched_totals(&self, [left, right]: [usize; 2], now_ms: i64) -> BTreeMap<i64, [Source; 2]> {
        let mut totals = BTreeMap::new();
        for listed in &self.runs[left] {
            let together = self.runs[right].iter().filter(|other| other.run.ms == listed.run.ms);
            let mut theirs: BTreeMap<i64, Source> = BTreeMap::new();
            for (ms, from) in together.flat_map(|other| self.usable(right, other, now_ms)) {
                theirs.entry(ms).or_insert(from);
            }
            fill_in(&mut totals, self.usable(left, listed, now_ms).filter_map(|(ms, from)| Some((ms, [from, *theirs.get(&ms)?]))));
        }
        totals
    }

    /// Every time there is to show, in order. Of two models, those that both have, and then where one ends, the rest of the
    /// other's.
    pub fn steps(&self, now_ms: i64) -> Vec<Step> {
        if let Some(run) = self.chosen_run() {
            return self.own_steps(run, now_ms);
        }
        let alone = |side: Side, (ms, from): (i64, Source)| Step { ms, from: side.pick([Some(from), None], [None, Some(from)]) };
        let left = self.sources(self.model_in(Side::Left), now_ms);
        if self.beside.is_none() {
            return left.into_iter().map(|source| alone(Side::Left, source)).collect();
        }
        let right = self.sources(self.model_in(Side::Right), now_ms);
        let pair = Side::BOTH.map(|side| self.model_in(side));
        let both: BTreeMap<i64, [Source; 2]> = if self.field().is_total() {
            self.matched_totals(pair, now_ms)
        } else {
            left.iter().filter_map(|(ms, from)| Some((*ms, [*from, *right.get(ms)?]))).collect()
        };
        // Going on alone from where one ends would only hide that they can't be compared.
        if both.is_empty() && self.field().is_total() && !left.is_empty() && !right.is_empty() {
            return Vec::new();
        }
        let ends = [&left, &right].map(|sources| sources.last_key_value().map_or(i64::MIN, |last| *last.0));
        let both = both.into_iter().map(|(ms, from)| Step { ms, from: from.map(Some) });
        let left = left.into_iter().filter(|(ms, _)| *ms > ends[1]).map(|source| alone(Side::Left, source));
        let right = right.into_iter().filter(|(ms, _)| *ms > ends[0]).map(|source| alone(Side::Right, source));
        both.chain(left).chain(right).collect()
    }

    /// Runs that started together have been looked for.
    fn is_matched(&self) -> bool {
        self.matched.is_some_and(|pair| self.models().all(|id| pair.contains(&id)))
    }

    /// Which of the steps is chosen: the nearest to the time asked for.
    pub fn index(&self, steps: &[Step]) -> usize {
        let away = |step: &Step| self.at.map_or(0, |at| (step.ms - at).abs());
        self.at.and_then(|_| (0..steps.len()).min_by_key(|&i| away(&steps[i]))).unwrap_or(0)
    }

    pub fn step(&self, now_ms: i64) -> Option<Step> {
        let steps = self.steps(now_ms);
        steps.get(self.index(&steps)).copied()
    }

    pub(super) fn frame(&self, model: usize, from: Source) -> Frame {
        Frame { model, field: self.field(), run: from.run, lead: from.lead, since: from.since }
    }

    fn is_bad(&self, frame: &Frame) -> bool {
        self.fault(frame).is_some()
    }

    pub(super) fn fault(&self, frame: &Frame) -> Option<Fault> {
        self.bad.iter().find(|bad| bad.0 == *frame).map(|bad| bad.1)
    }

    /// The picture in a half for a step: its own, or while that's on its way, an older run's for the same time. Totals side
    /// by side must be from the runs that match, and one of a run that was chosen from that run.
    pub fn picture_in(&self, side: Side, step: &Step) -> Option<&Arc<Picture>> {
        self.held_in(side, step).map(|held| &held.1)
    }

    fn held_in(&self, side: Side, step: &Step) -> Option<&(Frame, Arc<Picture>)> {
        let (from, model, field) = (step.source(side)?, self.model_in(side), self.field());
        let exact = self.is_exact() || self.beside.is_some() && field.is_total();
        let fits = |(frame, _): &&(Frame, Arc<Picture>)| {
            frame.model == model
                && frame.field == field
                && frame.run.at(frame.lead) == step.ms
                && frame.since == from.since
                && (!exact || frame.run.ms == from.run.ms)
        };
        self.held.iter().filter(fits).max_by_key(|(frame, _)| frame.run)
    }

    /// The run and time that a half's picture is from, or will be.
    pub fn source_in(&self, side: Side, step: &Step) -> Option<Source> {
        let held = self.held_in(side, step).map(|(frame, _)| Source { run: frame.run, lead: frame.lead, since: frame.since });
        held.or(step.source(side))
    }

    fn frames<'a>(&'a self, step: &'a Step) -> impl Iterator<Item = Frame> + 'a {
        self.sides().iter().filter_map(|side| Some(self.frame(self.model_in(*side), step.source(*side)?)))
    }

    pub(super) fn holds(&self, frame: &Frame) -> bool {
        self.held.iter().any(|held| held.0 == *frame)
    }

    /// Everything a step has to show is here.
    pub fn has(&self, step: &Step) -> bool {
        step.from != [None; 2] && self.frames(step).all(|frame| self.holds(&frame))
    }

    /// There's a picture for every half that will have one.
    pub(super) fn can_show(&self, step: &Step) -> bool {
        self.sides().iter().all(|side| step.source(*side).is_none() || self.picture_in(*side, step).is_some())
    }

    /// The time a model has before a step, which an average or a change since then is counted from. The run's start if there's none.
    pub fn lead_before(&self, side: Side, from: Source) -> Lead {
        MODELS[self.model_in(side)].leads(from.run).into_iter().take_while(|lead| *lead < from.lead).last().unwrap_or(Lead::hours(0))
    }

    pub fn link_in(&self, side: Side) -> Link {
        self.links[self.model_in(side)]
    }

    pub fn status_in(&self, side: Side, now_ms: i64) -> Status {
        let (step, link) = (self.step(now_ms), self.link_in(side));
        let waiting = if link == Link::Offline { Status::Offline } else { Status::Loading };
        match step {
            Some(step) if self.picture_in(side, &step).is_some() => return Status::Shown,
            Some(step) if step.source(side).is_some() => return waiting,
            _ => {}
        }
        if let Some(run) = self.chosen_run() {
            return match step.map(|step| self.stand(run, step.ms, now_ms)) {
                Some(Some(Err(why))) => Status::Cannot(why),
                Some(_) => waiting,
                None => Status::Cannot(Why::Over),
            };
        }
        match self.sources(self.model_in(side), now_ms).last_key_value() {
            None if link == Link::Live && self.looked[self.model_in(side)] == Looked::Through => Status::NoRuns,
            None => waiting,
            Some((last, _)) if step.is_some() => Status::Ended(*last),
            Some(_) if self.is_matched() => Status::Unmatched,
            Some(_) => Status::Loading,
        }
    }

    /// The newest run of a half's model that's out at all.
    pub fn newest(&self, side: Side) -> Option<Run> {
        self.runs[self.model_in(side)].first().map(|listed| listed.run)
    }

    pub fn is_late(&self, side: Side, now_ms: i64) -> bool {
        self.newest(side).is_some_and(|run| is_late(MODELS[self.model_in(side)], run, now_ms))
    }

    // ---- what to fetch

    /// The frames to have at hand that aren't yet, most wanted first.
    pub(super) fn to_fetch(&self, now_ms: i64, pace: Pace) -> Vec<Frame> {
        self.near(now_ms, pace).into_iter().filter(|frame| !self.holds(frame)).collect()
    }

    /// The frames to have at hand, most wanted first: as many as there's room for, or those fetched last would push out others
    /// that are then fetched again. How large one is shows once another like it is here.
    fn near(&self, now_ms: i64, pace: Pace) -> Vec<Frame> {
        let (steps, index) = self.reel(now_ms);
        let ahead = match self.older.through {
            _ if self.is_playing() => ((AHEAD_SECONDS / self.rest(&steps, index, pace)).ceil() as usize).min(MOST_AHEAD),
            Through::Hours => AHEAD,
            // The next step may as well be to the run before.
            Through::Runs => 1,
        };
        let coming = if self.is_playing() { self.coming(index, steps.len(), pace) } else { (index..steps.len()).collect() };
        let behind = match self.way {
            Way::Onward => index.checked_sub(1),
            Way::Back => Some(index + 1).filter(|next| *next < steps.len()),
        };
        let mut near: Vec<usize> = coming.into_iter().take(ahead + 1).collect();
        near.extend(behind.filter(|behind| !near.contains(behind)));
        let like = |frame: &Frame, held: &Frame| (held.model, held.field, held.run.fine) == (frame.model, frame.field, frame.run.fine);
        let size = |frame: &Frame| self.held.iter().filter(|held| like(frame, &held.0)).map(|held| held.1.bytes()).max().unwrap_or(0);
        let mut room = MOST_BYTES;
        let fits = |frame: &Frame| {
            let left = room.checked_sub(size(frame));
            room = left.unwrap_or(0);
            left.is_some()
        };
        // What's on show stays up until the oldest run is here to start from.
        let shown = self.step(now_ms).filter(|_| self.older.starting);
        let mut frames: Vec<Frame> = shown.iter().flat_map(|step| self.frames(step)).collect();
        for frame in near.into_iter().flat_map(|i| self.frames(&steps[i])) {
            if !frames.contains(&frame) {
                frames.push(frame);
            }
        }
        frames.into_iter().take_while(fits).collect()
    }

    /// The steps in the order that playing will show them from here, each where it first comes up.
    fn coming(&self, index: usize, count: usize, pace: Pace) -> Vec<usize> {
        let (mut coming, mut seen) = (Vec::new(), vec![false; count]);
        let mut next = Some((index, self.way));
        // Rocking takes up to twice through to reach them all.
        for _ in 0..2 * count {
            let Some((at, way)) = next.filter(|next| next.0 < count) else { break };
            if !std::mem::replace(&mut seen[at], true) {
                coming.push(at);
            }
            next = pace.ending.after(at, count, way);
        }
        coming
    }

    /// How long to stay on a step while playing, in seconds. Where some hours come in quarters, every step gets as long as the time to
    /// the one it's going to.
    pub(super) fn rest(&self, steps: &[Step], index: usize, pace: Pace) -> f64 {
        if self.older.through == Through::Runs {
            return RUN_SECONDS / pace.speed.times();
        }
        let hours = |pair: &[Step]| (pair[1].ms - pair[0].ms) as f64 / HOUR_MS as f64;
        if !steps.windows(2).any(|pair| hours(pair) < 1.0) {
            return FRAME_SECONDS / pace.speed.times();
        }
        let from = if self.way == Way::Back { index.saturating_sub(1) } else { index };
        self.sides().len() as f64 * HOUR_SECONDS * steps[from..].windows(2).next().map_or(1.0, hours).min(1.0) / pace.speed.times()
    }

    pub(super) fn keep(&mut self, frame: Frame, picture: Arc<Picture>, now_ms: i64, pace: Pace) {
        self.held.retain(|held| held.0 != frame);
        self.held.push((frame, picture));
        let (models, field, shown) = (self.models().collect::<Vec<_>>(), self.field(), self.step(now_ms).map_or(now_ms, |step| step.ms));
        let near = self.near(now_ms, pace);
        let (steps, index) = self.reel(now_ms);
        let through = self.older.through;
        let coming = if self.is_playing() { self.coming(index, steps.len(), pace) } else { Vec::new() };
        let coming: Vec<(i64, Vec<Frame>)> = coming.into_iter().map(|i| (steps[i].ms, self.frames(&steps[i]).collect())).collect();
        // Hours go by with whichever run's pictures are here, but the runs for one hour each need their own.
        let comes = |(ms, frames): &(i64, Vec<Frame>), frame: &Frame| match through {
            Through::Hours => *ms == frame.run.at(frame.lead),
            Through::Runs => frames.contains(frame),
        };
        let run_shown = self.chosen_run().or(self.newest_at(shown).map(|newest| newest.run.ms)).unwrap_or(shown);
        // Those wanted now stay. Another field's go first, then those that playing will come to last, or that are furthest from the one
        // on show.
        let use_of = |frame: &Frame| {
            let ms = frame.run.at(frame.lead);
            let turns = coming.iter().position(|step| comes(step, frame)).unwrap_or(coming.len());
            let (away, behind) = ((ms - shown).abs(), ms < shown);
            (
                !near.contains(frame),
                !models.contains(&frame.model) || frame.field != field,
                turns,
                away * if behind { 3 } else { 1 },
                (frame.run.ms - run_shown).abs(),
            )
        };
        while self.held.iter().map(|held| held.1.bytes()).sum::<usize>() > MOST_BYTES && self.held.len() > 1 {
            let least = (0..self.held.len()).max_by_key(|&i| use_of(&self.held[i].0)).expect("there's more than one");
            self.held.remove(least);
        }
    }

    pub(super) fn hear(&mut self, update: Update, now_ms: i64, pace: Pace) {
        match update {
            Update::Runs(model, runs, looked) => {
                runs.iter().for_each(|listed| self.hear_of_run(model, listed, now_ms));
                (self.runs[model], self.looked[model]) = (runs, looked);
                self.links[model] = Link::Live;
            }
            Update::Past(model, listed) => {
                self.hear_of_run(model, &listed, now_ms);
                self.links[model] = Link::Live;
            }
            Update::Matched(pair) => self.matched = Some(pair),
            Update::Offline(model) => self.links[model] = Link::Offline,
            Update::Got(frame, picture) => {
                self.keep(frame, picture, now_ms, pace);
                self.links[frame.model] = Link::Live;
                if let Some(feed) = &self.feed {
                    feed.heard(&frame);
                }
            }
            Update::Bad(frame, fault) => {
                self.bad.push((frame, fault, now_ms));
                if let Some(feed) = &self.feed {
                    feed.heard(&frame);
                }
            }
        }
    }

    /// Follows the clock: hours pass, damaged files are worth another try, and what nobody looks at is dropped.
    fn tidy(&mut self, now_ms: i64) {
        self.bad.retain(|bad| now_ms - bad.2 < BAD_MS);
        self.tidy_runs(now_ms);
        self.held.retain(|(frame, _)| frame.run.at(frame.lead) > now_ms - HOUR_MS);
        if !self.on && self.closed_ms.is_some_and(|at| now_ms - at > LINGER_MS) {
            self.held.clear();
        }
    }
}

impl State {
    pub fn toggle_forecast(&mut self) {
        if self.forecast.on { self.hide_forecast() } else { self.show_forecast() }
    }

    pub fn show_forecast(&mut self) {
        if self.forecast.on {
            return;
        }
        self.close_menu();
        self.put_radar_aside();
        self.drop_rainfall();
        // What belongs to the radar or to now would be out of place.
        (self.hovered_site, self.cells.selected) = (None, None);
        self.forecast.on = true;
        (self.forecast.at, self.forecast.next_frame, self.forecast.closed_ms) = (None, None, None);
        self.forecast.way = Way::Onward;
        self.forecast.forget_run(now_ms());
        self.await_forecast();
        self.steer_forecast();
    }

    /// Nothing is known of the servers of models that weren't on show.
    fn await_forecast(&mut self) {
        let link = if self.is_online() { Link::Connecting } else { Link::Offline };
        for model in (0..MODELS.len()).filter(|model| !self.forecast.following.contains(model)) {
            self.forecast.links[model] = link;
        }
    }

    /// Brings back the radar as it was left.
    pub fn hide_forecast(&mut self) {
        if self.drop_forecast() {
            self.close_menu();
            self.bring_radar_back();
        }
    }

    /// Takes the forecast off the map. Says whether it was there.
    pub fn drop_forecast(&mut self) -> bool {
        let was_on = std::mem::take(&mut self.forecast.on);
        if was_on {
            self.forecast.beside = None;
            self.forecast.forget_run(now_ms());
            self.forecast.older.listing = false;
            (self.forecast.next_frame, self.forecast.credit_open, self.forecast.closed_ms) = (None, false, Some(now_ms()));
            self.close_sounding();
            self.steer_forecast();
        }
        was_on
    }

    /// Shows a model's forecast for the same time, or the nearest it has. In a split map it goes to the half in focus, and
    /// one the other half has changes places with it.
    pub fn choose_model(&mut self, model: usize) {
        if model == self.forecast.model || !self.forecast.can_choose(model) {
            return;
        }
        self.leave_runs();
        if let Some(beside) = self.forecast.beside.as_mut().filter(|beside| beside.model == model) {
            beside.model = self.forecast.model;
        }
        self.forecast.model = model;
        self.forecast.credit_open = false;
        self.await_forecast();
        self.steer_forecast();
    }

    /// The next one that isn't on show yet.
    pub fn next_model(&mut self) {
        let next = (1..MODELS.len()).map(|by| (self.forecast.model + by) % MODELS.len());
        if let Some(model) = { next }.find(|model| self.forecast.models().all(|shown| shown != *model) && self.forecast.can_choose(*model)) {
            self.choose_model(model);
        }
    }

    /// Splits the map for a second model beside the one on show, or goes back to the one in focus.
    pub fn toggle_beside(&mut self) {
        self.forecast.credit_open = false;
        self.leave_runs();
        self.forecast.beside = match self.forecast.beside {
            Some(_) => None,
            None => Some(Beside { focus: Side::Left, model: self.forecast.best_beside(now_ms()) }),
        };
        self.await_forecast();
        self.steer_forecast();
    }

    pub fn choose_field(&mut self, field: Field) {
        self.forecast.chosen = field;
        self.steer_forecast();
    }

    pub fn next_field(&mut self) {
        let now = self.forecast.field();
        let fields: Vec<Field> = self.forecast.fields().into_iter().filter(|field| field.view() == now.view()).collect();
        let at = fields.iter().position(|field| *field == now).unwrap_or(0);
        self.choose_field(fields[(at + 1) % fields.len()]);
    }

    /// The time the forecast on show is for, in Unix milliseconds.
    pub fn forecast_ms(&self) -> Option<i64> {
        if !self.forecast.on {
            return None;
        }
        Some(self.forecast.step(now_ms())?.ms)
    }

    pub fn forecast_picture(&self, side: Side) -> Option<&Arc<Picture>> {
        if !self.forecast.on {
            return None;
        }
        self.forecast.picture_in(side, &self.forecast.step(now_ms())?)
    }

    // ---- moving through time

    fn show_step(&mut self, index: usize) {
        let steps = self.forecast.steps(now_ms());
        self.forecast.at = steps.get(index).or(steps.last()).map(|step| step.ms).filter(|_| index > 0);
        self.steer_forecast();
    }

    /// Shows one of the hours or runs that are gone through.
    pub(super) fn show_reel(&mut self, reel: &[Step], index: usize) {
        match reel.get(index).and_then(|step| Some((step.ms, step.source(Side::Left)?.run.ms))) {
            Some((at, run)) if self.forecast.older.through == Through::Runs => {
                self.forecast.show_run(run, at, now_ms());
                self.steer_forecast();
            }
            _ => self.show_step(index),
        }
    }

    /// Stops playing, whichever it is.
    fn pause_forecast(&mut self) {
        if self.forecast.next_frame.take().is_some() && self.forecast.older.through == Through::Runs {
            self.forecast.rest_on_run(now_ms());
        }
    }

    /// Shows the hour nearest a time, once there's one.
    pub fn show_forecast_at(&mut self, ms: i64) {
        self.forecast.at = Some(ms);
        self.steer_forecast();
    }

    fn go_by_hours(&mut self) {
        self.pause_forecast();
        self.forecast.way = Way::Onward;
        self.forecast.go_by_hours(now_ms());
    }

    pub fn step_forecast(&mut self, by: i32) {
        self.go_by_hours();
        let steps = self.forecast.steps(now_ms());
        self.show_step(self.forecast.index(&steps).saturating_add_signed(by as isize));
    }

    /// Pauses on the hour nearest a point along the timeline, from 0 at the first to 1 at the last.
    pub fn scrub_forecast(&mut self, along: f32) {
        self.go_by_hours();
        let steps = self.forecast.steps(now_ms());
        let away = |step: &Step| (along_steps(&steps, step.ms) - along).abs();
        let nearest = (0..steps.len()).min_by(|&a, &b| away(&steps[a]).total_cmp(&away(&steps[b])));
        self.show_step(nearest.unwrap_or(0));
    }

    /// Plays on from the step on show, or pauses. From the last it starts over, unless it's to rock back from there.
    pub fn play_forecast(&mut self) {
        if self.forecast.is_playing() {
            self.pause_forecast();
        } else {
            self.forecast.go_by_hours(now_ms());
            let steps = self.forecast.steps(now_ms());
            if self.forecast.index(&steps) + 1 >= steps.len() && self.playback.pace.ending != Ending::Rock {
                self.show_step(0);
            }
            self.forecast.rounds = 0;
            self.forecast.next_frame = Some(self.now + self.forecast.rest(&steps, self.forecast.index(&steps), self.playback.pace));
        }
        self.steer_forecast();
    }

    /// Has a playing forecast stay on the step on show for as long as it should, or stop if there's nothing after it.
    pub(super) fn rest_on_step(&mut self) {
        let (pace, (steps, index)) = (self.playback.pace, self.forecast.reel(now_ms()));
        let is_last = index + 1 >= steps.len();
        self.forecast.rounds += is_last as u32;
        let goes_on = pace.ending.after(index, steps.len(), self.forecast.way).is_some() && !(is_last && self.forecast.rounds >= MOST_ROUNDS);
        if !goes_on {
            return self.pause_forecast();
        }
        let rest = self.forecast.rest(&steps, index, pace);
        self.forecast.next_frame = Some(self.now + if is_last { rest.max(LOOP_REST_SECONDS) } else { rest });
    }

    /// Moves a playing forecast on when it's time, once the next step is here. Says whether it moved.
    pub fn play_on(&mut self) -> bool {
        if self.forecast.next_frame.is_none_or(|at| self.now < at) {
            return false;
        }
        if self.forecast.older.starting {
            return self.start_runs();
        }
        let (steps, index) = self.forecast.reel(now_ms());
        let next = self.playback.pace.ending.after(index, steps.len(), self.forecast.way);
        match next.and_then(|(next, way)| Some((next, way, steps.get(next)?))) {
            None => self.pause_forecast(),
            Some((next, way, step)) if self.forecast.can_show(step) => {
                self.forecast.way = way;
                self.show_reel(&steps, next);
                self.rest_on_step();
            }
            // It's told when a picture lands.
            Some(_) => return false,
        }
        true
    }

    // ---- the feed

    /// Has the feed follow what's on show, and rest when nothing is or nobody can see it. Cheap enough to call often.
    pub fn steer_forecast(&mut self) {
        let now = now_ms();
        self.forecast.tidy(now);
        // A snapshot's made-up pictures stand in for the feed's.
        let looking = self.forecast.on && self.is_in_sight() && self.is_online() && !self.staged;
        self.steer_runs(looking);
        let following: Vec<usize> = if looking { self.forecast.models().collect() } else { Vec::new() };
        let wanted = if looking { self.forecast.to_fetch(now, self.playback.pace) } else { Vec::new() };
        let Some(feed) = &self.forecast.feed else { return };
        if following != self.forecast.following {
            feed.follow(following.clone());
            self.forecast.following = following;
        }
        if wanted != self.forecast.wanted {
            feed.want(wanted.clone());
            self.forecast.wanted = wanted;
        }
    }

    pub fn hear_forecast(&mut self, update: Update) {
        if self.staged {
            return;
        }
        self.forecast.hear(update, now_ms(), self.playback.pace);
        self.steer_forecast();
    }

    /// There's nothing more to wait for.
    pub fn is_forecast_settled(&self) -> bool {
        let is_busy = (self.forecast.older.is_waiting() || self.forecast.older.is_looking()) && self.forecast.link_in(Side::Left) != Link::Offline;
        !self.forecast.on || !is_busy && self.forecast.sides().iter().all(|side| self.forecast.status_in(*side, now_ms()) != Status::Loading)
    }

    /// Puts made-up pictures on the map, for a scene.
    pub fn show_example_forecast(&mut self, model: usize, run: Run, leads: Vec<Lead>, pictures: Vec<Picture>) {
        self.staged = true;
        self.forecast.on = true;
        (self.forecast.model, self.forecast.links[model]) = (model, Link::Live);
        // A run with finer files has the others too.
        let files = [run, Run { fine: false, ..run }];
        self.forecast.runs[model] = files[..if run.fine { 2 } else { 1 }].iter().map(|run| Listed { run: *run, leads: leads.clone() }).collect();
        if let Some(first) = pictures.first() {
            (self.forecast.chosen, self.forecast.at) = (first.field, Some(first.valid_ms()));
        }
        self.forecast.held = pictures
            .into_iter()
            .map(|p| {
                (Frame { model, field: p.field, run: p.run, lead: p.lead, since: Lead::START }, Arc::new(Picture { members: MODELS[model].members(), ..p }))
            })
            .collect();
    }

    /// Puts another model beside made-up pictures, with a storm of its own two hours behind.
    pub fn show_example_beside(&mut self, model: usize) {
        let Some(newest) = self.forecast.newest(Side::Left) else { return };
        let run = Run::new(newest.ms.div_euclid(6 * HOUR_MS) * 6 * HOUR_MS);
        let field = self.forecast.field();
        self.forecast.runs[model] = vec![Listed { run, leads: MODELS[model].leads(run) }];
        self.forecast.links[model] = Link::Live;
        for ms in self.forecast.held.iter().map(|held| held.1.valid_ms()).collect::<Vec<_>>() {
            let lead = Lead::minutes(((ms - run.ms) / 60_000) as u16);
            let picture =
                Picture { lead, run, members: MODELS[model].members(), ..Picture::example(field, run, Lead::hours(lead.in_hours().saturating_sub(12))) };
            self.forecast.held.push((Frame { model, field, run, lead, since: Lead::START }, Arc::new(picture)));
        }
        self.forecast.beside = Some(Beside { focus: Side::Left, model });
    }
}

/// Adds the times that an older run has to those of newer ones. Its quarter hours only go past the last of theirs: in between, each
/// step would switch from one run to the other and back.
fn fill_in<T>(times: &mut BTreeMap<i64, T>, older: impl Iterator<Item = (i64, T)>) {
    let reach = times.last_key_value().map(|last| *last.0);
    for (ms, from) in older.filter(|(ms, _)| ms % HOUR_MS == 0 || reach.is_none_or(|reach| *ms > reach)) {
        times.entry(ms).or_insert(from);
    }
}

/// Whether two models can go side by side. The Euro ensemble and the National Blend have nothing in common.
fn share_a_field(a: usize, b: usize) -> bool {
    MODELS[a].fields().iter().any(|field| MODELS[b].fields().contains(field))
}

/// Where a time sits between the first step and the last, from 0 to 1.
pub fn along_steps(steps: &[Step], ms: i64) -> f32 {
    match steps {
        [first, .., last] => (ms - first.ms) as f32 / (last.ms - first.ms) as f32,
        _ => 0.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::Command;
    use crate::forecast::grid::Grid;
    use crate::layers::Layer;
    use crate::playback::Speed;
    use rune::{Key, KeyEvent, Tx};

    /// On the hour, at noon in UTC.
    const NOON: i64 = 20_800 * 24 * HOUR_MS + 12 * HOUR_MS;

    const ONCE: Pace = Pace { speed: Speed::Normal, ending: Ending::Stop };

    fn run(hours_after_noon: i64) -> Run {
        Run::new(NOON + hours_after_noon * HOUR_MS)
    }

    fn picture(field: Field, run: Run, at: u16) -> Arc<Picture> {
        let grid = Grid::lat_lon(2, 2, [30.0, -100.0], [31.0, -99.0], false).unwrap();
        Arc::new(Picture::new(field, run, Lead::hours(at), grid, vec![1; 4], Vec::new()))
    }

    fn forecast(runs: Vec<Listed>) -> Forecast {
        let mut forecast = Forecast::kept(&Kept::default());
        (forecast.on, forecast.runs[0]) = (true, runs);
        forecast
    }

    fn hours(hours: impl IntoIterator<Item = u16>) -> Vec<Lead> {
        hours.into_iter().map(Lead::hours).collect()
    }

    fn hour(run: Run, hours: u16) -> Source {
        Source::new(run, Lead::hours(hours))
    }

    fn step(run: Run, hours: u16) -> Step {
        Step { ms: run.at(Lead::hours(hours)), from: [Some(hour(run, hours)), None] }
    }

    /// The hour of the run that the whole map shows.
    fn hour_shown(f: &Forecast, now_ms: i64) -> u16 {
        f.step(now_ms).unwrap().source(Side::Left).unwrap().lead.in_hours()
    }

    fn model(id: &str) -> usize {
        MODELS.iter().position(|model| model.id() == id).unwrap()
    }

    #[test]
    fn each_hour_comes_from_the_newest_run_that_has_it() {
        let mut f = forecast(vec![Listed { run: run(0), leads: hours([1, 2]) }, Listed { run: run(-1), leads: hours(1..=5) }]);
        let from = |f: &Forecast, now| f.steps(now).iter().map(|s| ((s.ms - NOON) / HOUR_MS, s.source(Side::Left).unwrap().run == run(0))).collect::<Vec<_>>();
        assert_eq!(from(&f, NOON + 1), [(1, true), (2, true), (3, false), (4, false)]);
        assert_eq!(from(&f, NOON + HOUR_MS), [(2, true), (3, false), (4, false)], "an hour that has come isn't a forecast");
        // A damaged file gives way to the run before, and an hour no run has is left out.
        f.hear(Update::Bad(f.frame(0, hour(run(0), 2)), Fault::Damaged), NOON, ONCE);
        f.hear(Update::Bad(f.frame(0, hour(run(-1), 5)), Fault::Damaged), NOON, ONCE);
        assert_eq!(from(&f, NOON + 1), [(1, true), (2, false), (3, false)]);
        f.tidy(NOON + BAD_MS);
        assert_eq!(from(&f, NOON + 1).len(), 4, "it's worth another try later");
    }

    #[test]
    fn the_time_chosen_stays_as_runs_and_models_change() {
        let mut f = forecast(vec![Listed { run: run(-6), leads: hours(1..=48) }]);
        assert_eq!(f.step(NOON).unwrap().ms, NOON + HOUR_MS, "it opens on the next hour");
        f.at = Some(NOON + 10 * HOUR_MS);
        f.hear(Update::Runs(0, vec![Listed { run: run(0), leads: hours([1, 2]) }, Listed { run: run(-6), leads: hours(1..=48) }], Looked::Through), NOON, ONCE);
        assert_eq!(f.step(NOON), Some(step(run(-6), 16)));
        f.model = model("ifs");
        assert_eq!(f.step(NOON), None);
        f.runs[f.model] = vec![Listed { run: run(0), leads: hours([3, 6, 9, 12]) }];
        assert_eq!(hour_shown(&f, NOON), 9, "the nearest it has");
        f.runs[f.model] = vec![Listed { run: run(0), leads: hours([9, 10]) }];
        assert_eq!(hour_shown(&f, NOON), 10);
    }

    #[test]
    fn hours_without_the_field_are_left_out() {
        let blend = model("nbm");
        let mut f = Forecast::kept(&Kept { model: "nbm".into(), field: Field::Temperature });
        f.runs[blend] = vec![Listed { run: run(0), leads: hours(1..=12) }];
        assert_eq!(f.steps(NOON).len(), 12);
        f.at = Some(NOON + 7 * HOUR_MS);
        f.chosen = Field::Precipitation;
        assert!(
            f.steps(NOON).iter().all(|step| MODELS[blend].has(run(0), step.source(Side::Left).unwrap().lead, Field::Precipitation)) && f.steps(NOON).len() < 12
        );
        assert_eq!(hour_shown(&f, NOON), 6);
    }

    #[test]
    fn a_model_without_a_field_shows_the_nearest_thing_and_the_choice_is_kept() {
        let mut f = Forecast::kept(&Kept { model: "ifs".into(), field: Field::Radar });
        assert_eq!((f.model().id(), f.field()), ("ifs", Field::Rate));
        f.model = 0;
        assert_eq!(f.field(), Field::Radar);
        for (i, model) in MODELS.iter().enumerate() {
            f.model = i;
            for field in Field::ALL {
                f.chosen = field;
                assert!(model.fields().contains(&f.field()), "{} {field:?}", model.id());
            }
        }
        f.chosen = Field::Helicity;
        assert_eq!(f.to_keep().field, Field::Helicity);
        assert_eq!(Forecast::kept(&Kept { model: "gone".into(), field: Field::Wind }).model, 0, "a model that's no longer here");
        assert!(!f.on, "Doppler opens on live radar");
    }

    #[test]
    fn a_picture_shows_only_for_its_own_model_field_and_time() {
        let mut f = forecast(vec![Listed { run: run(0), leads: hours([1, 2]) }, Listed { run: run(-1), leads: hours(1..=5) }]);
        let step = f.step(NOON).unwrap();
        f.keep(f.frame(0, hour(run(-1), 3)), picture(Field::Radar, run(-1), 3), NOON, ONCE);
        assert!(f.picture_in(Side::Left, &step).is_none(), "another hour's");
        // An older run's stands in for the same hour, and says whose it is, until the newest one comes.
        f.keep(f.frame(0, hour(run(-1), 2)), picture(Field::Radar, run(-1), 2), NOON, ONCE);
        assert_eq!(f.picture_in(Side::Left, &step).unwrap().run, run(-1));
        assert!(!f.has(&step) && f.to_fetch(NOON, ONCE)[0] == f.frame(0, hour(run(0), 1)), "it's still wanted");
        f.keep(f.frame(0, hour(run(0), 1)), picture(Field::Radar, run(0), 1), NOON, ONCE);
        assert_eq!(f.picture_in(Side::Left, &step).unwrap().run, run(0));
        f.chosen = Field::Temperature;
        assert!(f.picture_in(Side::Left, &step).is_none(), "another field's");
        (f.chosen, f.model) = (Field::Radar, 1);
        assert!(f.picture_in(Side::Left, &step).is_none(), "another model's");
    }

    #[test]
    fn only_what_is_on_show_and_a_little_more_is_fetched_or_kept() {
        let mut f = forecast(vec![Listed { run: run(0), leads: hours(1..=48) }]);
        f.at = Some(NOON + 10 * HOUR_MS);
        let wanted = |f: &Forecast| f.to_fetch(NOON, ONCE).iter().map(|frame| frame.lead.in_hours()).collect::<Vec<_>>();
        assert_eq!(wanted(&f), [10, 11, 12, 9]);
        f.next_frame = Some(0.0);
        assert_eq!(wanted(&f).len(), 8);
        let big = |hour| Arc::new(Picture { codes: vec![1; 8 << 20], ..Arc::into_inner(picture(Field::Radar, run(0), hour)).unwrap() });
        for at in 1..=14 {
            f.keep(f.frame(0, hour(run(0), at)), big(at), NOON, ONCE);
        }
        assert!(f.held.iter().map(|held| held.1.bytes()).sum::<usize>() <= MOST_BYTES);
        assert!((10..=14).all(|hour| f.has(&step(run(0), hour))), "those ahead stay");
        (f.on, f.closed_ms) = (false, Some(NOON));
        f.tidy(NOON + LINGER_MS + 1);
        assert!(f.held.is_empty(), "nobody's looking");
    }

    #[test]
    fn a_newer_run_beats_a_finer_one_and_finer_files_beat_the_rest() {
        let mut f = forecast(vec![
            Listed { run: run(0), leads: hours([1, 2]) },
            Listed { run: run(-1).finer(), leads: hours([2, 3, 4]) },
            Listed { run: run(-1), leads: hours(1..=5) },
        ]);
        let from = |f: &Forecast| f.steps(NOON).iter().map(|s| s.source(Side::Left).unwrap()).collect::<Vec<_>>();
        assert_eq!(from(&f), [hour(run(0), 1), hour(run(0), 2), hour(run(-1).finer(), 4), hour(run(-1), 5)]);
        // A damaged finer file gives way to the same run's other.
        f.hear(Update::Bad(f.frame(0, hour(run(-1).finer(), 4)), Fault::Damaged), NOON, ONCE);
        assert_eq!(from(&f)[2], hour(run(-1), 4));
        // The coarser picture stays up until the finer one is here.
        f.runs[0].insert(0, Listed { run: run(0).finer(), leads: hours([1, 2]) });
        f.keep(f.frame(0, hour(run(0), 1)), picture(Field::Radar, run(0), 1), NOON, ONCE);
        let step = f.step(NOON).unwrap();
        assert_eq!((step.source(Side::Left).unwrap().run, f.picture_in(Side::Left, &step).unwrap().run), (run(0).finer(), run(0)));
        f.keep(f.frame(0, hour(run(0).finer(), 1)), picture(Field::Radar, run(0).finer(), 1), NOON, ONCE);
        assert_eq!(f.picture_in(Side::Left, &step).unwrap().run, run(0).finer());
    }

    #[test]
    fn playing_large_pictures_never_fetches_one_twice() {
        for (mb, bearings) in [(13, 0), (13, 6), (60, 0)] {
            let mut f = forecast(vec![Listed { run: run(0), leads: hours(1..=48) }]);
            let large = |hour| {
                Arc::new(Picture {
                    codes: vec![1; mb << 19],
                    bearings: vec![0; bearings << 20],
                    ..Arc::into_inner(picture(Field::Radar, run(0), hour)).unwrap()
                })
            };
            // Smaller ones for the same hours, from an earlier run, don't get in the way.
            f.held = (1..=8)
                .map(|at| {
                    (
                        f.frame(0, hour(run(-1), at + 1)),
                        Arc::new(Picture { codes: vec![1; 1 << 20], ..Arc::into_inner(picture(Field::Radar, run(-1), at + 1)).unwrap() }),
                    )
                })
                .collect();
            f.next_frame = Some(0.0);
            let mut fetched = Vec::new();
            for hour in 1..=48 {
                f.at = Some(run(0).at(Lead::hours(hour)));
                while let Some(frame) = f.to_fetch(NOON, ONCE).first().copied() {
                    assert!(!fetched.contains(&frame), "{frame:?} again, at {mb} MB each");
                    fetched.push(frame);
                    f.keep(frame, large(frame.lead.in_hours()), NOON, ONCE);
                    assert!(f.held.iter().map(|held| held.1.bytes()).sum::<usize>() <= MOST_BYTES);
                }
                assert!(f.has(&f.step(NOON).unwrap()));
            }
            assert_eq!(fetched.len(), 48);
        }
    }

    /// Plays a day of pictures so large that only some fit, turn by turn, and gives the hours fetched and the hours shown.
    fn play_large(pace: Pace, mb: usize, turns: usize) -> (Vec<u16>, Vec<u16>) {
        let mut f = forecast(vec![Listed { run: run(0), leads: hours(1..=24) }]);
        let large = |hour| Arc::new(Picture { codes: vec![1; mb << 19], ..Arc::into_inner(picture(Field::Radar, run(0), hour)).unwrap() });
        f.next_frame = Some(0.0);
        let (mut fetched, mut shown) = (Vec::new(), Vec::new());
        for _ in 0..turns {
            while let Some(frame) = f.to_fetch(NOON, pace).first().copied() {
                fetched.push(frame.lead.in_hours());
                f.keep(frame, large(frame.lead.in_hours()), NOON, pace);
                assert!(f.held.iter().map(|held| held.1.bytes()).sum::<usize>() <= MOST_BYTES);
            }
            let (steps, step) = (f.steps(NOON), f.step(NOON).unwrap());
            assert!(f.has(&step));
            shown.push(hour_shown(&f, NOON));
            let Some((next, way)) = pace.ending.after(f.index(&steps), steps.len(), f.way) else { break };
            (f.at, f.way) = (Some(steps[next].ms), way);
        }
        (fetched, shown)
    }

    #[test]
    fn a_picture_fetched_for_a_loop_is_shown_before_it_is_dropped() {
        for ending in Ending::ALL {
            let (fetched, shown) = play_large(Pace { speed: Speed::Quadruple, ending }, 16, 100);
            for hour in 1..=24 {
                let times = |all: &[u16]| all.iter().filter(|other| **other == hour).count();
                // The last fetched may still be waiting its turn.
                assert!(times(&fetched) <= times(&shown) + 1, "{ending:?}: hour {hour} was fetched {} times and shown {}", times(&fetched), times(&shown));
            }
        }
    }

    #[test]
    fn what_a_loop_keeps_is_what_it_will_want_soonest() {
        for ending in [Ending::StartOver, Ending::Rock] {
            // Two thirds of the day fit.
            let (fetched, shown) = play_large(Pace { speed: Speed::Normal, ending }, 8, 100);
            assert!(fetched.len() * 3 < shown.len() * 2, "{ending:?}: {} fetched for {} shown", fetched.len(), shown.len());
        }
    }

    #[test]
    fn a_loop_that_fits_in_memory_is_fetched_once() {
        for ending in Ending::ALL {
            let pace = Pace { speed: Speed::Normal, ending };
            let mut f = forecast(vec![Listed { run: run(0), leads: hours(1..=24) }]);
            f.next_frame = Some(0.0);
            let mut fetched = 0;
            for _ in 0..100 {
                while let Some(frame) = f.to_fetch(NOON, pace).first().copied() {
                    fetched += 1;
                    f.keep(frame, picture(Field::Radar, run(0), frame.lead.in_hours()), NOON, pace);
                }
                let steps = f.steps(NOON);
                let Some((next, way)) = ending.after(f.index(&steps), steps.len(), f.way) else { break };
                (f.at, f.way) = (Some(steps[next].ms), way);
            }
            assert_eq!(fetched, 24, "{ending:?}");
        }
    }

    #[test]
    fn what_is_loaded_ahead_is_what_plays_next() {
        let mut f = forecast(vec![Listed { run: run(0), leads: hours(1..=48) }]);
        let wanted =
            |f: &Forecast, ending| f.to_fetch(NOON, Pace { speed: Speed::Normal, ending }).iter().map(|frame| frame.lead.in_hours()).collect::<Vec<_>>();
        (f.at, f.next_frame) = (Some(NOON + 46 * HOUR_MS), Some(0.0));
        assert_eq!(wanted(&f, Ending::Stop), [46, 47, 48, 45]);
        assert_eq!(wanted(&f, Ending::StartOver), [46, 47, 48, 1, 2, 3, 4, 45]);
        assert_eq!(wanted(&f, Ending::Rock), [46, 47, 48, 45, 44, 43, 42]);
        (f.at, f.way) = (Some(NOON + 20 * HOUR_MS), Way::Back);
        assert_eq!(wanted(&f, Ending::Rock), [20, 19, 18, 17, 16, 15, 14, 21]);
        let fast = f.to_fetch(NOON, Pace { speed: Speed::Quadruple, ending: Ending::Rock }).len();
        assert_eq!(fast, MOST_AHEAD + 2);
        f.next_frame = None;
        f.way = Way::Onward;
        assert_eq!(wanted(&f, Ending::Rock), [20, 21, 22, 19], "a paused one loads as it always has");
    }

    fn shown(held: &[u16]) -> State {
        let mut s = State::new();
        let start = Run::new(now_ms().div_euclid(HOUR_MS) * HOUR_MS);
        s.show_example_forecast(0, start, hours(1..=4), held.iter().map(|hour| Picture::example(Field::Wind, start, Lead::hours(*hour))).collect());
        s
    }

    #[test]
    fn playing_waits_for_the_next_hour_and_stops_at_the_last() {
        let hour = |s: &State| hour_shown(&s.forecast, now_ms());
        let mut s = shown(&[1, 2, 4]);
        s.set_ending(Ending::Stop);
        let turn = |s: &mut State| {
            s.now += 1.0;
            s.play_on();
            hour(s)
        };
        s.play_forecast();
        assert_eq!([turn(&mut s), turn(&mut s)], [2, 2], "the third hasn't come");
        assert!(s.forecast.is_playing());
        let start = s.forecast.newest(Side::Left).unwrap();
        s.forecast.keep(
            s.forecast.frame(0, Source::new(start, Lead::hours(3))),
            Arc::new(Picture::example(Field::Wind, start, Lead::hours(3))),
            now_ms(),
            ONCE,
        );
        assert_eq!([turn(&mut s), turn(&mut s), turn(&mut s)], [3, 4, 4]);
        assert!(!s.forecast.is_playing(), "it doesn't start over by itself");
        s.play_forecast();
        assert_eq!(hour(&s), 1, "but does when asked");
        s.step_forecast(1);
        assert!(hour(&s) == 2 && !s.forecast.is_playing(), "a step pauses it");
        s.scrub_forecast(1.0);
        assert_eq!(hour(&s), 4);
        s.scrub_forecast(-3.0);
        assert_eq!(hour(&s), 1);
    }

    /// The hours shown over so many turns, each long enough for the last to have rested.
    fn turns(s: &mut State, count: usize) -> Vec<u16> {
        (0..count)
            .map(|_| {
                s.now += 2.0;
                s.play_on();
                hour_shown(&s.forecast, now_ms())
            })
            .collect()
    }

    #[test]
    fn a_forecast_starts_over_or_rocks_as_asked() {
        let mut s = shown(&[1, 2, 3, 4]);
        s.set_ending(Ending::StartOver);
        s.play_forecast();
        assert_eq!(turns(&mut s, 5), [2, 3, 4, 1, 2]);
        s.set_ending(Ending::Rock);
        assert_eq!(turns(&mut s, 8), [3, 4, 3, 2, 1, 2, 3, 4]);
        assert_eq!(turns(&mut s, 1), [3]);
        s.play_forecast();
        s.play_forecast();
        assert_eq!(turns(&mut s, 1), [2], "a pause doesn't turn it round");
        s.step_forecast(1);
        s.play_forecast();
        assert_eq!(turns(&mut s, 1), [4], "but a step does");
        assert_eq!(turns(&mut s, 1), [3]);
        s.set_ending(Ending::StartOver);
        assert_eq!(turns(&mut s, 1), [4], "only rocking goes back");
    }

    #[test]
    fn rocking_back_waits_for_a_picture_that_has_not_come() {
        let mut s = shown(&[1, 3, 4]);
        s.set_ending(Ending::Rock);
        s.scrub_forecast(1.0);
        s.play_forecast();
        assert_eq!(turns(&mut s, 3), [3, 3, 3], "the second is on its way");
        assert!(s.forecast.is_playing());
    }

    #[test]
    fn a_loop_left_alone_stops_in_the_end() {
        for ending in [Ending::StartOver, Ending::Rock] {
            let mut s = shown(&[1, 2, 3, 4]);
            s.set_ending(ending);
            s.play_forecast();
            let times = turns(&mut s, 200).windows(2).filter(|pair| pair[0] != 4 && pair[1] == 4).count();
            assert_eq!((times, s.forecast.is_playing()), (MOST_ROUNDS as usize, false), "{ending:?}");
            s.play_forecast();
            turns(&mut s, 5);
            assert!(s.forecast.is_playing(), "and goes on when asked");
        }
    }

    #[test]
    fn a_step_rests_for_the_time_to_the_next_one_at_any_speed_and_either_way() {
        let mut f = forecast(vec![quarters(0, 2, 4)]);
        let steps = f.steps(NOON);
        // From the second hour, back to a quarter before it or on to an hour after.
        let second = steps.iter().position(|step| step.ms == NOON + 2 * HOUR_MS).unwrap();
        for speed in Speed::ALL {
            let pace = Pace { speed, ending: Ending::Rock };
            f.way = Way::Onward;
            assert!((f.rest(&steps, second, pace) - HOUR_SECONDS / speed.times()).abs() < 1e-9);
            f.way = Way::Back;
            assert!((f.rest(&steps, second, pace) - HOUR_SECONDS / 4.0 / speed.times()).abs() < 1e-9);
        }
    }

    #[test]
    fn scrubbing_goes_by_time_not_by_step() {
        let steps = [3, 6, 12, 15].map(|hour| step(run(0), hour));
        assert_eq!(steps.map(|s| along_steps(&steps, s.ms)), [0.0, 0.25, 0.75, 1.0]);
        assert_eq!((along_steps(&steps[..1], NOON), along_steps(&[], NOON)), (0.0, 0.0));
    }

    fn press(s: &mut State, key: Key) {
        s.on_key(&KeyEvent::from(key), &mut Tx::default());
    }

    #[test]
    fn keys_open_and_steer_a_forecast_and_lead_back_to_the_radar() {
        let mut s = State::new();
        (s.size, s.playback.at) = ([1280.0, 820.0], Some(5));
        let camera = s.camera;
        press(&mut s, Key::Text("f".into()));
        assert!(s.forecast.on && s.is_at_newest() && s.is_on(Command::Forecast) == Some(true));
        let first = s.forecast.model;
        press(&mut s, Key::Text("k".into()));
        assert_eq!(s.forecast.model, first + 1);
        let field = s.forecast.field();
        press(&mut s, Key::Text("q".into()));
        assert_ne!(s.forecast.field(), field);
        for live in [Command::Layer(Layer::Cells), Command::Layer(Layer::Satellite), Command::Layer(Layer::Stations), Command::HigherTilt, Command::NextRadar] {
            assert!(!s.can(live), "{live:?} is of now");
        }
        s.run(Command::HigherTilt, &mut Tx::default());
        press(&mut s, Key::Escape);
        assert!(!s.forecast.on && s.playback.at == Some(5) && s.camera == camera, "the radar is as it was");
        press(&mut s, Key::Text("k".into()));
        assert_eq!(s.forecast.model, first + 1, "it does nothing with no forecast on show");
        press(&mut s, Key::Text("f".into()));
        s.run(Command::Show(crate::palette::Product::Velocity), &mut Tx::default());
        assert!(!s.forecast.on && s.product == crate::palette::Product::Velocity, "a product is the radar's");
    }

    #[test]
    fn nothing_is_asked_for_unless_someone_can_see_it() {
        let mut s = State::new();
        s.forecast.feed = Some(Feed::silent());
        s.steer_forecast();
        assert!(s.forecast.following.is_empty());
        s.show_forecast();
        assert_eq!(s.forecast.following, [s.forecast.model]);
        s.hear_forecast(Update::Runs(s.forecast.model, vec![Listed { run: Run::new(now_ms() / HOUR_MS * HOUR_MS), leads: hours([1, 2]) }], Looked::Through));
        assert_eq!(s.forecast.wanted.len(), 2);
        s.hide_forecast();
        assert!(s.forecast.following.is_empty() && s.forecast.wanted.is_empty());
    }

    #[test]
    fn a_lost_connection_a_late_model_and_a_slow_one_are_told_apart() {
        let mut s = State::new();
        s.show_forecast();
        let id = s.forecast.model;
        assert_eq!(s.forecast.status_in(Side::Left, now_ms()), Status::Loading);
        s.hear_forecast(Update::Runs(id, Vec::new(), Looked::Through));
        assert_eq!(s.forecast.status_in(Side::Left, now_ms()), Status::NoRuns);
        s.hear_forecast(Update::Offline(id));
        assert_eq!(s.forecast.status_in(Side::Left, now_ms()), Status::Offline);
        s.hear_forecast(Update::Offline(id + 1));
        s.hear_forecast(Update::Runs(id, vec![Listed { run: Run::new(now_ms() / HOUR_MS * HOUR_MS), leads: hours([1, 2]) }], Looked::Through));
        assert_eq!(s.forecast.status_in(Side::Left, now_ms()), Status::Loading);
        let mut shown = shown(&[1]);
        shown.forecast.links.fill(Link::Offline);
        assert_eq!(shown.forecast.status_in(Side::Left, now_ms()), Status::Shown, "what's here stays on show");
    }

    #[test]
    fn older_runs_may_be_out_until_they_have_been_looked_for() {
        let mut s = State::new();
        s.show_forecast();
        let id = s.forecast.model;
        let start = now_ms() / HOUR_MS * HOUR_MS;
        let mut hear = |runs, looked| {
            s.hear_forecast(Update::Runs(id, runs, looked));
            s.forecast.status_in(Side::Left, now_ms())
        };
        // A new run's first files are for hours that have come already.
        let past = Listed { run: Run::new(start - 2 * HOUR_MS), leads: hours([1, 2]) };
        assert_eq!(hear(vec![past.clone()], Looked::SoFar), Status::Loading);
        assert_eq!(hear(vec![past.clone()], Looked::Through), Status::NoRuns, "now it's true");
        let before = Listed { run: Run::new(start - 6 * HOUR_MS), leads: hours(1..=48) };
        assert_eq!(hear(vec![past, before], Looked::Through), Status::Loading, "its hours are on their way");
    }

    // ---- two models side by side

    /// One model beside another, each with these runs and hours.
    fn pair(field: Field, [left, right]: [(&str, Vec<Listed>); 2]) -> Forecast {
        let mut f = Forecast::kept(&Kept { model: left.0.into(), field });
        (f.on, f.beside) = (true, Some(Beside { focus: Side::Left, model: model(right.0) }));
        f.runs[model(left.0)] = left.1;
        f.runs[model(right.0)] = right.1;
        f
    }

    fn listed(start: i64, whole: impl IntoIterator<Item = u16>) -> Listed {
        Listed { run: run(start), leads: hours(whole) }
    }

    /// Each time in hours after noon, with how long after noon the run started that each half has it from.
    fn times(f: &Forecast) -> Vec<(i64, [Option<i64>; 2])> {
        let after = |ms: i64| (ms - NOON) / HOUR_MS;
        f.steps(NOON).iter().map(|step| (after(step.ms), step.from.map(|from| from.map(|from| after(from.run.ms))))).collect()
    }

    #[test]
    fn halves_are_always_for_the_same_time_and_one_goes_on_alone_past_the_others_end() {
        let mut f = pair(Field::Temperature, [("hrrr", vec![listed(-1, 1..=7)]), ("ifs", vec![listed(-6, (3..=18).step_by(3))])]);
        let both = [Some(-1), Some(-6)];
        assert_eq!(times(&f), [(3, both), (6, both), (9, [None, Some(-6)]), (12, [None, Some(-6)])], "never 5 PM beside 6 PM");
        for step in f.steps(NOON) {
            assert!(step.from.iter().flatten().all(|from| from.run.at(from.lead) == step.ms));
        }
        f.at = Some(NOON + 12 * HOUR_MS);
        assert_eq!(f.status_in(Side::Left, NOON), Status::Ended(NOON + 6 * HOUR_MS));
        assert_eq!(f.status_in(Side::Right, NOON), Status::Loading);
        let before = f.steps(NOON);
        f.focus_on(Side::Right);
        assert_eq!((f.steps(NOON), f.model().id()), (before, "ifs"), "the timeline doesn't depend on the focus");
        // Until the other's runs are known, the first has the timeline to itself.
        f.runs[model("ifs")].clear();
        assert_eq!(times(&f).len(), 6);
        assert_eq!(f.status_in(Side::Right, NOON), Status::Loading);
    }

    #[test]
    fn totals_side_by_side_start_at_the_same_time() {
        let hrrr = || vec![listed(-1, 1..=18), listed(-6, 1..=48)];
        let mut f = pair(Field::Precipitation, [("hrrr", hrrr()), ("gfs", vec![listed(-6, 1..=20), listed(-12, 1..=50)])]);
        let times = times(&f);
        assert_eq!(times[0], (1, [Some(-6); 2]), "not the HRRR's newest run, which has five hours' less rain");
        assert!(times.iter().filter(|time| time.1.iter().all(Option::is_some)).all(|time| time.1[0] == time.1[1]));
        // Nor does a picture of another run stand in.
        let step = f.step(NOON).unwrap();
        f.keep(f.frame(0, hour(run(-1), 2)), picture(Field::Precipitation, run(-1), 2), NOON, ONCE);
        assert!(f.picture_in(Side::Left, &step).is_none());
        f.chosen = Field::Temperature;
        assert_eq!(f.step(NOON).unwrap().from[0].unwrap().run, run(-1), "which other fields do come from");

        let mut f = pair(Field::Precipitation, [("hrrr", vec![listed(-1, 1..=18)]), ("gfs", vec![listed(-6, 1..=20)])]);
        assert_eq!((f.steps(NOON).len(), f.status_in(Side::Left, NOON)), (0, Status::Loading), "older runs may yet turn up");
        f.hear(Update::Matched([model("hrrr"), model("gfs")]), NOON, ONCE);
        assert_eq!(f.status_in(Side::Left, NOON), Status::Unmatched);
    }

    #[test]
    fn finer_files_pair_with_a_run_that_started_with_them() {
        // Two of the Euro's finer hours are out, and all of its others.
        let euro = || vec![Listed { run: run(-6).finer(), leads: hours([9, 12]) }, Listed { run: run(-6), leads: hours((3..=30).step_by(3)) }];
        for flip in [false, true] {
            let models = [("ifs", euro()), ("gfs", vec![listed(-6, 1..=30)])];
            let f = pair(
                Field::Precipitation,
                if flip {
                    {
                        let [a, b] = models;
                        [b, a]
                    }
                } else {
                    models
                },
            );
            let side = if flip { Side::Right } else { Side::Left };
            let runs: Vec<_> = f.steps(NOON).iter().map(|s| s.source(side).unwrap()).map(|from| (from.run.fine, from.lead.in_hours())).collect();
            assert_eq!(runs[..4], [(true, 9), (true, 12), (false, 15), (false, 18)]);
            assert_eq!(runs.len(), 8);
        }
    }

    #[test]
    fn halves_show_a_field_that_both_models_have() {
        for left in MODELS {
            for right in MODELS.iter().filter(|right| right.id() != left.id()) {
                if !share_a_field(model(left.id()), model(right.id())) {
                    assert!(["nbm", "ifs_ens"].contains(&left.id()) && ["nbm", "ifs_ens"].contains(&right.id()));
                    continue;
                }
                for field in Field::ALL {
                    let f = pair(field, [(left.id(), Vec::new()), (right.id(), Vec::new())]);
                    assert!([left, right].iter().all(|model| model.fields().contains(&f.field())));
                    assert_eq!(f.lacks_chosen().is_some(), f.field() != field);
                }
            }
        }
        let f = pair(Field::Radar, [("gfs", Vec::new()), ("ifs", Vec::new())]);
        assert_eq!((f.field(), f.lacks_chosen()), (Field::Precipitation, Some((model("ifs"), Field::Radar))));
    }

    #[test]
    fn a_pair_is_off_until_asked_for_and_ends_with_the_forecast() {
        let mut s = State::new();
        s.on_resize([0.0, 0.0, 1280.0, 820.0]);
        press(&mut s, Key::Text("f".into()));
        assert!(!s.is_split());
        press(&mut s, Key::Text("v".into()));
        s.fit();
        assert!(s.is_split() && s.forecast.on && s.compare.is_none() && s.size == [640.0, 820.0]);
        let names = |s: &State| Side::BOTH.map(|side| MODELS[s.forecast.model_in(side)].id());
        assert_eq!(names(&s), ["hrrr", "rrfs"], "as detailed, and with simulated radar");
        // Another model goes to the half in focus, and never to both.
        s.focus_half(Side::Right);
        s.choose_model(model("gfs"));
        assert_eq!(names(&s), ["hrrr", "gfs"]);
        s.choose_model(model("hrrr"));
        assert_eq!(names(&s), ["gfs", "hrrr"], "they change places");
        press(&mut s, Key::Text("k".into()));
        assert_eq!(names(&s), ["gfs", "rrfs"]);
        press(&mut s, Key::Text("v".into()));
        assert!(!s.is_split() && s.forecast.model == model("rrfs"), "the one in focus stays");
        press(&mut s, Key::Text("v".into()));
        press(&mut s, Key::Escape);
        assert!(!s.forecast.on && !s.is_split());
        press(&mut s, Key::Text("f".into()));
        assert!(!s.is_split(), "it opens whole");
    }

    #[test]
    fn a_radars_halves_wait_under_a_forecast_and_are_left_alone() {
        let mut s = State::new();
        s.on_resize([0.0, 0.0, 1280.0, 820.0]);
        s.toggle_compare();
        let products = s.products();
        s.show_forecast();
        assert!(!s.is_split());
        s.toggle_compare();
        s.focus_half(Side::Right);
        s.hide_forecast();
        assert!(s.is_split() && s.products() == products && s.focus() == Side::Left);
    }

    #[test]
    fn the_model_beside_reaches_the_time_on_show() {
        let beside = |id: &str, field, ahead: i64| {
            let start = Run::new(NOON);
            let leads = MODELS[model(id)].leads(start);
            let mut f = Forecast::kept(&Kept { model: id.into(), field });
            f.runs[model(id)] = vec![Listed { run: start, leads }];
            f.at = Some(NOON + ahead * HOUR_MS);
            MODELS[f.best_beside(NOON)].id()
        };
        assert_eq!(beside("hrrr", Field::Radar, 6), "rrfs");
        assert_eq!(beside("gfs", Field::Temperature, 24), "ifs");
        assert_eq!(beside("gfs", Field::Radar, 240), "ifs", "no other has simulated radar that far ahead");
        assert_eq!(beside("nbm", Field::Snowfall, 240), "gfs");
        assert_eq!(beside("aifs", Field::Rate, 48), "ifs");
    }

    #[test]
    fn both_halves_are_fetched_and_playing_waits_for_both() {
        let mut f = pair(Field::Wind, [("hrrr", vec![listed(0, 1..=4)]), ("rrfs", vec![listed(0, 1..=4)])]);
        let asked: Vec<_> = f.to_fetch(NOON, ONCE).iter().map(|frame| (frame.model, frame.lead.in_hours())).collect();
        assert_eq!(asked, [(0, 1), (1, 1), (0, 2), (1, 2), (0, 3), (1, 3)]);
        let second = f.steps(NOON)[1];
        f.keep(f.frame(0, hour(run(0), 2)), picture(Field::Wind, run(0), 2), NOON, ONCE);
        assert!(!f.can_show(&second) && !f.has(&second));
        f.keep(f.frame(1, hour(run(0), 2)), picture(Field::Wind, run(0), 2), NOON, ONCE);
        assert!(f.can_show(&second) && f.has(&second));
        // One that can't be reached doesn't speak for the other.
        f.hear(Update::Offline(1), NOON, ONCE);
        assert_eq!(Side::BOTH.map(|side| f.status_in(side, NOON)), [Status::Loading, Status::Offline]);
    }

    // ---- every 15 minutes

    /// Every quarter of an hour in a run's first hours, and then each hour.
    fn quarters(start: i64, until: u16, last: u16) -> Listed {
        let leads = (1..=last).flat_map(|hour| Lead::quarters_before(hour).into_iter().filter(move |_| hour <= until).chain([Lead::hours(hour)]));
        Listed { run: run(start), leads: leads.collect() }
    }

    fn minutes(f: &Forecast) -> Vec<i64> {
        f.steps(NOON).iter().map(|step| (step.ms - NOON) / 60_000).collect()
    }

    #[test]
    fn a_field_that_only_comes_hourly_keeps_to_the_hours() {
        let mut f = forecast(vec![quarters(0, 2, 4)]);
        assert_eq!(minutes(&f), [15, 30, 45, 60, 75, 90, 105, 120, 180, 240]);
        f.at = Some(NOON + 75 * 60_000);
        for field in [Field::Cape, Field::Helicity, Field::Pressure, Field::Snowfall, Field::Smoke] {
            f.chosen = field;
            assert_eq!(minutes(&f), [60, 120, 180, 240], "{field:?}");
            assert_eq!(hour_shown(&f, NOON), 1);
        }
        f.chosen = Field::Wind;
        assert_eq!(f.step(NOON).unwrap().ms, NOON + 75 * 60_000, "the time chosen is kept");
    }

    #[test]
    fn beside_a_model_with_only_hours_there_are_only_hours() {
        for field in [Field::Temperature, Field::Precipitation] {
            let f = pair(field, [("hrrr", vec![quarters(0, 18, 18)]), ("gfs", vec![listed(0, 1..=20)])]);
            assert_eq!(minutes(&f), (1..=20).map(|hour| hour * 60).collect::<Vec<_>>());
            let f = pair(field, [("hrrr", vec![quarters(0, 18, 18)]), ("rrfs", vec![quarters(0, 18, 18)])]);
            assert_eq!(minutes(&f).len(), 72);
        }
        // Only one of these two has quarters for snow.
        let f = pair(Field::Snowfall, [("hrrr", vec![quarters(0, 18, 18)]), ("rrfs", vec![quarters(0, 18, 18)])]);
        assert_eq!(minutes(&f).len(), 18);
    }

    #[test]
    fn an_older_runs_quarters_never_take_turns_with_a_newer_runs_hours() {
        // The newest run's third hour came out before its quarters.
        let runs = || vec![quarters(0, 2, 3), quarters(-6, 18, 48)];
        for f in [forecast(runs()), pair(Field::Precipitation, [("hrrr", runs()), ("rrfs", runs())])] {
            let steps = f.steps(NOON);
            let newest = steps.iter().take_while(|step| step.source(Side::Left).unwrap().run == run(0)).count();
            assert_eq!(minutes(&f)[newest - 2..newest + 2], [120, 180, 195, 210]);
            assert!(steps[newest..].iter().all(|step| step.source(Side::Left).unwrap().run == run(-6)));
        }
    }

    #[test]
    fn playing_goes_through_time_evenly_as_steps_grow_longer() {
        let runs = || vec![quarters(0, 2, 4)];
        for (f, pace) in [(forecast(runs()), HOUR_SECONDS), (pair(Field::Wind, [("hrrr", runs()), ("rrfs", runs())]), 2.0 * HOUR_SECONDS)] {
            let steps = f.steps(NOON);
            for (i, pair) in steps.windows(2).enumerate() {
                let hours = (pair[1].ms - pair[0].ms) as f64 / HOUR_MS as f64;
                assert!((f.rest(&steps, i, ONCE) - hours * pace).abs() < 1e-9);
            }
            assert!(f.rest(&steps, steps.len() - 1, ONCE) > 0.0);
            let hourly = [1, 2, 5].map(|hour| step(run(0), hour));
            assert_eq!([0, 1, 2].map(|i| f.rest(&hourly, i, ONCE)), [FRAME_SECONDS; 3]);
        }
    }

    #[test]
    fn quarters_ahead_are_fetched_in_time_to_play() {
        let mut f = forecast(vec![quarters(0, 18, 48)]);
        f.next_frame = Some(0.0);
        let ahead = |f: &Forecast| f.to_fetch(NOON, ONCE).iter().map(|frame| frame.run.at(frame.lead) - NOON).max().unwrap() as f64 / HOUR_MS as f64;
        assert!(ahead(&f) * HOUR_SECONDS >= AHEAD_SECONDS);
        f.next_frame = None;
        assert_eq!(f.to_fetch(NOON, ONCE).len(), AHEAD + 1);
    }
}
