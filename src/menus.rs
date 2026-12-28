//! What's open of the panels, cards and sheets that come out of a button. Only one is at a time, so that none lies over another.

use crate::State;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Open {
    Layers,
    GoTo,
    /// The tools and the settings.
    More,
    /// The saved places' panel, which *Go to* leads on to.
    Places,
    /// The next seven days somewhere.
    Week,
    /// How fast a timeline plays, and what happens at its end.
    Pace,
    /// How much the clouds' past hour takes of someone's mobile data, before it plays.
    Hour,
    /// What a view shows.
    Fields,
    /// Which model a forecast comes from.
    Models,
}

impl Open {
    /// It stays while the user works with the map, rather than closing with a click there.
    fn stays(self) -> bool {
        matches!(self, Open::Places | Open::Week)
    }
}

impl State {
    pub fn is_open(&self, what: Open) -> bool {
        self.open == Some(what)
    }

    pub fn toggle(&mut self, what: Open) {
        let was = self.is_open(what);
        (self.picker, self.editing, self.forecast.credit_open) = (None, None, false);
        self.open = (!was).then_some(what);
    }

    /// Whether the saved places or a week have the right side of a computer's window.
    pub fn has_side_panel(&self) -> bool {
        self.is_open(Open::Places) || self.is_open(Open::Week)
    }

    /// Closes a menu or a card of choices, and says whether there was one.
    pub fn close_menu(&mut self) -> bool {
        self.open.take_if(|open| !open.stays()).is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_menu_takes_the_place_of_another() {
        let mut s = State::new();
        s.toggle(Open::Layers);
        s.toggle(Open::More);
        assert!(s.is_open(Open::More) && !s.is_open(Open::Layers));
        s.toggle(Open::More);
        assert_eq!(s.open, None);
    }

    #[test]
    fn a_click_on_the_map_closes_a_menu_and_does_nothing_else() {
        for menu in [Open::Layers, Open::GoTo, Open::More, Open::Pace, Open::Fields, Open::Models] {
            let mut s = State::new();
            s.on_resize([0.0, 0.0, 1280.0, 820.0]);
            (s.open, s.selected) = (Some(menu), Some("a warning".into()));
            s.click([600.0, 300.0], 1);
            assert!(s.open.is_none() && s.selected.is_some(), "{menu:?}");
            s.click([600.0, 300.0], 1);
            assert!(s.selected.is_none());
        }
    }

    #[test]
    fn the_places_stay_open_while_the_map_is_clicked() {
        let mut s = State::new();
        s.on_resize([0.0, 0.0, 1280.0, 820.0]);
        s.toggle(Open::Places);
        s.click([600.0, 300.0], 1);
        assert!(s.is_open(Open::Places));
    }

    #[test]
    fn changing_between_radar_rainfall_and_a_forecast_closes_what_was_theirs() {
        let mut s = State::new();
        for (menu, change) in [
            (Open::Pace, State::show_forecast as fn(&mut State)),
            (Open::Fields, State::show_last_rainfall),
            (Open::Pace, State::show_forecast),
            (Open::Models, State::show_radar),
        ] {
            s.open = Some(menu);
            change(&mut s);
            assert_eq!(s.open, None, "{menu:?}");
        }
    }
}
