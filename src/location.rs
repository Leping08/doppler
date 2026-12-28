//! Where the user is, which the system is asked only when they want to go there or see its week.

use crate::geo::{self, Camera, Point};
use crate::places::Place;
use crate::platform::Locator;
use crate::recovery::now_ms;
use crate::{State, zones};

/// Why it isn't known while the user has yet to say whether Doppler may look.
pub const UNASKED: &str = "Doppler doesn\u{2019}t know where you are.";

/// What the user wants their location for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Wants {
    #[default]
    Map,
    /// Only to see its week, which the map needn't move for.
    Week,
}

/// Where the user is, once they've asked to go there.
#[derive(Default)]
pub struct Location {
    pub at: Option<Point>,
    /// The zones it lies in, once they've been looked up.
    zones: Vec<String>,
    /// The Weather Service says it doesn't cover it.
    outside: bool,
    /// When it was found, in Unix milliseconds.
    found_ms: i64,
    /// The system has been asked, and hasn't answered.
    pub asking: bool,
    /// What it was asked for.
    wants: Wants,
    /// It was asked to answer only if it may without asking the user.
    quietly: bool,
    /// Why it couldn't be found the last time.
    pub why: Option<&'static str>,
    pub locator: Option<Locator>,
}

impl Location {
    /// It as a place to watch for alerts, if it's known.
    pub fn place(&self) -> Option<Place> {
        self.at.map(|at| Place { zones: self.zones.clone(), outside: self.outside, ..Place::new("Your location", at) })
    }

    /// Takes the zones found for some coordinates, if it's still there.
    pub fn hear_zones(&mut self, at: &str, found: &[String]) {
        if self.at.is_some_and(|here| zones::coordinates(here) == at) {
            zones::take(&mut self.zones, &mut self.outside, found);
        }
    }
}

impl State {
    /// Goes to where the user was last found, if they have been, and asks again: they may have moved.
    pub fn locate(&mut self) {
        if self.location.at.is_some() {
            self.go_here();
        }
        self.find_here(Wants::Map);
    }

    /// Asks the system where the user is. The first time, it asks them whether it may say.
    pub fn find_here(&mut self, wants: Wants) {
        // Someone who still waits to go there hasn't changed their mind by looking at its week.
        if !self.location.asking || wants == Wants::Map {
            self.location.wants = wants;
        }
        self.location.quietly = false;
        if let Some(locator) = &self.location.locator {
            self.location.asking = true;
            locator.request();
        }
    }

    /// The same for a week, only if they've already said that it may.
    pub fn find_here_quietly(&mut self) {
        if self.location.asking {
            return;
        }
        if let Some(locator) = &self.location.locator {
            (self.location.asking, self.location.wants, self.location.quietly) = (true, Wants::Week, true);
            locator.request_if_allowed();
        }
    }

    pub fn hear_location(&mut self, found: Result<Point, &'static str>) {
        // The user pressed something that may ask them since, and that has yet to be answered.
        let is_late = found == Err(UNASKED) && !self.location.quietly;
        if is_late || !std::mem::take(&mut self.location.asking) {
            return;
        }
        // The week says for itself what came of it.
        let for_map = std::mem::take(&mut self.location.wants) == Wants::Map;
        self.location.why = found.err();
        match found {
            Ok(here) => self.move_here(here, for_map),
            Err(why) if for_map => self.say(why),
            Err(_) => {}
        }
        self.hear_week_here();
    }

    /// Takes where the user is now, and goes there if it's `for_map`, unless they've hardly moved.
    fn move_here(&mut self, here: Point, for_map: bool) {
        const MOVED_M: f64 = 1000.0;
        self.location.found_ms = now_ms();
        let has_moved = self.location.at.is_none_or(|was| geo::distance_bearing(was, here).0 > MOVED_M);
        if !has_moved {
            return;
        }
        (self.location.at, self.location.zones, self.location.outside) = (Some(here), Vec::new(), false);
        self.find_zones();
        if for_map {
            self.go_here();
        }
    }

    /// Drops a location found a while before the Mac slept: a laptop may have travelled since.
    pub fn doubt_here(&mut self, now_ms: i64) {
        const KEEP_MS: i64 = 3600 * 1000;
        if now_ms - self.location.found_ms > KEEP_MS {
            self.location.at = None;
            if self.is_week_here() {
                self.show_week_here();
            }
        }
    }

    fn go_here(&mut self) {
        let Some(here) = self.location.at else { return };
        let site = self.radar_over(here);
        if geo::distance_bearing(site.at, here).0 > geo::RANGE_M {
            self.say("No radar here covers your location");
            return;
        }
        (self.picker, self.selected) = (None, None);
        self.follow(site);
        self.fly(Camera::around(here, 90_000.0, self.size));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_location_wanted_for_its_week_leaves_the_map_alone_even_once_the_week_is_closed() {
        let mut s = State::new();
        s.size = [1280.0, 820.0];
        let (site, seattle) = (s.site.id, Point::from_lat_lon(47.6, -122.3));
        let answer = |s: &mut State, wants: Wants, found| {
            (s.location.at, s.location.asking, s.location.wants, s.notice) = (None, true, wants, None);
            s.hear_location(found);
        };
        answer(&mut s, Wants::Week, Ok(seattle));
        assert!(s.site.id == site && s.location.at == Some(seattle));
        answer(&mut s, Wants::Week, Err("No"));
        assert!(s.notice.is_none() && s.location.why == Some("No"));
        answer(&mut s, Wants::Map, Ok(seattle));
        assert_ne!(s.site.id, site);
        answer(&mut s, Wants::Map, Err("No"));
        assert!(s.notice.is_some());
        answer(&mut s, Wants::Map, Err(UNASKED));
        assert!(s.location.asking, "the user is still being asked");
    }

    #[test]
    fn a_new_location_replaces_the_old_one_and_an_old_one_is_dropped_after_sleep() {
        let mut s = State::new();
        s.size = [1280.0, 820.0];
        let (norman, tulsa) = (Point::from_lat_lon(35.22, -97.44), Point::from_lat_lon(36.15, -95.99));
        for at in [norman, tulsa] {
            s.location.asking = true;
            s.hear_location(Ok(at));
            assert_eq!(s.location.at, Some(at));
        }
        let found = s.location.found_ms;
        s.doubt_here(found + 60_000);
        assert!(s.location.at.is_some());
        s.doubt_here(found + 2 * 3600 * 1000);
        assert!(s.location.at.is_none());
    }
}
