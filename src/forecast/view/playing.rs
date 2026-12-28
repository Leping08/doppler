//! Moving through a forecast's time: a step, a drag along the timeline, and playing it.

use super::{Forecast, Step, along_steps};
use crate::State;
use crate::compare::Side;
use crate::forecast::HOUR_MS;
use crate::forecast::runs::RUN_SECONDS;
use crate::playback::{Ending, LOOP_REST_SECONDS, Pace, Way};
use crate::recovery::now_ms;

/// How long a playing forecast rests on each hour or longer step.
const FRAME_SECONDS: f64 = 0.45;
/// How long it takes over an hour that comes in quarters, and over the hours after them, so that time goes by evenly. Two models take
/// twice as long, since there's twice as much to fetch.
pub(super) const HOUR_SECONDS: f64 = 0.8;
/// A loop that's left alone stops after so many times through. A long one doesn't fit in memory, so each time takes hundreds of
/// megabytes from free services.
const MOST_ROUNDS: u32 = 10;

impl Forecast {
    pub fn is_playing(&self) -> bool {
        self.next_frame.is_some()
    }

    /// How long to stay on a step while playing, in seconds. Where some hours come in quarters, every step gets as long as the time to
    /// the one it's going to.
    pub(in crate::forecast) fn rest(&self, steps: &[Step], index: usize, pace: Pace) -> f64 {
        if self.goes_by_runs() {
            return RUN_SECONDS / pace.speed.times();
        }
        let hours = |pair: &[Step]| (pair[1].ms - pair[0].ms) as f64 / HOUR_MS as f64;
        if !steps.windows(2).any(|pair| hours(pair) < 1.0) {
            return FRAME_SECONDS / pace.speed.times();
        }
        let from = if self.way == Way::Back { index.saturating_sub(1) } else { index };
        self.sides().len() as f64 * HOUR_SECONDS * steps[from..].windows(2).next().map_or(1.0, hours).min(1.0) / pace.speed.times()
    }
}

impl State {
    fn show_step(&mut self, index: usize) {
        let steps = self.forecast.steps(now_ms());
        self.forecast.at = steps.get(index).or(steps.last()).map(|step| step.ms).filter(|_| index > 0);
        self.steer_forecast();
    }

    /// Shows one of the hours or runs that are gone through.
    pub(in crate::forecast) fn show_reel(&mut self, reel: &[Step], index: usize) {
        match reel.get(index).and_then(|step| Some((step.ms, step.source(Side::Left)?.run.ms))) {
            Some((at, run)) if self.forecast.goes_by_runs() => {
                self.forecast.show_run(run, at, now_ms());
                self.steer_forecast();
            }
            _ => self.show_step(index),
        }
    }

    /// Stops playing, whichever it is.
    pub(in crate::forecast) fn pause_forecast(&mut self) {
        if self.forecast.next_frame.take().is_some() && self.forecast.goes_by_runs() {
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

    /// Plays the hours on from the step on show, or pauses whatever plays.
    pub fn play_forecast(&mut self) {
        if self.forecast.is_playing() {
            self.pause_forecast()
        } else {
            self.start_hours()
        }
        self.steer_forecast();
    }

    /// From the last step it starts over, unless it's to rock back from there.
    fn start_hours(&mut self) {
        self.forecast.go_by_hours(now_ms());
        let steps = self.forecast.steps(now_ms());
        if self.forecast.index(&steps) + 1 >= steps.len() && self.playback.pace.ending != Ending::Rock {
            self.show_step(0);
        }
        self.forecast.rounds = 0;
        self.forecast.next_frame = Some(self.now + self.forecast.rest(&steps, self.forecast.index(&steps), self.playback.pace));
    }

    /// Has a playing forecast stay on the step on show for as long as it should, or stop if there's nothing after it.
    pub(in crate::forecast) fn rest_on_step(&mut self) {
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
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::forecast::Lead;
    use crate::forecast::field::Field;
    use crate::forecast::picture::Picture;
    use crate::forecast::view::Source;
    use crate::forecast::view::tests::*;
    use crate::playback::Speed;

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
}
