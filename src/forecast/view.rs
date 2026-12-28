//! The forecast on show: which model, field and hour, and what there is to see of it.
//!
//! It takes the radar's place on the map, and the timeline runs ahead from now instead of back over the past hour. Each
//! hour comes from the newest run that covers it, and always says which. Some models have the first hours every 15 minutes.
//!
//! Two models can go side by side, one in each half of the map, always with the same field at the same time. Only what
//! both have is on offer, except that past where one ends, the other goes on alone and the first says so. A total counts
//! from its run's start, so two of them are only set side by side from runs that started together.
//!
//! `view/timeline.rs` works out the times there are, `view/pictures.rs` what to fetch and keep, and `view/playing.rs` moves
//! through them. `runs.rs` puts an older run on show instead.

mod pictures;
mod playing;
mod timeline;

pub use timeline::{Source, Step, along_steps};

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::ensemble::View;
use super::feed::{Feed, Frame, Listed, Looked, Update, is_late};
use super::field::Field;
use super::picture::Picture;
use super::runs::{Fault, Older, Why};
use super::{HOUR_MS, Lead, MODELS, Model, Run};
use crate::compare::Side;
use crate::playback::{Pace, Way};
use crate::recovery::now_ms;
use crate::{Link, State};

/// A frame that's missing or damaged is asked for again after this.
const BAD_MS: i64 = 5 * 60_000;
/// How long pictures are kept after the forecast leaves the map.
const LINGER_MS: i64 = 5 * 60_000;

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

/// A picture that couldn't be had, and when that was.
struct Bad {
    frame: Frame,
    fault: Fault,
    at_ms: i64,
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
    bad: Vec<Bad>,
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
        let ahead = (self.time_on_show(now_ms).unwrap_or(now_ms) - now_ms) / HOUR_MS;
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

    // ---- how it stands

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

    // ---- what's heard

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
                self.tell_heard(&frame);
            }
            Update::Bad(frame, fault) => {
                self.bad.push(Bad { frame, fault, at_ms: now_ms });
                self.tell_heard(&frame);
            }
        }
    }

    fn tell_heard(&self, frame: &Frame) {
        if let Some(feed) = &self.feed {
            feed.heard(frame);
        }
    }

    /// Follows the clock: hours pass, damaged files are worth another try, and what nobody looks at is dropped.
    fn tidy(&mut self, now_ms: i64) {
        self.bad.retain(|bad| now_ms - bad.at_ms < BAD_MS);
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
        if !std::mem::take(&mut self.forecast.on) {
            return false;
        }
        self.forecast.beside = None;
        self.forecast.forget_run(now_ms());
        self.forecast.older.listing = false;
        (self.forecast.next_frame, self.forecast.credit_open, self.forecast.closed_ms) = (None, false, Some(now_ms()));
        self.close_sounding();
        self.steer_forecast();
        true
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
        self.forecast.time_on_show(now_ms())
    }

    pub fn forecast_picture(&self, side: Side) -> Option<&Arc<Picture>> {
        if !self.forecast.on {
            return None;
        }
        self.forecast.picture_in(side, &self.forecast.step(now_ms())?)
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

/// Whether two models can go side by side. The Euro ensemble and the National Blend have nothing in common.
fn share_a_field(a: usize, b: usize) -> bool {
    MODELS[a].fields().iter().any(|field| MODELS[b].fields().contains(field))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::Command;
    use crate::forecast::grid::Grid;
    use crate::layers::Layer;
    use crate::playback::{Ending, Speed};
    use rune::{Key, KeyEvent, Tx};

    /// On the hour, at noon in UTC.
    pub(super) const NOON: i64 = 20_800 * 24 * HOUR_MS + 12 * HOUR_MS;

    pub(super) const ONCE: Pace = Pace { speed: Speed::Normal, ending: Ending::Stop };

    pub(super) fn run(hours_after_noon: i64) -> Run {
        Run::new(NOON + hours_after_noon * HOUR_MS)
    }

    pub(super) fn picture(field: Field, run: Run, at: u16) -> Arc<Picture> {
        let grid = Grid::lat_lon(2, 2, [30.0, -100.0], [31.0, -99.0], false).unwrap();
        Arc::new(Picture::new(field, run, Lead::hours(at), grid, vec![1; 4], Vec::new()))
    }

    pub(super) fn forecast(runs: Vec<Listed>) -> Forecast {
        let mut forecast = Forecast::kept(&Kept::default());
        (forecast.on, forecast.runs[0]) = (true, runs);
        forecast
    }

    pub(super) fn hours(hours: impl IntoIterator<Item = u16>) -> Vec<Lead> {
        hours.into_iter().map(Lead::hours).collect()
    }

    pub(super) fn hour(run: Run, hours: u16) -> Source {
        Source::new(run, Lead::hours(hours))
    }

    pub(super) fn step(run: Run, hours: u16) -> Step {
        Step { ms: run.at(Lead::hours(hours)), from: [Some(hour(run, hours)), None] }
    }

    /// The hour of the run that the whole map shows.
    pub(super) fn hour_shown(f: &Forecast, now_ms: i64) -> u16 {
        f.step(now_ms).unwrap().source(Side::Left).unwrap().lead.in_hours()
    }

    pub(super) fn model(id: &str) -> usize {
        MODELS.iter().position(|model| model.id() == id).unwrap()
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

    /// The first model with made-up pictures for these hours.
    pub(super) fn shown(held: &[u16]) -> State {
        let mut s = State::new();
        let start = Run::new(now_ms().div_euclid(HOUR_MS) * HOUR_MS);
        s.show_example_forecast(0, start, hours(1..=4), held.iter().map(|hour| Picture::example(Field::Wind, start, Lead::hours(*hour))).collect());
        s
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
    pub(super) fn pair(field: Field, [left, right]: [(&str, Vec<Listed>); 2]) -> Forecast {
        let mut f = Forecast::kept(&Kept { model: left.0.into(), field });
        (f.on, f.beside) = (true, Some(Beside { focus: Side::Left, model: model(right.0) }));
        f.runs[model(left.0)] = left.1;
        f.runs[model(right.0)] = right.1;
        f
    }

    pub(super) fn listed(start: i64, whole: impl IntoIterator<Item = u16>) -> Listed {
        Listed { run: run(start), leads: hours(whole) }
    }

    /// Each time in hours after noon, with how long after noon the run started that each half has it from.
    pub(super) fn times(f: &Forecast) -> Vec<(i64, [Option<i64>; 2])> {
        let after = |ms: i64| (ms - NOON) / HOUR_MS;
        f.steps(NOON).iter().map(|step| (after(step.ms), step.from.map(|from| from.map(|from| after(from.run.ms))))).collect()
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

    // ---- every 15 minutes

    /// Every quarter of an hour in a run's first hours, and then each hour.
    pub(super) fn quarters(start: i64, until: u16, last: u16) -> Listed {
        let leads = (1..=last).flat_map(|hour| Lead::quarters_before(hour).into_iter().filter(move |_| hour <= until).chain([Lead::hours(hour)]));
        Listed { run: run(start), leads: leads.collect() }
    }

    pub(super) fn minutes(f: &Forecast) -> Vec<i64> {
        f.steps(NOON).iter().map(|step| (step.ms - NOON) / 60_000).collect()
    }
}
