//! Going between the radar, the satellite, rainfall and forecasts, and what each leaves to come back to.

use crate::feed::Want;
use crate::polling::Show;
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
    /// Rainfall or a forecast is on the map, in place of the radar or the satellite's clouds.
    pub fn is_replaced(&self) -> bool {
        self.rainfall.shown.is_some() || self.forecast.on
    }

    /// Clouds are on the map by themselves, with no radar.
    pub fn is_satellite_view(&self) -> bool {
        !self.layers.radar && !self.is_replaced()
    }

    /// Something else is on the map in place of the radar.
    pub fn is_radar_hidden(&self) -> bool {
        !self.layers.radar || self.is_replaced()
    }

    /// Call this before hiding the radar. The rest of the map then shows what's true now, since the loop is out of sight.
    pub fn put_radar_aside(&mut self) {
        if !self.is_replaced() {
            self.aside = Aside {
                at: self.playback.at.take(),
                playing: self.playback.next_frame.take().is_some(),
                rotation: self.rotation.take(),
                section: self.section.take(),
            };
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

    /// Takes away rainfall or a forecast, and goes back to the radar or the satellite, whichever was on show before.
    pub fn show_live(&mut self) {
        self.hide_rainfall();
        self.hide_forecast();
    }

    pub fn show_satellite(&mut self) {
        self.show_live();
        self.go_between(false);
    }

    pub fn show_radar(&mut self) {
        self.show_live();
        self.turn_radar_on();
    }

    pub fn toggle_satellite(&mut self) {
        if self.is_satellite_view() { self.show_radar() } else { self.show_satellite() }
    }

    /// The same under rainfall, which stays.
    pub fn turn_radar_on(&mut self) {
        self.go_between(true);
    }

    /// Goes from the satellite to the radar, or back. The radar's feeds rest in the satellite's view, but the scans they
    /// brought stay, so that it's back at once.
    fn go_between(&mut self, radar: bool) {
        if self.layers.radar == radar {
            return;
        }
        self.layers.radar = radar;
        if radar {
            self.hold_frame();
            let link = if self.is_online() { Link::Connecting } else { Link::Offline };
            (self.radar.link, self.mosaics.link) = (link, link);
            if self.radar.scans.is_empty() { self.ask() } else { self.tell_radar(Want::Newest) }
        } else {
            // They'd act on what can't be seen.
            (self.rotation, self.section, self.nearby, self.hovered_site, self.cells.selected) = (None, None, None, None, None);
            self.tell_radar(Want::Nothing);
        }
        self.tell_national(Show::of(self.mosaics.wanted));
        self.follow_cells(self.is_resting());
        self.steer_satellite();
    }

    /// Makes way for a tool that reads the radar, in place of any put aside.
    pub fn show_radar_for_tool(&mut self) {
        if self.is_radar_hidden() {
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
    use crate::layers::Layer;
    use crate::palette::Product;
    use crate::rainfall::Period;

    #[test]
    fn a_loop_comes_back_as_it_was_after_rainfall_and_a_forecast_in_turn() {
        let mut s = State::new();
        s.playback.at = Some(5);
        s.show_rainfall(Period::Day);
        s.show_forecast();
        assert!(s.is_at_newest() && s.forecast.on && s.rainfall.shown.is_none(), "only one of them shows");
        s.show_rainfall(Period::Day);
        assert!(!s.forecast.on);
        s.show_forecast();
        s.hide_forecast();
        assert!(s.playback.at == Some(5) && !s.is_radar_hidden());
    }

    #[test]
    fn a_radar_tool_takes_the_place_of_what_hides_the_radar() {
        let mut s = State::new();
        s.show_forecast();
        s.toggle_rotation();
        assert!(!s.is_radar_hidden() && s.metering().is_some());
        s.show_forecast();
        assert!(s.metering().is_none());
        s.choose(crate::palette::Product::Velocity);
        assert!(!s.forecast.on);
    }

    fn satellite() -> State {
        let mut s = State::new();
        s.size = [1280.0, 820.0];
        s.show_satellite();
        s
    }

    /// Which of the views at the top is chosen. Only one ever is.
    fn chosen(s: &State) -> &'static str {
        let views =
            [("Radar", !s.is_radar_hidden()), ("Satellite", s.is_satellite_view()), ("Rainfall", s.rainfall.shown.is_some()), ("Forecast", s.forecast.on)];
        let on: Vec<_> = views.into_iter().filter(|view| view.1).map(|view| view.0).collect();
        assert_eq!(on.len(), 1, "{on:?}");
        on[0]
    }

    #[test]
    fn each_view_is_one_click_from_every_other() {
        type Click = (&'static str, fn(&mut State));
        let clicks: [Click; 4] =
            [("Radar", State::show_radar), ("Satellite", State::show_satellite), ("Rainfall", State::show_last_rainfall), ("Forecast", State::show_forecast)];
        for before in clicks {
            for from in clicks {
                for to in clicks {
                    let mut s = State::new();
                    (before.1)(&mut s);
                    (from.1)(&mut s);
                    (to.1)(&mut s);
                    assert_eq!(chosen(&s), to.0, "from {} by way of {}", from.0, before.0);
                }
            }
        }
    }

    #[test]
    fn visiting_the_satellite_leaves_the_clouds_under_the_radar_as_they_were() {
        use crate::satellite::kind::Kind;
        for under_radar in [false, true] {
            let mut s = State::new();
            s.layers.satellite = under_radar;
            s.show_satellite();
            assert!(s.is_layer_on(Layer::Satellite), "they're the view");
            s.show_clouds(Kind::Visible);
            s.next_clouds();
            s.next_clouds();
            s.run_or_explain(Command::Layer(Layer::Satellite), &mut Tx::default());
            assert!(s.is_satellite_view() && s.notice().is_some(), "the key for the layer only says why it does nothing");
            s.show_rainfall(Period::Day);
            s.show_radar();
            assert_eq!(s.layers.satellite, under_radar);
            assert_eq!(s.layers.clouds, Kind::WaterVapor, "the kind of picture is shared");
        }
    }

    #[test]
    fn escape_leaves_rainfall_or_a_forecast_for_the_view_before_it() {
        let escape = rune::KeyEvent { key: rune::Key::Escape, mods: Default::default() };
        for (view, show) in [("Radar", State::show_radar as fn(&mut State)), ("Satellite", State::show_satellite)] {
            let mut s = State::new();
            show(&mut s);
            s.show_rainfall(Period::Day);
            s.show_forecast();
            assert_eq!(chosen(&s), "Forecast");
            assert!(s.on_key(&escape, &mut Tx::default()));
            assert_eq!(chosen(&s), view);
            s.show_rainfall(Period::Day);
            assert!(s.on_key(&escape, &mut Tx::default()));
            assert_eq!(chosen(&s), view);
        }
    }

    #[test]
    fn whatever_needs_the_radar_goes_to_its_view_or_says_so() {
        for command in
            [Command::Show(Product::Velocity), Command::Show(Product::Reflectivity), Command::Rotation, Command::Section, Command::Compare, Command::NextRadar]
        {
            let mut s = satellite();
            assert_ne!(s.is_on(command), Some(true), "{command:?}");
            s.run(command, &mut Tx::default());
            assert_eq!(chosen(&s), "Radar", "{command:?}");
        }
        for command in [Command::HigherTilt, Command::LowerTilt, Command::Dealias, Command::Smooth, Command::Layer(Layer::Cells)] {
            let mut s = satellite();
            let before = (s.prefs(), s.notice());
            s.run_or_explain(command, &mut Tx::default());
            assert!(s.prefs() == before.0 && s.notice().is_some_and(|words| words.contains("Choose Radar")), "{command:?}");
        }
        let mut s = satellite();
        s.open_site(crate::geo::site("KFWS").unwrap());
        assert_eq!(chosen(&s), "Radar", "choosing a radar is asking for one");
    }

    #[test]
    fn tools_that_read_the_radar_go_away_with_it_and_measuring_does_not() {
        for tool in [Command::Rotation, Command::Section] {
            let mut s = State::new();
            s.run(tool, &mut Tx::default());
            s.show_satellite();
            assert!(s.metering().is_none() && s.sectioning().is_none(), "{tool:?}");
        }
        let mut s = State::new();
        crate::satellite::example(&mut s);
        let near = crate::geo::destination(s.site.at, 50_000.0, 90.0);
        assert!(crate::ui::beam_m(&s, near).is_some());
        s.show_satellite();
        s.run(Command::Measure, &mut Tx::default());
        assert!(s.measure.is_some() && s.is_satellite_view(), "distances don't need it");
        assert!(crate::ui::beam_m(&s, near).is_none(), "but the beam's height is the radar's");
    }

    #[test]
    fn two_maps_side_by_side_wait_for_the_radar() {
        let mut s = State::new();
        s.toggle_compare();
        let products = s.products();
        s.show_satellite();
        assert!(!s.is_split());
        s.show_radar();
        assert!(s.is_split() && s.products() == products);
    }

    #[test]
    fn storm_cells_go_with_the_radar_and_come_back_with_it() {
        let mut s = State::new();
        s.show_example_cells();
        assert!(!s.shown_cells().is_empty());
        s.show_satellite();
        assert!(s.shown_cells().is_empty() && s.showing_cells().is_none() && s.layers.cells);
        s.show_radar();
        assert!(!s.shown_cells().is_empty());
    }

    #[test]
    fn warnings_show_and_open_over_the_satellite() {
        let mut s = satellite();
        s.warnings.stage(crate::alerts::examples());
        assert!(s.warnings.list.iter().filter(|w| w.kind.is_urgent()).all(|w| s.is_on_map(w)));
        let key = s.warnings.list[0].key.clone();
        s.select(&key);
        assert!(s.selected.is_some() && s.is_satellite_view(), "reading one changes nothing else");
    }

    #[test]
    fn a_time_in_the_past_stays_on_show_between_the_radar_and_the_satellite() {
        let mut s = State::new();
        s.playback.at = Some(5);
        s.show_satellite();
        assert_eq!(s.playback.at, Some(5));
        s.show_rainfall(Period::Day);
        assert!(s.is_at_newest(), "rainfall has no loop");
        s.show_live();
        assert_eq!(s.playback.at, Some(5));
        s.show_radar();
        assert_eq!(s.playback.at, Some(5));
    }

    #[test]
    fn the_national_feed_rests_in_the_satellites_view() {
        let (tx, asks) = std::sync::mpsc::channel();
        let mut s = State::new();
        (s.mosaics.feed, s.mosaics.wanted) = (Some(tx), true);
        s.show_satellite();
        s.tell_national(Show::Again);
        s.show_radar();
        assert_eq!(asks.try_iter().collect::<Vec<_>>(), [Show::Paused, Show::Paused, Show::On]);
    }
}
