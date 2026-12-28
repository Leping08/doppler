//! The next seven days somewhere: an ordinary weather forecast for one place, from the Weather Service. It has nothing to do with
//! the Forecast view, which draws weather models on the map.

pub mod example;
pub mod feed;
pub mod read;

use std::sync::Arc;
use std::sync::mpsc::Sender;

use jiff::Timestamp;
use jiff::civil::Date;

use crate::geo::Point;
use crate::location::Wants;
use crate::menus::Open;
use crate::places::Place;
use crate::units::Temperature;
use crate::{State, zones};
use feed::{Ask, Update, Want};
use read::{Day, Forecast, Nowhere, Period};

/// The service makes a new one several times a day, so one from longer ago than this is old, whatever became of the next.
pub const OLD_HOURS: i64 = 24;

/// Whose week it is.
#[derive(Clone, Debug, PartialEq)]
pub enum Of {
    Here,
    /// A saved place, by name.
    Place(String),
    /// Somewhere picked on the map.
    Spot,
}

/// What keeps a forecast from being shown, or from being up to date.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    Nowhere(Nowhere),
    /// The service can't be reached, and will be tried again.
    Offline,
}

/// The week that's on show.
#[derive(Clone, Debug, PartialEq)]
pub struct On {
    pub of: Of,
    /// `None` until the user has been found, or has picked a spot.
    pub at: Option<Point>,
    pub halves: Option<Arc<Forecast>>,
    pub hours: Option<Arc<Vec<Period>>>,
    pub trouble: Option<Trouble>,
    /// The day that's open.
    pub day: Option<Date>,
}

impl On {
    pub fn new(of: Of, at: Option<Point>) -> Self {
        Self { of, at, halves: None, hours: None, trouble: None, day: None }
    }

    pub fn days(&self, now: Timestamp) -> Vec<Day<'_>> {
        self.halves.as_ref().map_or_else(Vec::new, |halves| halves.days(now))
    }

    /// It was made so long ago that it can't be trusted.
    pub fn is_old(&self, now: Timestamp) -> bool {
        self.halves.as_ref().is_some_and(|halves| now.duration_since(halves.made).as_hours() >= OLD_HOURS)
    }
}

#[derive(Default)]
pub struct Week {
    pub on: Option<On>,
    /// The time a scene is set at. Nothing is fetched for one.
    pub staged: Option<Timestamp>,
    feed: Option<Sender<Ask>>,
    /// What the feed was last told to fetch.
    told: Option<Want>,
}

impl State {
    /// The time the week is told from.
    pub fn week_now(&self) -> Timestamp {
        self.week.staged.unwrap_or_else(Timestamp::now)
    }

    /// Shows the week where the user is, and has the system ask them first whether it may say where that is.
    pub fn open_week_here(&mut self) {
        self.open_week(On::new(Of::Here, self.location.at));
        self.find_here(Wants::Week);
    }

    /// The same, but only if they've already said that it may. They may want to look at another place.
    pub fn show_week_here(&mut self) {
        self.open_week(On::new(Of::Here, self.location.at));
        self.find_here_quietly();
    }

    pub fn open_week_of(&mut self, place: &Place) {
        self.open_week(On::new(Of::Place(place.name.clone()), Some(place.at())));
    }

    /// Takes the next click on the map as the spot whose week to show.
    pub fn pick_week(&mut self) {
        self.end_tools();
        self.close_cards();
        self.open_week(On::new(Of::Spot, None));
    }

    pub fn is_picking_week(&self) -> bool {
        self.is_open(Open::Week) && self.week.on.as_ref().is_some_and(|on| on.of == Of::Spot && on.at.is_none())
    }

    pub fn open_week_at(&mut self, at: Point) {
        self.open_week(On::new(Of::Spot, Some(at)));
    }

    pub fn open_week(&mut self, on: On) {
        (self.picker, self.editing, self.list_open) = (None, None, self.list_open && !crate::ui::on_a_phone());
        let was = self.week.on.replace(on);
        (self.open, self.week.staged) = (Some(Open::Week), None);
        let want = self.week_wanted();
        // The feed tells of a spot once. What it has said of this one still holds.
        if let (Some(on), Some(was)) = (&mut self.week.on, was.filter(|_| want.is_some() && want == self.week.told)) {
            (on.halves, on.hours, on.trouble) = (was.halves, was.hours, was.trouble);
        }
        self.tend_week();
    }

    pub fn toggle_week(&mut self) {
        if self.is_open(Open::Week) { self.close_week() } else { self.show_week_here() }
    }

    pub fn close_week(&mut self) {
        self.open.take_if(|open| *open == Open::Week);
        self.tend_week();
    }

    /// Opens a day of it, or closes the one that's open.
    pub fn toggle_day(&mut self, date: Date) {
        if let Some(on) = &mut self.week.on {
            on.day = Some(date).filter(|date| on.day != Some(*date));
        }
    }

    /// Whether the week on show is where the user is, or will be once that's known.
    pub fn is_week_here(&self) -> bool {
        self.is_open(Open::Week) && self.week.on.as_ref().is_some_and(|on| on.of == Of::Here)
    }

    /// Takes where the user turned out to be, when that isn't what's on show already.
    pub fn hear_week_here(&mut self) {
        if self.is_week_here() && self.week.on.as_ref().is_some_and(|on| on.at != self.location.at) {
            self.open_week(On::new(Of::Here, self.location.at));
        }
    }

    /// What the feed should be fetching, if someone may be looking.
    fn week_wanted(&self) -> Option<Want> {
        let looking = self.is_open(Open::Week) && !self.is_resting() && self.week.staged.is_none();
        let celsius = self.units.temperature == Temperature::Celsius;
        let at = self.week.on.as_ref().filter(|_| looking).and_then(|on| on.at);
        at.map(|at| Want { at: zones::coordinates(at), celsius })
    }

    /// Has the feed fetch the week on show and keep it up to date.
    pub fn tend_week(&mut self) {
        let want = self.week_wanted();
        if self.week.told != want {
            self.week.told.clone_from(&want);
            if let Some(feed) = &self.week.feed {
                feed.send(Ask::Show(want)).ok();
            }
        }
    }

    pub fn week_again(&self) {
        if let Some(feed) = &self.week.feed {
            feed.send(Ask::Again).ok();
        }
    }

    fn hear_week(&mut self, update: Update) {
        let (Update::Halves(want, _) | Update::Hours(want, _) | Update::Nowhere(want, _) | Update::Current(want) | Update::Offline(want)) = &update;
        // One for a place that's no longer on show has no one to show it to.
        let Some(on) = self.week.on.as_mut().filter(|_| self.week.told.as_ref() == Some(want)) else { return };
        match update {
            Update::Halves(_, halves) => {
                // It may have been fetched long ago. Only the feed can say that it's current.
                on.trouble = on.trouble.filter(|trouble| *trouble == Trouble::Offline);
                on.halves = Some(halves);
            }
            Update::Hours(_, hours) => on.hours = Some(hours),
            Update::Nowhere(_, why) => (on.halves, on.hours, on.trouble) = (None, None, Some(Trouble::Nowhere(why))),
            Update::Current(_) => on.trouble = on.trouble.filter(|trouble| *trouble != Trouble::Offline),
            Update::Offline(_) => on.trouble = Some(Trouble::Offline),
        }
    }

    /// There's nothing more to wait for.
    pub fn is_week_settled(&self) -> bool {
        !self.is_open(Open::Week) || self.week.on.as_ref().is_none_or(|on| on.at.is_none() || on.trouble.is_some() || on.halves.is_some() && on.hours.is_some())
    }
}

pub fn start(app: &rune::AppHandle<State>) {
    let heard = app.clone();
    let feed = feed::start(move |update| heard.update(move |s, _| s.hear_week(update)));
    app.update(move |s, _| {
        if let Some(want) = s.week.told.clone() {
            feed.send(Ask::Show(Some(want))).ok();
        }
        s.week.feed = Some(feed);
    });
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::{Receiver, channel};

    use super::*;

    fn norman() -> Place {
        Place::new("Home", Point::from_lat_lon(35.18, -97.44))
    }

    /// The app with a place's week open, and what the feed is told.
    fn looking_at_home() -> (State, Receiver<Ask>, Want) {
        let mut s = State::new();
        s.units = Default::default();
        let (feed, asks) = channel();
        s.week.feed = Some(feed);
        s.open_week_of(&norman());
        (s, asks, Want { at: "35.1800,-97.4400".into(), celsius: false })
    }

    #[test]
    fn only_a_week_being_looked_at_is_asked_for() {
        let (mut s, asks, want) = looking_at_home();
        s.tend_week();
        assert_eq!(asks.try_iter().collect::<Vec<_>>(), [Ask::Show(Some(want.clone()))], "once is enough");
        s.units.temperature = Temperature::Celsius;
        s.tend_week();
        assert_eq!(asks.try_iter().collect::<Vec<_>>(), [Ask::Show(Some(Want { celsius: true, ..want }))], "its words have the temperature in them");
        s.close_week();
        assert_eq!(asks.try_iter().collect::<Vec<_>>(), [Ask::Show(None)]);
        s.pick_week();
        assert!(s.is_picking_week() && asks.try_iter().count() == 0, "there's nowhere to ask about yet");
        s.open_week_at(norman().at());
        assert!(!s.is_picking_week() && asks.try_iter().count() == 1);
    }

    #[test]
    fn one_that_lands_after_another_place_was_opened_is_not_taken_for_it() {
        let (mut s, _asks, want) = looking_at_home();
        s.open_week_at(example::city());
        s.hear_week(Update::Halves(want, Arc::new(example::forecast())));
        assert!(s.week.on.as_ref().unwrap().halves.is_none());
    }

    #[test]
    fn a_failed_update_keeps_the_last_forecast_and_never_calls_it_current() {
        let (mut s, _asks, want) = looking_at_home();
        let trouble = |s: &State| s.week.on.as_ref().unwrap().trouble;
        s.hear_week(Update::Offline(want.clone()));
        assert!(trouble(&s) == Some(Trouble::Offline) && s.is_week_settled());
        s.hear_week(Update::Halves(want.clone(), Arc::new(example::forecast())));
        assert_eq!(trouble(&s), Some(Trouble::Offline), "the hours are still to come");
        s.hear_week(Update::Hours(want.clone(), Arc::new(example::hours())));
        s.hear_week(Update::Current(want.clone()));
        assert_eq!(trouble(&s), None);
        s.hear_week(Update::Offline(want.clone()));
        let on = s.week.on.as_ref().unwrap();
        assert!(on.trouble == Some(Trouble::Offline) && on.halves.is_some() && on.hours.is_some());

        s.hear_week(Update::Nowhere(want, Nowhere::AtSea));
        let on = s.week.on.as_ref().unwrap();
        assert!(on.trouble == Some(Trouble::Nowhere(Nowhere::AtSea)) && on.halves.is_none(), "there's none to show");
    }

    #[test]
    fn a_forecast_from_yesterday_is_old_even_if_nothing_failed() {
        let mut on = On::new(Of::Spot, Some(example::city()));
        let now = example::now();
        assert!(!on.is_old(now), "there's none");
        on.halves = Some(Arc::new(example::forecast()));
        let made = on.halves.as_ref().unwrap().made;
        let after = |hours| made + jiff::SignedDuration::from_hours(hours);
        assert_eq!([now, after(23), after(24)].map(|now| on.is_old(now)), [false, false, true]);
    }

    #[test]
    fn opening_the_place_on_show_again_keeps_what_has_come_for_it() {
        let (mut s, _asks, want) = looking_at_home();
        s.hear_week(Update::Halves(want, Arc::new(example::forecast())));
        s.location.at = Some(norman().at());
        s.show_week_here();
        assert!(s.week.on.as_ref().is_some_and(|on| on.of == Of::Here && on.halves.is_some()), "it's the same spot by another name");
        s.close_week();
        s.open_week_of(&Place::new("Away", Point::from_lat_lon(40.0, -100.0)));
        assert!(s.week.on.as_ref().unwrap().halves.is_none());
    }

    #[test]
    fn a_week_here_waits_to_hear_where_that_is() {
        let mut s = State::new();
        let at = |s: &State| s.week.on.as_ref().unwrap().at;
        s.open_week_here();
        assert!(s.is_week_here() && at(&s).is_none() && s.is_week_settled());
        s.location.asking = true;
        let site = s.site.id;
        s.hear_location(Err("Couldn\u{2019}t find you"));
        assert!(s.is_week_here() && s.location.why.is_some() && s.notice().is_none(), "it says so where the week would be");
        s.open_week_here();
        s.location.asking = true;
        s.hear_location(Ok(norman().at()));
        assert!(at(&s) == Some(norman().at()) && s.location.why.is_none());
        assert!(s.moving.flight.is_none() && s.site.id == site, "the map needn't move for it");
    }

    #[test]
    fn its_button_always_starts_where_the_user_is() {
        let mut s = State::new();
        s.open_week_of(&norman());
        s.toggle_week();
        assert!(!s.is_open(Open::Week));
        s.toggle_week();
        assert!(s.is_week_here() && s.week.on.as_ref().unwrap().at.is_none(), "not where it was last looked at");
        s.location.at = Some(example::city());
        s.toggle_week();
        s.toggle_week();
        assert_eq!(s.week.on.as_ref().unwrap().at, Some(example::city()), "at once when that's known");
    }

    #[test]
    fn a_window_out_of_sight_asks_for_nothing() {
        let (mut s, asks, want) = looking_at_home();
        s.keep_up(false);
        s.count_hidden(crate::recovery::now_ms() + 10 * 60_000);
        assert_eq!(asks.try_iter().last(), Some(Ask::Show(None)));
        s.keep_up(true);
        assert_eq!(asks.try_iter().last(), Some(Ask::Show(Some(want))));
        assert!(s.week.on.is_some());
    }
}
