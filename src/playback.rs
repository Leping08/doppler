//! The past hour as a loop: which frame is on show, and what moves it.

use rune::Tx;

use crate::feed::HISTORY_SECONDS;
use crate::{History, State};

const LOOP_FRAME_SECONDS: f64 = 0.16;
/// How long a loop rests on the newest scan before starting over.
const LOOP_REST_SECONDS: f64 = 1.1;

/// Where in the past hour the map is.
#[derive(Default)]
pub struct Playback {
    /// The past time on show, in Unix milliseconds; `None` follows the newest.
    pub at: Option<i64>,
    /// The time a paused loop rested on when its feed lost touch.
    pub held: Option<i64>,
    /// When a playing loop moves on.
    pub next_frame: Option<f64>,
}

impl State {
    /// When each frame of the loop began, oldest first, in Unix milliseconds.
    pub fn times(&self) -> Vec<i64> {
        if self.national { self.mosaics.list.iter().map(|m| m.ms).collect() } else { self.frames().map(|s| s.start_ms).collect() }
    }

    pub fn shown_ms(&self) -> Option<i64> {
        if self.national { self.mosaic().map(|m| m.ms) } else { self.scan().map(|s| s.start_ms) }
    }

    /// How much of the loop on show has loaded.
    pub fn history(&self) -> History {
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
        self.playback.next_frame = if self.is_playing() { None } else { Some(self.now) };
        tx.request_poll();
    }

    /// Shows the loop's `index`th frame. The last one goes back to following the newest.
    pub fn show_frame(&mut self, index: usize) {
        let times = self.times();
        self.playback.at = times.get(index).copied().filter(|_| index + 1 < times.len());
        self.forget_lost_cell();
    }

    pub fn frame_index(&self) -> usize {
        let shown = self.shown_ms();
        self.times().iter().position(|&t| Some(t) == shown).unwrap_or(0)
    }

    /// Pauses on the frame nearest a point along the timeline, from 0 an hour back to 1 now.
    pub fn scrub(&mut self, along: f32) {
        self.playback.next_frame = None;
        let away = |ms: i64| (self.along(ms) - along).abs();
        let nearest = self.times().into_iter().enumerate().min_by(|a, b| away(a.1).total_cmp(&away(b.1))).map(|(i, _)| i);
        self.show_frame(nearest.unwrap_or(0));
    }

    /// Where a time sits on the timeline.
    pub fn along(&self, ms: i64) -> f32 {
        let newest = self.times().last().copied().unwrap_or(ms);
        1.0 - (newest - ms) as f32 / (HISTORY_SECONDS * 1000) as f32
    }

    pub fn show_newest(&mut self) {
        (self.playback.at, self.playback.next_frame) = (None, None);
        self.forget_lost_cell();
    }

    /// Pauses, then moves by whole frames.
    pub fn step(&mut self, by: i32) {
        self.playback.next_frame = None;
        let last = self.times().len().saturating_sub(1);
        self.show_frame(self.frame_index().saturating_add_signed(by as isize).min(last));
    }

    /// Moves a playing loop on when it's time, and says whether it did.
    pub fn play_loop(&mut self) -> bool {
        if self.playback.next_frame.is_none_or(|at| self.now < at) {
            return false;
        }
        let (index, count) = (self.frame_index(), self.times().len());
        let next = if index + 1 >= count { 0 } else { index + 1 };
        self.show_frame(next);
        let rest = if next + 1 >= count { LOOP_REST_SECONDS } else { LOOP_FRAME_SECONDS };
        self.playback.next_frame = Some(self.now + rest);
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
