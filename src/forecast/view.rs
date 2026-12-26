//! The forecast on show: which model, field and hour, and what there is to see of it.
//!
//! It takes the radar's place on the map, and the timeline runs ahead from now instead of back over the past hour. Each
//! hour comes from the newest run that covers it, and always says which.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::feed::{Feed, Frame, Listed, Update, is_late};
use super::field::Field;
use super::picture::Picture;
use super::{HOUR_MS, MODELS, Model, Run};
use crate::recovery::now_ms;
use crate::{Link, State};

/// How long a playing forecast rests on each hour.
const FRAME_SECONDS: f64 = 0.45;
/// The most that pictures kept in memory may take.
const MOST_BYTES: usize = 128 << 20;
/// A frame that's missing or damaged is asked for again after this.
const BAD_MS: i64 = 5 * 60_000;
/// How long pictures are kept after the forecast leaves the map.
const LINGER_MS: i64 = 5 * 60_000;
/// Hours fetched past the one on show.
const AHEAD: usize = 2;
const AHEAD_PLAYING: usize = 6;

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

/// A time on the timeline, and the hour of the run that it comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Step {
    pub ms: i64,
    pub run: Run,
    pub hour: u16,
}

/// What there is to say about the forecast on show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Shown,
    Loading,
    /// Its servers can't be reached, and this hour isn't here.
    Offline,
    /// They answered, and have no run that still reaches past now.
    NoRuns,
}

pub struct Forecast {
    /// It's on the map, in place of the radar.
    pub on: bool,
    /// Its place in [`MODELS`].
    pub model: usize,
    /// What the user chose, which not every model has.
    chosen: Field,
    pub link: Link,
    /// Each model's runs, newest first.
    runs: Vec<Vec<Listed>>,
    held: Vec<(Frame, Arc<Picture>)>,
    /// Those that couldn't be read, and when.
    bad: Vec<(Frame, i64)>,
    /// The time chosen, in Unix milliseconds; `None` is the next hour.
    at: Option<i64>,
    /// When a playing forecast moves on.
    pub next_frame: Option<f64>,
    pub credit_open: bool,
    pub feed: Option<Feed>,
    /// What the feed was last told.
    following: Option<usize>,
    wanted: Vec<Frame>,
    closed_ms: Option<i64>,
}

impl Forecast {
    pub fn kept(kept: &Kept) -> Self {
        Self {
            on: false,
            model: MODELS.iter().position(|model| model.id() == kept.model).unwrap_or(0),
            chosen: kept.field,
            link: Link::Connecting,
            runs: vec![Vec::new(); MODELS.len()],
            held: Vec::new(),
            bad: Vec::new(),
            at: None,
            next_frame: None,
            credit_open: false,
            feed: None,
            following: None,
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

    /// What the user chose, or the nearest thing the model has.
    pub fn field(&self) -> Field {
        let fields = self.model().fields();
        let instead = match self.chosen {
            Field::Radar => Field::Rate,
            Field::Rate => Field::Radar,
            Field::Gusts => Field::Wind,
            other => other,
        };
        [self.chosen, instead].into_iter().find(|field| fields.contains(field)).unwrap_or(fields[0])
    }

    pub fn is_playing(&self) -> bool {
        self.next_frame.is_some()
    }

    // ---- the timeline

    /// Every time to come that a run has the field for, each from the newest run that does. Those that couldn't be read are left
    /// to an older run, or out.
    pub fn steps(&self, now_ms: i64) -> Vec<Step> {
        let (model, field) = (self.model(), self.field());
        let mut steps: BTreeMap<i64, Step> = BTreeMap::new();
        for Listed { run, hours } in &self.runs[self.model] {
            for hour in hours.iter().copied().filter(|hour| run.at(*hour) > now_ms && model.has(*hour, field) && !self.is_bad(&self.frame(*run, *hour))) {
                let ms = run.at(hour);
                steps.entry(ms).or_insert(Step { ms, run: *run, hour });
            }
        }
        steps.into_values().collect()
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

    fn frame(&self, run: Run, hour: u16) -> Frame {
        Frame { model: self.model, field: self.field(), run, hour }
    }

    fn is_bad(&self, frame: &Frame) -> bool {
        self.bad.iter().any(|bad| bad.0 == *frame)
    }

    /// The picture for a step: its own, or while that's on its way, an older run's for the same time.
    pub fn picture_of(&self, step: &Step) -> Option<&Arc<Picture>> {
        let field = self.field();
        let same_time = |(frame, _): &&(Frame, Arc<Picture>)| frame.model == self.model && frame.field == field && frame.run.at(frame.hour) == step.ms;
        self.held.iter().filter(same_time).max_by_key(|(frame, _)| frame.run).map(|held| &held.1)
    }

    pub fn has(&self, step: &Step) -> bool {
        let frame = self.frame(step.run, step.hour);
        self.held.iter().any(|held| held.0 == frame)
    }

    /// The hour of the model's before a step, which an average or a change since then is counted from. The run's start if there's none.
    pub fn hour_before(&self, run: Run, hour: u16) -> u16 {
        self.model().hours(run).into_iter().take_while(|h| *h < hour).last().unwrap_or(0)
    }

    /// The newest run of the model that's out at all.
    pub fn newest(&self) -> Option<Run> {
        self.runs[self.model].first().map(|listed| listed.run)
    }

    pub fn is_late(&self, now_ms: i64) -> bool {
        self.newest().is_some_and(|run| is_late(self.model(), run, now_ms))
    }

    // ---- what to fetch

    /// The frames to have at hand, most wanted first.
    fn to_fetch(&self, now_ms: i64) -> Vec<Frame> {
        let steps = self.steps(now_ms);
        let index = self.index(&steps);
        let ahead = if self.is_playing() { AHEAD_PLAYING } else { AHEAD };
        let near = (index..steps.len()).take(ahead + 1).chain(index.checked_sub(1));
        near.map(|i| self.frame(steps[i].run, steps[i].hour)).filter(|frame| !self.held.iter().any(|held| held.0 == *frame)).collect()
    }

    fn keep(&mut self, frame: Frame, picture: Arc<Picture>, now_ms: i64) {
        self.held.retain(|held| held.0 != frame);
        self.held.push((frame, picture));
        let (model, field, shown) = (self.model, self.field(), self.step(now_ms).map_or(now_ms, |step| step.ms));
        // Another field's go first, then the hours furthest from the one on show.
        let use_of = |frame: &Frame| {
            let away = frame.run.at(frame.hour) - shown;
            let behind = away < 0;
            (frame.model != model || frame.field != field, away.abs() * if behind { 3 } else { 1 })
        };
        while self.held.iter().map(|held| held.1.bytes()).sum::<usize>() > MOST_BYTES && self.held.len() > 1 {
            let least = (0..self.held.len()).max_by_key(|&i| use_of(&self.held[i].0)).expect("there's more than one");
            self.held.remove(least);
        }
    }

    fn hear(&mut self, update: Update, now_ms: i64) {
        match update {
            Update::Runs(model, runs) => {
                self.runs[model] = runs;
                if model == self.model {
                    self.link = Link::Live;
                }
            }
            Update::Offline(model) if model == self.model => self.link = Link::Offline,
            Update::Offline(_) => {}
            Update::Got(frame, picture) => {
                self.keep(frame, picture, now_ms);
                if frame.model == self.model {
                    self.link = Link::Live;
                }
                if let Some(feed) = &self.feed {
                    feed.heard(&frame);
                }
            }
            Update::Bad(frame) => {
                self.bad.push((frame, now_ms));
                if let Some(feed) = &self.feed {
                    feed.heard(&frame);
                }
            }
        }
    }

    /// Follows the clock: hours pass, damaged files are worth another try, and what nobody looks at is dropped.
    fn tidy(&mut self, now_ms: i64) {
        self.bad.retain(|bad| now_ms - bad.1 < BAD_MS);
        self.held.retain(|(frame, _)| frame.run.at(frame.hour) > now_ms - HOUR_MS);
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
        self.put_radar_aside();
        self.drop_rainfall();
        // What belongs to the radar or to now would be out of place.
        (self.hovered_site, self.cells.selected) = (None, None);
        self.forecast.on = true;
        (self.forecast.at, self.forecast.next_frame, self.forecast.closed_ms) = (None, None, None);
        self.forecast.link = if self.online() { Link::Connecting } else { Link::Offline };
        self.steer_forecast();
    }

    /// Brings back the radar as it was left.
    pub fn hide_forecast(&mut self) {
        if self.drop_forecast() {
            self.bring_radar_back();
        }
    }

    /// Takes the forecast off the map. Says whether it was there.
    pub fn drop_forecast(&mut self) -> bool {
        let was_on = std::mem::take(&mut self.forecast.on);
        if was_on {
            (self.forecast.next_frame, self.forecast.credit_open, self.forecast.closed_ms) = (None, false, Some(now_ms()));
            self.steer_forecast();
        }
        was_on
    }

    /// Shows a model's forecast for the same time, or the nearest it has.
    pub fn choose_model(&mut self, model: usize) {
        if model == self.forecast.model {
            return;
        }
        self.forecast.model = model;
        self.forecast.credit_open = false;
        self.forecast.link = if self.online() { Link::Connecting } else { Link::Offline };
        self.steer_forecast();
    }

    pub fn next_model(&mut self) {
        self.choose_model((self.forecast.model + 1) % MODELS.len());
    }

    pub fn choose_field(&mut self, field: Field) {
        self.forecast.chosen = field;
        self.steer_forecast();
    }

    pub fn next_field(&mut self) {
        let (fields, now) = (self.forecast.model().fields(), self.forecast.field());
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

    pub fn forecast_picture(&self) -> Option<&Arc<Picture>> {
        if !self.forecast.on {
            return None;
        }
        self.forecast.picture_of(&self.forecast.step(now_ms())?)
    }

    pub fn forecast_status(&self) -> Status {
        match (self.forecast.step(now_ms()), self.forecast.link) {
            (Some(step), _) if self.forecast.picture_of(&step).is_some() => Status::Shown,
            (_, Link::Offline) => Status::Offline,
            (None, Link::Live) => Status::NoRuns,
            _ => Status::Loading,
        }
    }

    // ---- moving through time

    fn show_step(&mut self, index: usize) {
        let steps = self.forecast.steps(now_ms());
        self.forecast.at = steps.get(index).or(steps.last()).map(|step| step.ms).filter(|_| index > 0);
        self.steer_forecast();
    }

    /// Shows the hour nearest a time, once there's one.
    pub fn show_forecast_at(&mut self, ms: i64) {
        self.forecast.at = Some(ms);
        self.steer_forecast();
    }

    pub fn step_forecast(&mut self, by: i32) {
        self.forecast.next_frame = None;
        let steps = self.forecast.steps(now_ms());
        self.show_step(self.forecast.index(&steps).saturating_add_signed(by as isize));
    }

    /// Pauses on the hour nearest a point along the timeline, from 0 at the first to 1 at the last.
    pub fn scrub_forecast(&mut self, along: f32) {
        self.forecast.next_frame = None;
        let steps = self.forecast.steps(now_ms());
        let away = |step: &Step| (along_steps(&steps, step.ms) - along).abs();
        let nearest = (0..steps.len()).min_by(|&a, &b| away(&steps[a]).total_cmp(&away(&steps[b])));
        self.show_step(nearest.unwrap_or(0));
    }

    /// Plays on to the last hour, and stops there. From there it starts over.
    pub fn play_forecast(&mut self) {
        if self.forecast.next_frame.take().is_none() {
            let steps = self.forecast.steps(now_ms());
            if self.forecast.index(&steps) + 1 >= steps.len() {
                self.show_step(0);
            }
            self.forecast.next_frame = Some(self.now + FRAME_SECONDS);
        }
        self.steer_forecast();
    }

    /// Moves a playing forecast on when it's time, once the next hour is here. Says whether it moved.
    pub fn play_on(&mut self) -> bool {
        if self.forecast.next_frame.is_none_or(|at| self.now < at) {
            return false;
        }
        let steps = self.forecast.steps(now_ms());
        let next = self.forecast.index(&steps) + 1;
        match steps.get(next) {
            None => self.forecast.next_frame = None,
            Some(step) if self.forecast.picture_of(step).is_some() => {
                self.show_step(next);
                self.forecast.next_frame = Some(self.now + FRAME_SECONDS);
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
        let looking = self.forecast.on && self.in_sight() && self.online() && !self.staged;
        let following = looking.then_some(self.forecast.model);
        let wanted = if looking { self.forecast.to_fetch(now) } else { Vec::new() };
        let Some(feed) = &self.forecast.feed else { return };
        if following != self.forecast.following {
            feed.follow(following);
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
        self.forecast.hear(update, now_ms());
        self.steer_forecast();
    }

    /// There's nothing more to wait for.
    pub fn forecast_settled(&self) -> bool {
        !self.forecast.on || self.forecast_status() != Status::Loading
    }

    /// Puts made-up pictures on the map, for a scene.
    pub fn show_example_forecast(&mut self, model: usize, run: Run, hours: Vec<u16>, pictures: Vec<Picture>) {
        self.staged = true;
        self.forecast.on = true;
        (self.forecast.model, self.forecast.link) = (model, Link::Live);
        self.forecast.runs[model] = vec![Listed { run, hours }];
        if let Some(first) = pictures.first() {
            (self.forecast.chosen, self.forecast.at) = (first.field, Some(first.valid_ms()));
        }
        self.forecast.held = pictures.into_iter().map(|p| (Frame { model, field: p.field, run: p.run, hour: p.hour }, Arc::new(p))).collect();
    }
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
    use rune::{Key, KeyEvent, Tx};

    /// On the hour, at noon in UTC.
    const NOON: i64 = 20_800 * 24 * HOUR_MS + 12 * HOUR_MS;

    fn run(hours_after_noon: i64) -> Run {
        Run { ms: NOON + hours_after_noon * HOUR_MS }
    }

    fn picture(field: Field, run: Run, hour: u16) -> Arc<Picture> {
        let grid = Grid::lat_lon(2, 2, [30.0, -100.0], [31.0, -99.0], false).unwrap();
        Arc::new(Picture { field, run, hour, grid, codes: vec![1; 4], bearings: Vec::new() })
    }

    fn forecast(runs: Vec<Listed>) -> Forecast {
        let mut forecast = Forecast::kept(&Kept::default());
        (forecast.on, forecast.runs[0]) = (true, runs);
        forecast
    }

    fn model(id: &str) -> usize {
        MODELS.iter().position(|model| model.id() == id).unwrap()
    }

    #[test]
    fn each_hour_comes_from_the_newest_run_that_has_it() {
        let mut f = forecast(vec![Listed { run: run(0), hours: vec![1, 2] }, Listed { run: run(-1), hours: (1..=5).collect() }]);
        let from = |f: &Forecast, now| f.steps(now).iter().map(|s| ((s.ms - NOON) / HOUR_MS, s.run == run(0))).collect::<Vec<_>>();
        assert_eq!(from(&f, NOON + 1), [(1, true), (2, true), (3, false), (4, false)]);
        assert_eq!(from(&f, NOON + HOUR_MS), [(2, true), (3, false), (4, false)], "an hour that has come isn't a forecast");
        // A damaged file gives way to the run before, and an hour no run has is left out.
        f.hear(Update::Bad(f.frame(run(0), 2)), NOON);
        f.hear(Update::Bad(f.frame(run(-1), 5)), NOON);
        assert_eq!(from(&f, NOON + 1), [(1, true), (2, false), (3, false)]);
        f.tidy(NOON + BAD_MS);
        assert_eq!(from(&f, NOON + 1).len(), 4, "it's worth another try later");
    }

    #[test]
    fn the_time_chosen_stays_as_runs_and_models_change() {
        let mut f = forecast(vec![Listed { run: run(-6), hours: (1..=48).collect() }]);
        assert_eq!(f.step(NOON).unwrap().ms, NOON + HOUR_MS, "it opens on the next hour");
        f.at = Some(NOON + 10 * HOUR_MS);
        f.hear(Update::Runs(0, vec![Listed { run: run(0), hours: vec![1, 2] }, Listed { run: run(-6), hours: (1..=48).collect() }]), NOON);
        assert_eq!(f.step(NOON), Some(Step { ms: NOON + 10 * HOUR_MS, run: run(-6), hour: 16 }));
        f.model = model("ifs");
        assert_eq!(f.step(NOON), None);
        f.runs[f.model] = vec![Listed { run: run(0), hours: vec![3, 6, 9, 12] }];
        assert_eq!(f.step(NOON).unwrap().hour, 9, "the nearest it has");
        f.runs[f.model] = vec![Listed { run: run(0), hours: vec![9, 10] }];
        assert_eq!(f.step(NOON).unwrap().hour, 10);
    }

    #[test]
    fn hours_without_the_field_are_left_out() {
        let blend = model("nbm");
        let mut f = Forecast::kept(&Kept { model: "nbm".into(), field: Field::Temperature });
        f.runs[blend] = vec![Listed { run: run(0), hours: (1..=12).collect() }];
        assert_eq!(f.steps(NOON).len(), 12);
        f.at = Some(NOON + 7 * HOUR_MS);
        f.chosen = Field::Precipitation;
        assert!(f.steps(NOON).iter().all(|step| MODELS[blend].has(step.hour, Field::Precipitation)) && f.steps(NOON).len() < 12);
        assert_eq!(f.step(NOON).unwrap().hour, 6);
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
        let mut f = forecast(vec![Listed { run: run(0), hours: vec![1, 2] }, Listed { run: run(-1), hours: (1..=5).collect() }]);
        let step = f.step(NOON).unwrap();
        f.keep(f.frame(run(-1), 3), picture(Field::Radar, run(-1), 3), NOON);
        assert!(f.picture_of(&step).is_none(), "another hour's");
        // An older run's stands in for the same hour, and says whose it is, until the newest one comes.
        f.keep(f.frame(run(-1), 2), picture(Field::Radar, run(-1), 2), NOON);
        assert_eq!(f.picture_of(&step).unwrap().run, run(-1));
        assert!(!f.has(&step) && f.to_fetch(NOON)[0] == f.frame(run(0), 1), "it's still wanted");
        f.keep(f.frame(run(0), 1), picture(Field::Radar, run(0), 1), NOON);
        assert_eq!(f.picture_of(&step).unwrap().run, run(0));
        f.chosen = Field::Temperature;
        assert!(f.picture_of(&step).is_none(), "another field's");
        (f.chosen, f.model) = (Field::Radar, 1);
        assert!(f.picture_of(&step).is_none(), "another model's");
    }

    #[test]
    fn only_what_is_on_show_and_a_little_more_is_fetched_or_kept() {
        let mut f = forecast(vec![Listed { run: run(0), hours: (1..=48).collect() }]);
        f.at = Some(NOON + 10 * HOUR_MS);
        let hours = |f: &Forecast| f.to_fetch(NOON).iter().map(|frame| frame.hour).collect::<Vec<_>>();
        assert_eq!(hours(&f), [10, 11, 12, 9]);
        f.next_frame = Some(0.0);
        assert_eq!(hours(&f).len(), AHEAD_PLAYING + 2);
        let big = |hour| Arc::new(Picture { codes: vec![1; 8 << 20], ..Arc::into_inner(picture(Field::Radar, run(0), hour)).unwrap() });
        for hour in 1..=14 {
            f.keep(f.frame(run(0), hour), big(hour), NOON);
        }
        assert!(f.held.iter().map(|held| held.1.bytes()).sum::<usize>() <= MOST_BYTES);
        assert!((10..=14).all(|hour| f.has(&Step { ms: run(0).at(hour), run: run(0), hour })), "those ahead stay");
        (f.on, f.closed_ms) = (false, Some(NOON));
        f.tidy(NOON + LINGER_MS + 1);
        assert!(f.held.is_empty(), "nobody's looking");
    }

    fn shown(hours: &[u16]) -> State {
        let mut s = State::new();
        let start = Run { ms: now_ms().div_euclid(HOUR_MS) * HOUR_MS };
        s.show_example_forecast(0, start, vec![1, 2, 3, 4], hours.iter().map(|hour| Picture::example(Field::Wind, start, *hour)).collect());
        s
    }

    #[test]
    fn playing_waits_for_the_next_hour_and_stops_at_the_last() {
        let hour = |s: &State| s.forecast.step(now_ms()).unwrap().hour;
        let mut s = shown(&[1, 2, 4]);
        let turn = |s: &mut State| {
            s.now += 1.0;
            s.play_on();
            hour(s)
        };
        s.play_forecast();
        assert_eq!([turn(&mut s), turn(&mut s)], [2, 2], "the third hasn't come");
        assert!(s.forecast.is_playing());
        let start = s.forecast.newest().unwrap();
        s.forecast.keep(s.forecast.frame(start, 3), Arc::new(Picture::example(Field::Wind, start, 3)), now_ms());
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

    #[test]
    fn scrubbing_goes_by_time_not_by_step() {
        let step = |hour: i64| Step { ms: NOON + hour * HOUR_MS, run: run(0), hour: hour as u16 };
        let steps = [step(3), step(6), step(12), step(15)];
        assert_eq!(steps.map(|s| along_steps(&steps, s.ms)), [0.0, 0.25, 0.75, 1.0]);
        assert_eq!((along_steps(&steps[..1], NOON), along_steps(&[], NOON)), (0.0, 0.0));
    }

    fn press(s: &mut State, key: Key) {
        s.on_key(&KeyEvent::from(key), &mut Tx::default());
    }

    #[test]
    fn keys_open_and_steer_a_forecast_and_lead_back_to_the_radar() {
        let mut s = State::new();
        (s.size, s.at) = ([1280.0, 820.0], Some(5));
        let camera = s.camera;
        press(&mut s, Key::Text("f".into()));
        assert!(s.forecast.on && s.at_newest() && s.is_on(Command::Forecast) == Some(true));
        let first = s.forecast.model;
        press(&mut s, Key::Text("k".into()));
        assert_eq!(s.forecast.model, first + 1);
        let field = s.forecast.field();
        press(&mut s, Key::Text("q".into()));
        assert_ne!(s.forecast.field(), field);
        for live in [Command::Cells, Command::Satellite, Command::Stations, Command::HigherTilt, Command::NextRadar] {
            assert!(!s.can(live), "{live:?} is of now");
        }
        s.run(Command::HigherTilt, &mut Tx::default());
        press(&mut s, Key::Escape);
        assert!(!s.forecast.on && s.at == Some(5) && s.camera == camera, "the radar is as it was");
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
        assert_eq!(s.forecast.following, None);
        s.show_forecast();
        assert_eq!(s.forecast.following, Some(s.forecast.model));
        s.hear_forecast(Update::Runs(s.forecast.model, vec![Listed { run: Run { ms: now_ms() / HOUR_MS * HOUR_MS }, hours: vec![1, 2] }]));
        assert_eq!(s.forecast.wanted.len(), 2);
        s.hide_forecast();
        assert!(s.forecast.following.is_none() && s.forecast.wanted.is_empty());
    }

    #[test]
    fn a_lost_connection_a_late_model_and_a_slow_one_are_told_apart() {
        let mut s = State::new();
        s.show_forecast();
        let id = s.forecast.model;
        assert_eq!(s.forecast_status(), Status::Loading);
        s.hear_forecast(Update::Runs(id, Vec::new()));
        assert_eq!(s.forecast_status(), Status::NoRuns);
        s.hear_forecast(Update::Offline(id));
        assert_eq!(s.forecast_status(), Status::Offline);
        s.hear_forecast(Update::Offline(id + 1));
        s.hear_forecast(Update::Runs(id, vec![Listed { run: Run { ms: now_ms() / HOUR_MS * HOUR_MS }, hours: vec![1, 2] }]));
        assert_eq!(s.forecast_status(), Status::Loading);
        let mut shown = shown(&[1]);
        shown.forecast.link = Link::Offline;
        assert_eq!(shown.forecast_status(), Status::Shown, "what's here stays on show");
    }
}
