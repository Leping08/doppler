//! What reads the radar, put aside while rainfall or a forecast takes its place on the map.

use crate::State;
use crate::rotation::Meter;
use crate::section::Section;

#[derive(Default)]
pub struct Aside {
    at: Option<i64>,
    playing: bool,
    rotation: Option<Meter>,
    section: Option<Section>,
}

impl Aside {
    /// Where a paused loop will come back to.
    pub fn paused_at(&self) -> Option<i64> {
        self.at.filter(|_| !self.playing)
    }

    /// Another radar has other scans.
    pub fn forget_radar(&mut self) {
        *self = Self { section: self.section.take(), rotation: self.rotation.take().map(|_| Meter::default()), ..Self::default() };
    }

    /// Another tool has taken the map's clicks.
    pub fn forget_tools(&mut self) {
        (self.rotation, self.section) = (None, None);
    }
}

impl State {
    /// The radar is out of sight, with rainfall or a forecast in its place.
    pub fn radar_hidden(&self) -> bool {
        self.rainfall.shown.is_some() || self.forecast.on
    }

    /// Call this before hiding the radar. The rest of the map then shows what's true now, since the loop is out of sight.
    pub fn put_radar_aside(&mut self) {
        if !self.radar_hidden() {
            self.aside = Aside { at: self.playback.at.take(), playing: self.playback.next_frame.take().is_some(), rotation: self.rotation.take(), section: self.section.take() };
        }
    }

    /// The radar as it was left, once nothing hides it.
    pub fn bring_radar_back(&mut self) {
        let aside = std::mem::take(&mut self.aside);
        (self.playback.at, self.playback.next_frame) = (aside.at, aside.playing.then_some(self.now));
        if !self.is_picking() {
            (self.rotation, self.section) = (aside.rotation, aside.section);
        }
    }

    /// Takes away whatever hides the radar.
    pub fn show_radar(&mut self) {
        self.hide_rainfall();
        self.hide_forecast();
    }

    /// Makes way for a tool that reads the radar, in place of any put aside.
    pub fn show_radar_for_tool(&mut self) {
        if self.radar_hidden() {
            self.end_tools();
            self.show_radar();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rainfall::Period;

    #[test]
    fn a_loop_comes_back_as_it_was_after_rainfall_and_a_forecast_in_turn() {
        let mut s = State::new();
        s.playback.at = Some(5);
        s.show_rainfall(Period::Day);
        s.show_forecast();
        assert!(s.at_newest() && s.forecast.on && s.rainfall.shown.is_none(), "only one of them shows");
        s.show_rainfall(Period::Day);
        assert!(!s.forecast.on);
        s.show_forecast();
        s.hide_forecast();
        assert!(s.playback.at == Some(5) && !s.radar_hidden());
    }

    #[test]
    fn a_radar_tool_takes_the_place_of_what_hides_the_radar() {
        let mut s = State::new();
        s.show_forecast();
        s.toggle_rotation();
        assert!(!s.radar_hidden() && s.metering().is_some());
        s.show_forecast();
        assert!(s.metering().is_none());
        s.choose(crate::palette::Product::Velocity);
        assert!(!s.forecast.on);
    }
}
