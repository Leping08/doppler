//! The past hour as a loop: which frame is on show, and what moves it. How fast it goes and what it does at the end are the
//! forecast's too.

use rune::Tx;
use serde::{Deserialize, Serialize};

use crate::feed::HISTORY_SECONDS;
use crate::{History, State};

const LOOP_FRAME_SECONDS: f64 = 0.16;
/// How long a loop rests on the last frame before it goes on.
pub const LOOP_REST_SECONDS: f64 = 1.1;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Speed {
    Half,
    #[default]
    Normal,
    Double,
    Quadruple,
}

impl Speed {
    pub const ALL: [Speed; 4] = [Speed::Half, Speed::Normal, Speed::Double, Speed::Quadruple];

    pub fn times(self) -> f64 {
        match self {
            Speed::Half => 0.5,
            Speed::Normal => 1.0,
            Speed::Double => 2.0,
            Speed::Quadruple => 4.0,
        }
    }

    pub fn short_name(self) -> &'static str {
        match self {
            Speed::Half => "\u{bd}\u{d7}",
            Speed::Normal => "1\u{d7}",
            Speed::Double => "2\u{d7}",
            Speed::Quadruple => "4\u{d7}",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Speed::Half => "Half speed",
            Speed::Normal => "Normal speed",
            Speed::Double => "Double speed",
            Speed::Quadruple => "Four times the speed",
        }
    }
}

/// What playing does at the last frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ending {
    Stop,
    #[default]
    StartOver,
    /// Goes back through the frames to the first, and then forward again.
    Rock,
}

impl Ending {
    pub const ALL: [Ending; 3] = [Ending::Stop, Ending::StartOver, Ending::Rock];

    pub fn short_name(self) -> &'static str {
        match self {
            Ending::Stop => "Stop",
            Ending::StartOver => "Start over",
            Ending::Rock => "Rock",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Ending::Stop => "Stop at the end",
            Ending::StartOver => "Start over at the end",
            Ending::Rock => "Rock back and forth",
        }
    }

    /// The frame that follows one of so many, and which way that goes. `None` once there's nothing more to play.
    pub fn after(self, index: usize, count: usize, way: Way) -> Option<(usize, Way)> {
        match (self, way) {
            (Ending::Rock, Way::Back) if index > 0 => Some((index - 1, Way::Back)),
            _ if index + 1 < count => Some((index + 1, Way::Onward)),
            (Ending::Stop, _) => None,
            (Ending::StartOver, _) => Some((0, Way::Onward)),
            (Ending::Rock, _) => Some((index.saturating_sub(1), Way::Back)),
        }
    }
}

/// Which way through time a loop is going.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Way {
    #[default]
    Onward,
    Back,
}

/// How the past hour and forecasts play, which settings remember.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Pace {
    pub speed: Speed,
    pub ending: Ending,
}

/// Where in the past hour the map is.
#[derive(Default)]
pub struct Playback {
    /// The past time on show, in Unix milliseconds; `None` follows the newest.
    pub at: Option<i64>,
    /// The time a paused loop rested on when its feed lost touch.
    pub held: Option<i64>,
    /// When a playing loop moves on.
    pub next_frame: Option<f64>,
    pub way: Way,
    pub pace: Pace,
}

impl State {
    /// When each frame of the loop began, oldest first, in Unix milliseconds. In the satellite's view it's the clouds' loop.
    pub fn times(&self) -> Vec<i64> {
        if !self.layers.radar {
            return self.cloud_times();
        }
        if self.national { self.mosaics.list.iter().map(|m| m.ms).collect() } else { self.frames().map(|s| s.start_ms).collect() }
    }

    pub fn shown_ms(&self) -> Option<i64> {
        if !self.layers.radar {
            return self.shown_cloud_ms();
        }
        if self.national { self.mosaic().map(|m| m.ms) } else { self.scan().map(|s| s.start_ms) }
    }

    /// How much of the loop on show has loaded.
    pub fn history(&self) -> History {
        if !self.layers.radar {
            return self.cloud_history();
        }
        if self.national { self.mosaics.history } else { self.radar.history }
    }

    /// The newest scan is on show, and will keep being.
    pub fn at_newest(&self) -> bool {
        self.playback.at.is_none()
    }

    pub fn is_playing(&self) -> bool {
        self.playback.next_frame.is_some()
    }

    pub fn toggle_play(&mut self, tx: &mut Tx) {
        if self.is_playing() {
            self.playback.next_frame = None;
        } else {
            self.playback.next_frame = Some(self.now);
            self.look_back();
            if self.playback.pace.ending == Ending::Stop && self.at_newest() && !self.awaits_clouds() {
                self.show_frame(0);
                self.playback.next_frame = Some(self.now + self.frame_seconds());
            }
        }
        tx.request_poll();
    }

    pub fn set_speed(&mut self, speed: Speed) {
        self.playback.pace.speed = speed;
        self.steer_forecast();
    }

    pub fn set_ending(&mut self, ending: Ending) {
        self.playback.pace.ending = ending;
        if ending != Ending::Rock {
            (self.playback.way, self.forecast.way) = (Way::Onward, Way::Onward);
        }
        self.steer_forecast();
    }

    fn frame_seconds(&self) -> f64 {
        LOOP_FRAME_SECONDS / self.playback.pace.speed.times()
    }

    /// Shows the loop's `index`th frame. The last one goes back to following the newest.
    pub fn show_frame(&mut self, index: usize) {
        let times = self.times();
        let newest_is_here = times.last().is_none_or(|&last| self.cloud_end(last) == last);
        self.playback.at = times.get(index).copied().filter(|_| index + 1 < times.len() || !newest_is_here);
        self.forget_lost_cell();
    }

    pub fn frame_index(&self) -> usize {
        let shown = self.shown_ms();
        self.times().iter().position(|&t| Some(t) == shown).unwrap_or(0)
    }

    /// Pauses on the frame nearest a point along the timeline, from 0 an hour back to 1 now.
    pub fn scrub(&mut self, along: f32) {
        (self.playback.next_frame, self.playback.way) = (None, Way::Onward);
        self.look_back();
        let away = |ms: i64| (self.along(ms) - along).abs();
        let nearest = self.times().into_iter().enumerate().min_by(|a, b| away(a.1).total_cmp(&away(b.1))).map(|(i, _)| i);
        self.show_frame(nearest.unwrap_or(0));
    }

    /// Where a time sits on the timeline.
    pub fn along(&self, ms: i64) -> f32 {
        let newest = self.times().last().map_or(ms, |&last| self.cloud_end(last));
        1.0 - (newest - ms) as f32 / (HISTORY_SECONDS * 1000) as f32
    }

    pub fn show_newest(&mut self) {
        (self.playback.at, self.playback.next_frame) = (None, None);
        self.forget_lost_cell();
    }

    /// Pauses, then moves by whole frames.
    pub fn step(&mut self, by: i32) {
        (self.playback.next_frame, self.playback.way) = (None, Way::Onward);
        self.look_back();
        let last = self.times().len().saturating_sub(1);
        self.show_frame(self.frame_index().saturating_add_signed(by as isize).min(last));
    }

    /// Moves a playing loop on when it's time, and says whether it did.
    pub fn play_loop(&mut self) -> bool {
        if self.playback.next_frame.is_none_or(|at| self.now < at) {
            return false;
        }
        if self.awaits_clouds() {
            self.playback.next_frame = Some(self.now + LOOP_REST_SECONDS);
            return false;
        }
        let (index, count) = (self.frame_index(), self.times().len());
        let ending = self.playback.pace.ending;
        // It was waiting for the clouds, and begins now that they're in.
        if ending == Ending::Stop && self.at_newest() && count > 1 {
            self.show_frame(0);
            self.playback.next_frame = Some(self.now + self.frame_seconds());
            return true;
        }
        let Some((next, way)) = ending.after(index, count, self.playback.way) else {
            self.playback.next_frame = None;
            return true;
        };
        self.playback.way = way;
        self.show_frame(next);
        let rest = if next + 1 >= count { LOOP_REST_SECONDS } else { self.frame_seconds() };
        self.playback.next_frame = ending.after(next, count, way).map(|_| self.now + rest);
        true
    }

    /// Keeps a paused loop's frame through the scans that are about to arrive, however old it is.
    pub fn hold_frame(&mut self) {
        self.playback.held = self.playback.at.filter(|_| !self.is_playing()).or(self.aside.paused_at());
    }

    /// The frame a paused loop rests on is being kept past its hour.
    pub fn holding(&self) -> bool {
        let Playback { at, held, .. } = self.playback;
        held.is_some() && (held == at || held == self.aside.paused_at())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::mosaic::{Grid, Mosaic};

    /// The frames shown from the first on, and whether it's still going.
    fn played(ending: Ending, count: usize, turns: usize) -> (Vec<usize>, bool) {
        let mut at = Some((0, Way::Onward));
        let shown = (0..turns).map_while(|_| {
            at = at.and_then(|(index, way)| ending.after(index, count, way));
            at.map(|at| at.0)
        });
        (shown.collect(), at.is_some())
    }

    #[test]
    fn a_loop_stops_starts_over_or_rocks_and_never_skips_a_frame() {
        assert_eq!(played(Ending::Stop, 4, 9), (vec![1, 2, 3], false));
        assert_eq!(played(Ending::StartOver, 4, 9), (vec![1, 2, 3, 0, 1, 2, 3, 0, 1], true));
        assert_eq!(played(Ending::Rock, 4, 9), (vec![1, 2, 3, 2, 1, 0, 1, 2, 3], true));
        for ending in [Ending::StartOver, Ending::Rock] {
            assert_eq!(played(ending, 1, 3), (vec![0; 3], true), "one frame while the rest load");
        }
    }

    /// The national loop, which needs nothing but times.
    fn looping(ending: Ending) -> State {
        let mut s = State::new();
        s.national = true;
        let grid = Arc::new(Grid { cols: 1, rows: 1, cell_deg: 1.0, index: vec![-1], sheet: Vec::new() });
        s.mosaics.list = (1..=4).map(|i| Mosaic { ms: i * 120_000, full: grid.clone(), half: grid.clone() }).collect();
        s.playback.pace = Pace { speed: Speed::Double, ending };
        s
    }

    fn turns(s: &mut State, count: usize) -> Vec<usize> {
        (0..count).map(|_| {
            s.now += LOOP_REST_SECONDS;
            s.play_loop();
            s.frame_index()
        }).collect()
    }

    #[test]
    fn the_past_hour_plays_as_the_forecast_does() {
        let mut s = looping(Ending::Rock);
        s.toggle_play(&mut Tx::default());
        assert_eq!(turns(&mut s, 7), [2, 1, 0, 1, 2, 3, 2], "from the newest it goes back");
        s.step(1);
        assert!(s.frame_index() == 3 && !s.is_playing());

        let mut s = looping(Ending::Stop);
        s.toggle_play(&mut Tx::default());
        assert_eq!(s.frame_index(), 0, "from the newest there's only the start to go to");
        assert_eq!(turns(&mut s, 4), [1, 2, 3, 3]);
        assert!(s.at_newest() && !s.is_playing(), "it's live again");
    }

    #[test]
    fn a_faster_loop_rests_less_on_each_frame() {
        let mut s = looping(Ending::StartOver);
        s.toggle_play(&mut Tx::default());
        s.play_loop();
        let rest = s.playback.next_frame.unwrap() - s.now;
        assert!((rest - LOOP_FRAME_SECONDS / 2.0).abs() < 1e-9);
    }
}
