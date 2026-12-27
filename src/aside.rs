//! What reads the radar, put aside while rainfall or a forecast takes its place on the map, and what changes when it's
//! switched off.

use crate::feed::Want;
use crate::layers::Layer;
use crate::menus::Open;
use crate::mosaic::Show;
use crate::rotation::Meter;
use crate::section::Section;
use crate::{Link, State};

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
    /// Rainfall or a forecast is on the map, in place of what's live.
    pub fn is_replaced(&self) -> bool {
        self.rainfall.shown.is_some() || self.forecast.on
    }

    /// The live map is on show without the radar, which the user switched off.
    pub fn radar_off(&self) -> bool {
        !self.layers.radar && !self.is_replaced()
    }

    /// The radar is out of sight, for either reason.
    pub fn radar_hidden(&self) -> bool {
        !self.layers.radar || self.is_replaced()
    }

    /// Call this before hiding the radar. The rest of the map then shows what's true now, since the loop is out of sight.
    pub fn put_radar_aside(&mut self) {
        if !self.is_replaced() {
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
        self.leave_empty_loop();
    }

    /// Takes away rainfall or a forecast. The radar comes back only if it was on.
    pub fn show_live(&mut self) {
        self.hide_rainfall();
        self.hide_forecast();
    }

    /// Takes away whatever hides the radar, and turns it on.
    pub fn show_radar(&mut self) {
        self.show_live();
        self.turn_radar_on();
    }

    pub fn turn_radar_on(&mut self) {
        if !self.layers.radar {
            self.toggle_layer(Layer::Radar);
        }
    }

    /// Follows the radar's switch. Its feeds rest while it's off, but the scans they brought stay, so that it's back at once.
    pub fn heed_radar_switch(&mut self) {
        if self.layers.radar {
            self.hold_frame();
            let link = if self.online() { Link::Connecting } else { Link::Offline };
            (self.radar.link, self.mosaics.link) = (link, link);
            if self.radar.scans.is_empty() { self.ask() } else { self.tell_radar(Want::Newest) }
            self.tell_national(Show::of(self.mosaics.wanted));
        } else {
            // They'd act on what can't be seen.
            (self.rotation, self.section, self.nearby, self.hovered_site, self.cells.selected) = (None, None, None, None, None);
            self.tell_radar(Want::Nothing);
            self.tell_national(Show::of(self.mosaics.wanted));
        }
        self.follow_cells(self.resting());
        self.leave_empty_loop();
        self.steer_satellite();
    }

    /// With the radar and the clouds both off there's no past hour to be in.
    pub fn leave_empty_loop(&mut self) {
        if !self.layers.radar && !self.layers.satellite {
            self.show_newest();
            self.open.take_if(|open| *open == Open::Pace);
        }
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
    use rune::Tx;

    use super::*;
    use crate::command::Command;
    use crate::palette::Product;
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

    fn off() -> State {
        let mut s = State::new();
        s.size = [1280.0, 820.0];
        s.toggle_layer(Layer::Radar);
        s
    }

    #[test]
    fn rainfall_and_a_forecast_work_with_the_radar_off_and_leave_it_off() {
        let mut s = off();
        s.show_rainfall(Period::Day);
        assert!(s.is_replaced() && !s.radar_off() && !s.can(Command::Layer(Layer::Radar)));
        s.show_forecast();
        assert!(s.forecast.on);
        s.show_live();
        assert!(s.radar_off() && !s.is_replaced());
        s.show_forecast();
        let escape = rune::KeyEvent { key: rune::Key::Escape, mods: Default::default() };
        assert!(s.on_key(&escape, &mut Tx::default()) && s.radar_off());
    }

    #[test]
    fn whatever_reads_the_radar_turns_it_on_or_says_that_it_is_off() {
        for command in [Command::Show(Product::Velocity), Command::Show(Product::Reflectivity), Command::Rotation, Command::Section, Command::Compare, Command::NextRadar] {
            let mut s = off();
            assert_ne!(s.is_on(command), Some(true), "{command:?}");
            s.run(command, &mut Tx::default());
            assert!(s.layers.radar && !s.radar_hidden(), "{command:?}");
        }
        for command in [Command::HigherTilt, Command::LowerTilt, Command::Dealias, Command::Smooth, Command::Layer(Layer::Cells)] {
            let mut s = off();
            let before = (s.prefs(), s.notice());
            s.run_or_explain(command, &mut Tx::default());
            assert!(s.prefs() == before.0 && s.notice().is_some_and(|words| words.contains("off")), "{command:?}");
        }
        let mut s = off();
        s.open_site(crate::geo::site("KFWS").unwrap());
        assert!(s.layers.radar, "choosing a radar is asking for one");
    }

    #[test]
    fn tools_that_read_the_radar_go_away_with_it_and_measuring_does_not() {
        for tool in [Command::Rotation, Command::Section] {
            let mut s = State::new();
            s.run(tool, &mut Tx::default());
            s.toggle_layer(Layer::Radar);
            assert!(s.metering().is_none() && s.sectioning().is_none(), "{tool:?}");
        }
        let mut s = State::new();
        crate::satellite::example(&mut s);
        let near = crate::geo::destination(s.site.at, 50_000.0, 90.0);
        assert!(crate::ui::beam_m(&s, near).is_some());
        s.toggle_layer(Layer::Radar);
        s.run(Command::Measure, &mut Tx::default());
        assert!(s.measure.is_some() && s.radar_off(), "distances don't need it");
        assert!(crate::ui::beam_m(&s, near).is_none(), "but the beam's height is the radar's");
    }

    #[test]
    fn two_maps_side_by_side_wait_for_the_radar() {
        let mut s = State::new();
        s.toggle_compare();
        let products = s.products();
        s.toggle_layer(Layer::Radar);
        assert!(!s.is_split());
        s.show_radar();
        assert!(s.is_split() && s.products() == products);
    }

    #[test]
    fn storm_cells_go_with_the_radar_and_come_back_with_it() {
        let mut s = State::new();
        s.show_example_cells();
        assert!(!s.shown_cells().is_empty());
        s.toggle_layer(Layer::Radar);
        assert!(s.shown_cells().is_empty() && s.showing_cells().is_none() && s.layers.cells);
        s.toggle_layer(Layer::Radar);
        assert!(!s.shown_cells().is_empty());
    }

    #[test]
    fn warnings_show_and_open_with_the_radar_off() {
        let mut s = off();
        s.warnings.stage(crate::alerts::examples());
        assert!(s.warnings.list.iter().filter(|w| w.kind.is_urgent()).all(|w| s.is_on_map(w)));
        let key = s.warnings.list[0].key.clone();
        s.select(&key);
        assert!(s.selected.is_some() && s.radar_off(), "reading one changes nothing else");
    }

    #[test]
    fn a_time_in_the_past_stays_on_show_as_the_radar_goes_and_comes() {
        let mut s = State::new();
        (s.layers.satellite, s.playback.at) = (true, Some(5));
        s.toggle_layer(Layer::Radar);
        assert_eq!(s.playback.at, Some(5));
        s.toggle_layer(Layer::Radar);
        assert_eq!(s.playback.at, Some(5));
        s.toggle_layer(Layer::Radar);
        s.toggle_layer(Layer::Satellite);
        assert!(s.at_newest() && s.times().is_empty() && !s.can(Command::Play), "with nothing on show there's no past to be in");
    }

    #[test]
    fn clouds_turned_off_under_rainfall_leave_no_loop_to_come_back_to() {
        for playing in [false, true] {
            let mut s = off();
            (s.layers.satellite, s.playback.at) = (true, Some(5));
            s.playback.next_frame = playing.then_some(0.0);
            s.show_rainfall(Period::Day);
            s.toggle_layer(Layer::Satellite);
            s.show_live();
            assert!(s.at_newest() && !s.is_playing() && !s.can(Command::Play));
        }
    }

    #[test]
    fn the_national_feed_rests_while_the_radar_is_off() {
        let (tx, asks) = std::sync::mpsc::channel();
        let mut s = State::new();
        (s.mosaics.feed, s.mosaics.wanted) = (Some(tx), true);
        s.toggle_layer(Layer::Radar);
        s.tell_national(Show::Again);
        s.toggle_layer(Layer::Radar);
        assert_eq!(asks.try_iter().collect::<Vec<_>>(), [Show::Paused, Show::Paused, Show::On]);
    }
}
