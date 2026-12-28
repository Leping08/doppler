//! Soundings: the air above a spot the user clicks, from the ground up, as a model forecasts it.
//!
//! One goes with the forecast on show and follows its timeline. The newest few are kept in memory while the tool is on, so nothing
//! is fetched twice. Only the hour the timeline comes to rest on is fetched: while it plays, those at hand show as it passes them.

pub mod block;
pub mod example;
pub mod feed;
pub mod profile;
pub mod skewt;
pub mod source;

use std::sync::Arc;
use std::sync::mpsc::Sender;

use crate::State;
use crate::compare::Side;
use crate::forecast::MODELS;
use crate::forecast::view::Forecast;
use crate::geo::Point;
use crate::recovery::now_ms;
use block::{Block, Column};
use feed::{Ask, Gone, Update};
use profile::Lift;
use source::{Choice, Want, choices};

/// Patches kept, of about a third of a megabyte each.
const MOST_HELD: usize = 24;
/// How long the timeline rests on an hour before it's fetched.
const SETTLE_SECONDS: f64 = 0.5;
/// When to look again for a file that wasn't there or couldn't be read.
const GONE_MS: i64 = 10 * 60_000;

/// What the panel shows.
#[derive(Clone, Debug)]
pub struct Shown {
    pub choice: Choice,
    pub column: Column,
    pub lift: Option<Lift>,
}

impl Shown {
    fn new(choice: Choice, column: Column) -> Self {
        Self { choice, lift: column.profile.most_unstable(), column }
    }
}

/// Whether the panel is up to date, or why not.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// Nowhere has been clicked yet.
    Unplaced,
    Current,
    /// The timeline is playing past hours that aren't here.
    Playing,
    Loading,
    /// No file for this hour is out yet.
    NotOut,
    Damaged,
    /// The model has nothing at this spot.
    Nothing,
    Offline,
    /// NOAA isn't taking requests from here for a while.
    ShutOut,
    /// The forecast itself has no hour to show.
    NoHour,
}

/// A time, and the run it's from if one has it.
type Moment = (i64, Option<i64>);

/// The tool, while it's on.
#[derive(Default)]
pub struct Sounding {
    pub at: Option<Point>,
    /// The half of a split map it was clicked in, whose model it goes by.
    side: Option<Side>,
    /// The last one there was for the spot, which may be for another hour than the one on the timeline.
    pub shown: Option<Shown>,
    /// How far down the diagram the pointer is, from 0 at the top to 1 at the bottom.
    pub hover: Option<f32>,
    /// The time and run on the map, and when they'll have rested there long enough.
    due: Option<(Moment, f64)>,
    status: Option<Status>,
}

impl Sounding {
    /// Shows a spot of a patch, unless that's what shows already.
    fn show(&mut self, choice: Choice, block: &Block, at: Point) -> Status {
        if self.shown.as_ref().is_none_or(|shown| shown.choice != choice) {
            self.shown = block.column(at).map(|column| Shown::new(choice, column));
        }
        if self.shown.is_some() { Status::Current } else { Status::Nothing }
    }

    /// When a moment will have rested long enough. A click is answered right away. The timeline has to come to rest.
    fn rest(&mut self, moment: Moment, now: f64) -> f64 {
        let due = match self.due {
            Some((before, due)) if before == moment => due,
            Some(_) => now + SETTLE_SECONDS,
            None => now,
        };
        self.due = Some((moment, due));
        due
    }
}

/// How the feed's last try went.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Line {
    #[default]
    Open,
    Offline,
    ShutOut,
}

impl Line {
    fn status(self, playing: bool) -> Status {
        match self {
            Line::Offline => Status::Offline,
            Line::ShutOut => Status::ShutOut,
            Line::Open if playing => Status::Playing,
            Line::Open => Status::Loading,
        }
    }
}

enum Fetch {
    Now(Want),
    /// Whatever is under way goes on, and nothing else starts.
    AsBefore,
    Nothing,
}

#[derive(Default)]
pub struct Soundings {
    pub on: Option<Sounding>,
    /// The newest last.
    held: Vec<(Want, Arc<Block>)>,
    /// Files that can't be had, and when to try them again.
    gone: Vec<(Want, Gone, i64)>,
    line: Line,
    feed: Option<Sender<Ask>>,
    /// What the feed was last told to fetch.
    told: Option<Want>,
    /// A snapshot's made-up profile stands in for the feed's.
    staged: bool,
}

impl Soundings {
    pub fn shown(&self) -> Option<&Shown> {
        self.on.as_ref()?.shown.as_ref()
    }

    fn tell(&mut self, want: Option<Want>) {
        if self.told != want {
            self.told = want;
            if let Some(feed) = &self.feed {
                feed.send(Ask::Show(want)).ok();
            }
        }
    }

    fn hear(&mut self, update: Update, now_ms: i64) {
        // One that lands as the panel closes has no one to show it to.
        if self.on.is_none() || self.staged {
            return;
        }
        self.line = match update {
            Update::Offline => Line::Offline,
            Update::ShutOut => Line::ShutOut,
            Update::Here(..) | Update::Gone(..) => Line::Open,
        };
        let done = match update {
            Update::Here(want, block) => {
                self.held.push((want, block));
                self.held.drain(..self.held.len().saturating_sub(MOST_HELD));
                want
            }
            Update::Gone(want, why) => {
                self.gone.push((want, why, now_ms + GONE_MS));
                want
            }
            _ => return,
        };
        if self.told == Some(done) {
            self.told = None;
        }
    }
}

impl State {
    pub fn toggle_sounding(&mut self) {
        let on = self.soundings.on.is_some();
        self.end_tools();
        if !on && self.forecast.on {
            self.close_cards();
            self.soundings.on = Some(Sounding::default());
        }
    }

    /// Takes it off the map with all it fetched, and ends whatever is on its way.
    pub fn close_sounding(&mut self) {
        self.soundings.tell(None);
        self.soundings = Soundings { feed: self.soundings.feed.take(), ..Soundings::default() };
    }

    /// Shows the air above a place, for the model in the half of the map clicked last.
    pub fn sound(&mut self, at: Point) {
        let side = Some(self.forecast.focus());
        if self.soundings.on.is_some() {
            self.soundings.on = Some(Sounding { at: Some(at), side, ..Sounding::default() });
            self.steer_sounding();
        }
    }

    /// Follows the timeline, and has the feed fetch what's missing.
    pub fn steer_sounding(&mut self) {
        self.steer_sounding_at(now_ms());
    }

    fn steer_sounding_at(&mut self, now_ms: i64) {
        if self.soundings.staged || self.soundings.on.is_none() {
            return;
        }
        if !self.forecast.on {
            return self.close_sounding();
        }
        let (fetch, status) = self.sounding_wants(now_ms);
        if let Some(on) = &mut self.soundings.on {
            on.status = Some(status);
        }
        match fetch {
            Fetch::Now(want) => self.soundings.tell(Some(want)),
            Fetch::Nothing => self.soundings.tell(None),
            Fetch::AsBefore => {}
        }
    }

    fn sounding_wants(&mut self, now_ms: i64) -> (Fetch, Status) {
        let (online, looking, playing) = (self.is_online(), self.is_in_sight(), self.forecast.is_playing());
        let step = self.forecast.step(now_ms);
        let Soundings { on: Some(on), held, gone, line, .. } = &mut self.soundings else { return (Fetch::Nothing, Status::Unplaced) };
        let Some(at) = on.at else { return (Fetch::Nothing, Status::Unplaced) };
        let Some(step) = step else { return (Fetch::Nothing, Status::NoHour) };
        let side = side_of(on, &self.forecast);
        let map = MODELS[self.forecast.model_in(side)].id();
        let run = self.forecast.run_meant(side, &step);
        gone.retain(|(.., until_ms)| *until_ms > now_ms);
        let choice = match first_not_gone(&choices(map, run, step.ms, at, now_ms), gone) {
            Ok(choice) => choice,
            Err(status) => return (Fetch::Nothing, status),
        };
        let moment = (step.ms, run.map(|run| run.ms));
        if let Some((_, block)) = held.iter().find(|(want, _)| *want == choice.want) {
            on.due = Some((moment, self.now));
            // One still on its way comes in all the same.
            return (Fetch::AsBefore, on.show(choice, block, at));
        }
        let due = on.rest(moment, self.now);
        let status = if online { line.status(playing) } else { Status::Offline };
        if !online || !looking {
            return (Fetch::Nothing, status);
        }
        if playing || self.now < due {
            return (Fetch::AsBefore, status);
        }
        (Fetch::Now(choice.want), status)
    }

    /// The half of the map whose model it goes by.
    pub fn sounding_side(&self) -> Side {
        self.soundings.on.as_ref().map_or(self.forecast.focus(), |on| side_of(on, &self.forecast))
    }

    pub fn sounding_status(&self) -> Status {
        self.soundings.on.as_ref().and_then(|on| on.status).unwrap_or(Status::Unplaced)
    }

    /// When the timeline will have rested for long enough.
    pub fn sounding_due(&self) -> Option<f64> {
        self.soundings.on.as_ref()?.due.map(|due| due.1).filter(|due| *due > self.now)
    }

    pub fn hear_sounding(&mut self, update: Update) {
        self.soundings.hear(update, now_ms());
        self.steer_sounding();
    }

    pub fn sounding_again(&self) {
        if let Some(feed) = &self.soundings.feed {
            feed.send(Ask::Again).ok();
        }
    }

    /// There's nothing more to wait for.
    pub fn is_sounding_settled(&self) -> bool {
        self.soundings.on.is_none() || !matches!(self.sounding_status(), Status::Loading | Status::NoHour)
    }

    /// Shows a made-up profile, for a scene.
    pub fn show_example_sounding(&mut self, at: Point, choice: Choice, column: Column) {
        self.end_tools();
        let on = Sounding { at: Some(at), shown: Some(Shown::new(choice, column)), status: Some(Status::Current), ..Sounding::default() };
        (self.soundings.on, self.soundings.staged) = (Some(on), true);
    }

    /// Shows how it looks when something is amiss, for a scene.
    pub fn stage_sounding(&mut self, at: Option<Point>, status: Status) {
        let shown = self.soundings.on.take().and_then(|on| on.shown).filter(|_| at.is_some());
        (self.soundings.on, self.soundings.staged) = (Some(Sounding { at, shown, status: Some(status), ..Sounding::default() }), true);
    }
}

/// The half it was clicked in, unless that has been put away since.
fn side_of(on: &Sounding, forecast: &Forecast) -> Side {
    on.side.filter(|side| forecast.sides().contains(side)).unwrap_or(forecast.focus())
}

/// The best choice whose file may still be had, or why there's none.
fn first_not_gone(choices: &[Choice], gone: &[(Want, Gone, i64)]) -> Result<Choice, Status> {
    let why = |choice: &Choice| gone.iter().find(|(want, ..)| *want == choice.want).map(|(_, why, _)| *why);
    if let Some(choice) = choices.iter().find(|choice| why(choice).is_none()) {
        return Ok(*choice);
    }
    let is_damaged = choices.iter().any(|choice| why(choice) == Some(Gone::Damaged));
    Err(if is_damaged { Status::Damaged } else { Status::NotOut })
}

pub fn start(app: &rune::AppHandle<State>) {
    let heard = app.clone();
    let feed = feed::start(move |update| heard.update(move |s, _| s.hear_sounding(update)));
    app.update(move |s, _| {
        s.soundings.feed = Some(feed);
        s.steer_sounding();
    });
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::{Receiver, channel};

    use super::*;
    use crate::forecast::{HOUR_MS, Lead, Run};
    use example::Example;
    use source::Maker;

    fn norman() -> Point {
        Point::from_lat_lon(35.18, -97.44)
    }

    /// The HRRR's run of three hours ago, whose next hours are out, and what the feed is told.
    fn over_a_forecast() -> (State, Receiver<Ask>, i64) {
        let mut s = State::new();
        let now = now_ms();
        let run = Run::new(now.div_euclid(HOUR_MS) * HOUR_MS - 3 * HOUR_MS);
        s.show_example_forecast(0, run, (0..=18).map(Lead::hours).collect(), Vec::new());
        let (feed, asks) = channel();
        s.soundings.feed = Some(feed);
        s.toggle_sounding();
        (s, asks, now)
    }

    fn asked(asks: &Receiver<Ask>) -> Vec<Option<u16>> {
        asks.try_iter()
            .map(|ask| match ask {
                Ask::Show(want) => want.map(|want| want.hour),
                Ask::Again => panic!("nothing was lost"),
            })
            .collect()
    }

    fn answer(s: &mut State, now: i64) {
        let want = s.soundings.told.expect("something was asked for");
        s.soundings.hear(Update::Here(want, Arc::new(Block::made_up(want.corner, &Example::Stormy.profile()))), now);
        s.steer_sounding_at(now);
    }

    /// Lets the timeline come to rest.
    fn rest(s: &mut State, now: i64) {
        for _ in 0..2 {
            s.steer_sounding_at(now);
            s.now += SETTLE_SECONDS;
        }
        s.steer_sounding_at(now);
    }

    fn hour_shown(s: &State) -> Option<u16> {
        Some(s.soundings.shown()?.choice.want.hour)
    }

    #[test]
    fn a_click_is_answered_at_once_and_the_timeline_only_once_it_rests() {
        let (mut s, asks, now) = over_a_forecast();
        assert_eq!(s.sounding_status(), Status::Unplaced);
        s.sound(norman());
        assert_eq!((asked(&asks), s.sounding_status()), (vec![Some(4)], Status::Loading));
        answer(&mut s, now);
        assert_eq!((hour_shown(&s), s.sounding_status(), s.sounding_due()), (Some(4), Status::Current, None));
        for _ in 0..3 {
            s.step_forecast(1);
            s.now += 0.1;
            s.steer_sounding_at(now);
        }
        assert_eq!((hour_shown(&s), s.sounding_status()), (Some(4), Status::Loading), "the last one stays until the next is here");
        assert!(asked(&asks).is_empty() && s.sounding_due().is_some());
        s.now += SETTLE_SECONDS;
        s.steer_sounding_at(now);
        assert_eq!(asked(&asks), [Some(7)], "the hours in between are never asked for");
        answer(&mut s, now);
        assert_eq!(hour_shown(&s), Some(7));
    }

    #[test]
    fn nothing_is_fetched_while_it_plays_and_hours_at_hand_show_as_it_passes() {
        let (mut s, asks, now) = over_a_forecast();
        s.sound(norman());
        answer(&mut s, now);
        s.step_forecast(1);
        rest(&mut s, now);
        answer(&mut s, now);
        assert_eq!(asked(&asks).len(), 2);
        s.step_forecast(-1);
        s.forecast.next_frame = Some(f64::MAX);
        let mut shown = Vec::new();
        for _ in 0..4 {
            s.now += 2.0;
            s.steer_sounding_at(now);
            shown.push((hour_shown(&s), s.sounding_status()));
            s.step_forecast(1);
            s.forecast.next_frame = Some(f64::MAX);
        }
        assert_eq!(shown[0], (Some(4), Status::Current));
        assert!(shown.contains(&(Some(5), Status::Current)) && shown[3] == (Some(5), Status::Playing), "{shown:?}");
        assert!(asked(&asks).is_empty());
    }

    #[test]
    fn nothing_is_fetched_twice() {
        let (mut s, asks, now) = over_a_forecast();
        s.sound(norman());
        answer(&mut s, now);
        for at in [Point::from_lat_lon(34.4, -96.9), norman(), Point::from_lat_lon(35.9, -97.9)] {
            s.sound(at);
            assert_eq!((hour_shown(&s), s.sounding_status()), (Some(4), Status::Current));
        }
        for by in [1, -1, 1, -1] {
            s.step_forecast(by);
            rest(&mut s, now);
            if s.soundings.told.is_some() {
                answer(&mut s, now);
            }
        }
        assert_eq!(asked(&asks), [Some(4), Some(5)]);
        // What's kept has its limit.
        for hour in 0..60 {
            let want = Want { maker: Maker::Gfs, run: Run::new(0), hour, corner: [0, 0] };
            s.soundings.hear(Update::Here(want, Arc::new(Block::made_up([0, 0], &Example::Icy.profile()))), now);
        }
        assert_eq!(s.soundings.held.len(), MOST_HELD);
    }

    #[test]
    fn closing_it_any_way_leaves_nothing_behind_and_ends_the_fetching() {
        let ways: [fn(&mut State); 5] = [State::toggle_sounding, State::close_sounding, |s| _ = s.drop_forecast(), State::toggle_measure, State::pick_place];
        for (i, close) in ways.into_iter().enumerate() {
            let (mut s, asks, now) = over_a_forecast();
            s.sound(norman());
            answer(&mut s, now);
            s.sound(Point::from_lat_lon(40.0, -90.0));
            asked(&asks);
            close(&mut s);
            assert!(s.soundings.on.is_none() && s.soundings.held.is_empty() && s.soundings.told.is_none(), "{i}");
            assert_eq!(asked(&asks), [None], "{i}");
            // One that was already on its way.
            let want = Want { maker: Maker::Rap, run: Run::new(0), hour: 1, corner: [40, -90] };
            s.hear_sounding(Update::Here(want, Arc::new(Block::made_up([40, -90], &Example::Icy.profile()))));
            assert!(s.soundings.held.is_empty() && s.is_sounding_settled(), "{i}");
        }
    }

    #[test]
    fn it_needs_a_forecast_and_ends_the_other_tools() {
        let mut s = State::new();
        s.toggle_sounding();
        assert!(s.soundings.on.is_none());
        let (mut s, ..) = over_a_forecast();
        s.toggle_measure();
        assert!(s.soundings.on.is_none() && s.measure.is_some());
        s.toggle_sounding();
        assert!(s.soundings.on.is_some() && s.measure.is_none(), "only one tool is ever on");
    }

    #[test]
    fn a_missing_file_gives_way_to_the_next_and_none_at_all_says_so() {
        let (mut s, _asks, now) = over_a_forecast();
        // An hour that won't have passed by the end.
        s.step_forecast(3);
        s.sound(norman());
        let mut makers = Vec::new();
        while let Some(want) = s.soundings.told {
            makers.push((want.maker, want.run.ms));
            s.soundings.hear(Update::Gone(want, Gone::Missing), now);
            s.steer_sounding_at(now);
            assert!(makers.len() < 10, "it goes round in circles");
        }
        assert!(makers.iter().filter(|(maker, _)| *maker == Maker::Rap).count() == 3 && makers.iter().any(|(maker, _)| *maker == Maker::Gfs), "{makers:?}");
        assert!(makers.iter().enumerate().all(|(i, one)| !makers[..i].contains(one)), "each is tried once");
        assert_eq!((s.sounding_status(), hour_shown(&s)), (Status::NotOut, None));
        // Another run may come due meanwhile, but none of these is asked for again so soon.
        s.steer_sounding_at(now + GONE_MS / 2);
        assert!(s.soundings.told.is_none_or(|want| !makers.contains(&(want.maker, want.run.ms))));
        s.steer_sounding_at(now + GONE_MS + 1);
        assert!(s.soundings.told.is_some(), "it may be out by now");
    }

    #[test]
    fn a_lost_connection_says_so_and_keeps_the_last_one() {
        let (mut s, _asks, now) = over_a_forecast();
        s.sound(norman());
        s.soundings.hear(Update::Offline, now);
        s.steer_sounding_at(now);
        assert_eq!((s.sounding_status(), hour_shown(&s)), (Status::Offline, None));
        answer(&mut s, now);
        assert_eq!(s.sounding_status(), Status::Current);
        s.step_forecast(1);
        rest(&mut s, now);
        s.soundings.hear(Update::ShutOut, now);
        s.steer_sounding_at(now);
        assert_eq!((s.sounding_status(), hour_shown(&s)), (Status::ShutOut, Some(4)));
    }

    #[test]
    fn a_spot_the_model_has_nothing_for_says_so() {
        let (mut s, _asks, now) = over_a_forecast();
        s.sound(norman());
        let want = s.soundings.told.unwrap();
        s.soundings.hear(Update::Here(want, Arc::new(Block::made_up([60, 10], &Example::Icy.profile()))), now);
        s.steer_sounding_at(now);
        assert_eq!((s.sounding_status(), hour_shown(&s)), (Status::Nothing, None));
    }

    /// The same with the runs before it out too, and one of them on show.
    fn over_an_older_run(back: i64) -> (State, Receiver<Ask>, i64, i64) {
        let (mut s, asks, now) = over_a_forecast();
        let newest = s.forecast.newest(Side::Left).unwrap().ms;
        let runs = (0..12).map(|back| Run::new(newest - back * HOUR_MS)).map(|run| crate::forecast::feed::Listed { run, leads: MODELS[0].leads(run) });
        s.step_forecast(1);
        s.show_example_runs(runs.collect());
        s.step_run(-back as i32);
        assert_eq!(s.forecast.older_run(now), Some(newest - back * HOUR_MS));
        (s, asks, now, newest)
    }

    #[test]
    fn a_sounding_is_from_the_older_run_on_show_or_says_why_not() {
        let (mut s, _asks, now, newest) = over_an_older_run(2);
        let at = s.forecast_ms().unwrap();
        s.sound(norman());
        let want = s.soundings.told.unwrap();
        assert_eq!((want.maker, want.run.ms, want.valid_ms()), (Maker::Rap, newest - 2 * HOUR_MS, at));
        answer(&mut s, now);
        assert_eq!(s.sounding_status(), Status::Current);
        // It goes on following it back.
        s.step_run(-1);
        rest(&mut s, now);
        let want = s.soundings.told.unwrap();
        assert_eq!((want.run.ms, want.valid_ms()), (newest - 3 * HOUR_MS, at));
        // Where that run's file is gone, another's says that it's not the one on the map.
        s.soundings.hear(Update::Gone(want, Gone::Missing), now);
        s.steer_sounding_at(now);
        answer(&mut s, now);
        let choice = s.soundings.shown().unwrap().choice;
        assert!(choice.want.run.ms != newest - 3 * HOUR_MS && choice.older == source::Older::NotOut);
    }

    #[test]
    fn no_sounding_is_fetched_while_the_runs_play_or_are_stepped_through() {
        let (mut s, asks, now, newest) = over_an_older_run(1);
        s.sound(norman());
        answer(&mut s, now);
        asked(&asks);
        for _ in 0..4 {
            s.step_run(-1);
            s.now += 0.1;
            s.steer_sounding_at(now);
        }
        assert!(asked(&asks).is_empty() && s.sounding_status() == Status::Loading);
        s.now += SETTLE_SECONDS;
        s.steer_sounding_at(now);
        assert_eq!(s.soundings.told.unwrap().run.ms, newest - 5 * HOUR_MS, "only the one it rests on");
        answer(&mut s, now);
        asked(&asks);
        s.set_ending(crate::playback::Ending::Stop);
        s.play_runs();
        for _ in 0..12 {
            s.now += 2.0;
            s.play_on();
            if s.forecast.is_playing() {
                s.steer_sounding_at(now);
                assert!(asked(&asks).is_empty());
            }
        }
        assert!(!s.forecast.is_playing(), "it's through them all");
        rest(&mut s, now);
        assert_eq!(s.soundings.told.unwrap().run.ms, newest);
    }
}
