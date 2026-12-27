//! Where the user is, which the system is asked only when they want to go there or see its week.

use crate::geo::{self, Camera, Point};
use crate::places::Place;
use crate::platform::Locator;
use crate::recovery::now_ms;
use crate::{State, zones};

/// Why it isn't known while the user has yet to say whether Doppler may look.
pub const UNASKED: &str = "Doppler doesn\u{2019}t know where you are.";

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
    /// It was asked without the user pressing anything for it, so the answer mustn't move the map or say anything over it.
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
        self.find_here();
    }

    /// Asks the system where the user is. The first time, it asks them whether it may say.
    pub fn find_here(&mut self) {
        self.location.quietly = false;
        if let Some(locator) = &self.location.locator {
            self.location.asking = true;
            locator.request();
        }
    }

    /// The same, only if they've already said that it may.
    pub fn find_here_quietly(&mut self) {
        if self.location.asking {
            return;
        }
        if let Some(locator) = &self.location.locator {
            (self.location.asking, self.location.quietly) = (true, true);
            locator.request_if_allowed();
        }
    }

    pub fn hear_location(&mut self, found: Result<Point, &'static str>) {
        if !std::mem::take(&mut self.location.asking) {
            return;
        }
        // The week says it in its own place, and the map needn't move for it.
        let keep_still = std::mem::take(&mut self.location.quietly) || self.is_week_here();
        self.location.why = found.err();
        match found {
            Ok(here) => {
                const MOVED_M: f64 = 1000.0;
                self.location.found_ms = now_ms();
                if self.location.at.is_none_or(|was| geo::distance_bearing(was, here).0 > MOVED_M) {
                    (self.location.at, self.location.zones, self.location.outside) = (Some(here), Vec::new(), false);
                    self.find_zones();
                    if !keep_still {
                        self.go_here();
                    }
                }
            }
            Err(why) if !keep_still => self.say(why),
            Err(_) => {}
        }
        self.hear_week_here();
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
