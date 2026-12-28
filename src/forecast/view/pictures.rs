//! The pictures a forecast has at hand: which to show, which to fetch next, and which to drop when there are too many.

use std::sync::Arc;

use super::{Forecast, Source, Step};
use crate::compare::Side;
use crate::forecast::feed::Frame;
use crate::forecast::field::Field;
use crate::forecast::picture::Picture;
use crate::forecast::runs::{Fault, Through};
use crate::playback::{Pace, Way};

/// The most that pictures kept in memory may take.
const MOST_BYTES: usize = crate::limits::HERE.forecasts;
/// Steps fetched past the one on show, and the seconds' worth while it plays. At a high speed that would be more than can come in
/// time, and pausing would waste them.
const AHEAD: usize = 2;
const AHEAD_SECONDS: f64 = 2.7;
const MOST_AHEAD: usize = 16;

/// How soon each picture will be wanted, by what's on show and what's coming.
struct Wants {
    near: Vec<Frame>,
    models: Vec<usize>,
    field: Field,
    through: Through,
    /// The steps still to be played, in order: when each is, and its pictures.
    coming: Vec<(i64, Vec<Frame>)>,
    /// The time on show, and when its run started.
    shown: i64,
    run_shown: i64,
}

impl Wants {
    fn of(forecast: &Forecast, now_ms: i64, pace: Pace) -> Self {
        let shown = forecast.time_on_show(now_ms).unwrap_or(now_ms);
        let (steps, index) = forecast.reel(now_ms);
        let coming = if forecast.is_playing() { forecast.coming(index, steps.len(), pace) } else { Vec::new() };
        Self {
            near: forecast.near(now_ms, pace),
            models: forecast.models().collect(),
            field: forecast.field(),
            through: forecast.older.through,
            coming: coming.into_iter().map(|i| (steps[i].ms, forecast.frames(&steps[i]).collect())).collect(),
            shown,
            run_shown: forecast.run_on_show(shown).unwrap_or(shown),
        }
    }

    /// The greatest is the first to go. Those wanted now stay. Another field's go first, then those that playing will come to
    /// last, or that are furthest from the one on show.
    fn rank(&self, frame: &Frame) -> (bool, bool, usize, i64, i64) {
        let ms = frame.run.at(frame.lead);
        let away = (ms - self.shown).abs() * if ms < self.shown { 3 } else { 1 };
        (
            !self.near.contains(frame),
            !self.models.contains(&frame.model) || frame.field != self.field,
            self.coming.iter().position(|step| self.is_for(frame, step)).unwrap_or(self.coming.len()),
            away,
            (frame.run.ms - self.run_shown).abs(),
        )
    }

    /// Hours go by with whichever run's pictures are here, but the runs for one hour each need their own.
    fn is_for(&self, frame: &Frame, (ms, frames): &(i64, Vec<Frame>)) -> bool {
        match self.through {
            Through::Hours => *ms == frame.run.at(frame.lead),
            Through::Runs => frames.contains(frame),
        }
    }
}

impl Forecast {
    pub(in crate::forecast) fn frame(&self, model: usize, from: Source) -> Frame {
        Frame { model, field: self.field(), run: from.run, lead: from.lead, since: from.since }
    }

    pub(super) fn is_bad(&self, frame: &Frame) -> bool {
        self.fault(frame).is_some()
    }

    pub(in crate::forecast) fn fault(&self, frame: &Frame) -> Option<Fault> {
        self.bad.iter().find(|bad| bad.frame == *frame).map(|bad| bad.fault)
    }

    /// The picture in a half for a step: its own, or while that's on its way, an older run's for the same time. Totals side
    /// by side must be from the runs that match, and one of a run that was chosen from that run.
    pub fn picture_in(&self, side: Side, step: &Step) -> Option<&Arc<Picture>> {
        self.held_in(side, step).map(|(_, picture)| picture)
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

    pub(in crate::forecast) fn holds(&self, frame: &Frame) -> bool {
        self.held.iter().any(|(held, _)| held == frame)
    }

    /// Everything a step has to show is here.
    pub fn has(&self, step: &Step) -> bool {
        step.from != [None; 2] && self.frames(step).all(|frame| self.holds(&frame))
    }

    /// There's a picture for every half that will have one.
    pub(in crate::forecast) fn can_show(&self, step: &Step) -> bool {
        self.sides().iter().all(|side| step.source(*side).is_none() || self.picture_in(*side, step).is_some())
    }

    /// The frames to have at hand that aren't yet, most wanted first.
    pub(in crate::forecast) fn to_fetch(&self, now_ms: i64, pace: Pace) -> Vec<Frame> {
        self.near(now_ms, pace).into_iter().filter(|frame| !self.holds(frame)).collect()
    }

    /// The frames to have at hand, most wanted first: as many as there's room for, or those fetched last would push out others
    /// that are then fetched again.
    fn near(&self, now_ms: i64, pace: Pace) -> Vec<Frame> {
        let (steps, index) = self.reel(now_ms);
        // What's on show stays up until the oldest run is here to start from.
        let shown = self.step(now_ms).filter(|_| self.older.starting);
        let mut frames: Vec<Frame> = shown.iter().flat_map(|step| self.frames(step)).collect();
        for frame in self.steps_near(&steps, index, pace).into_iter().flat_map(|i| self.frames(&steps[i])) {
            if !frames.contains(&frame) {
                frames.push(frame);
            }
        }
        let mut room = MOST_BYTES;
        let fits = |frame: &Frame| {
            let left = room.checked_sub(self.likely_bytes(frame));
            room = left.unwrap_or(0);
            left.is_some()
        };
        frames.into_iter().take_while(fits).collect()
    }

    /// The step on show, those that come next, and the one behind it.
    fn steps_near(&self, steps: &[Step], index: usize, pace: Pace) -> Vec<usize> {
        let coming = if self.is_playing() { self.coming(index, steps.len(), pace) } else { (index..steps.len()).collect() };
        let behind = match self.way {
            Way::Onward => index.checked_sub(1),
            Way::Back => Some(index + 1).filter(|next| *next < steps.len()),
        };
        let mut near: Vec<usize> = coming.into_iter().take(self.ahead(steps, index, pace) + 1).collect();
        near.extend(behind.filter(|behind| !near.contains(behind)));
        near
    }

    /// How many steps to fetch past the one on show.
    fn ahead(&self, steps: &[Step], index: usize, pace: Pace) -> usize {
        if self.is_playing() {
            return ((AHEAD_SECONDS / self.rest(steps, index, pace)).ceil() as usize).min(MOST_AHEAD);
        }
        match self.older.through {
            Through::Hours => AHEAD,
            // The next step may as well be to the run before.
            Through::Runs => 1,
        }
    }

    /// How large a picture will be, which shows once another like it is here.
    fn likely_bytes(&self, frame: &Frame) -> usize {
        let is_like = |held: &Frame| (held.model, held.field, held.run.fine) == (frame.model, frame.field, frame.run.fine);
        self.held.iter().filter(|(held, _)| is_like(held)).map(|(_, picture)| picture.bytes()).max().unwrap_or(0)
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

    /// Keeps a picture, and drops those that will be wanted last until the rest fit in memory.
    pub(in crate::forecast) fn keep(&mut self, frame: Frame, picture: Arc<Picture>, now_ms: i64, pace: Pace) {
        self.held.retain(|(held, _)| *held != frame);
        self.held.push((frame, picture));
        if self.bytes_held() <= MOST_BYTES {
            return;
        }
        let wants = Wants::of(self, now_ms, pace);
        while self.bytes_held() > MOST_BYTES && self.held.len() > 1 {
            let last = (0..self.held.len()).max_by_key(|&i| wants.rank(&self.held[i].0)).expect("there's more than one");
            self.held.remove(last);
        }
    }

    fn bytes_held(&self) -> usize {
        self.held.iter().map(|(_, picture)| picture.bytes()).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::forecast::feed::{Listed, Update};
    use crate::forecast::view::playing::HOUR_SECONDS;
    use crate::forecast::view::tests::*;
    use crate::forecast::view::{LINGER_MS, Status};
    use crate::forecast::{HOUR_MS, Lead};
    use crate::playback::{Ending, Speed};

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
        assert!(f.bytes_held() <= MOST_BYTES);
        assert!((10..=14).all(|hour| f.has(&step(run(0), hour))), "those ahead stay");
        (f.on, f.closed_ms) = (false, Some(NOON));
        f.tidy(NOON + LINGER_MS + 1);
        assert!(f.held.is_empty(), "nobody's looking");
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
                    assert!(f.bytes_held() <= MOST_BYTES);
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
                assert!(f.bytes_held() <= MOST_BYTES);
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
