//! Asks macOS where the user is, only when they want to go there.

use crate::geo::{self, Camera, Point};
use crate::places::Place;
use crate::recovery::now_ms;
use crate::{State, zones};

type Hear = Box<dyn Fn(Result<Point, &'static str>)>;

pub use platform::Locator;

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
    /// macOS has been asked, and hasn't answered.
    pub asking: bool,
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
            (self.zones, self.outside) = (found.to_vec(), found.is_empty());
        }
    }
}

impl State {
    /// Goes to where the user was last found, if they have been, and asks again: they may have moved.
    pub fn locate(&mut self) {
        if self.location.at.is_some() {
            self.go_here();
        }
        if let Some(locator) = &self.location.locator {
            self.location.asking = true;
            locator.request();
        }
    }

    pub fn hear_location(&mut self, found: Result<Point, &'static str>) {
        if !std::mem::take(&mut self.location.asking) {
            return;
        }
        match found {
            Ok(here) => {
                const MOVED_M: f64 = 1000.0;
                self.location.found_ms = now_ms();
                if self.location.at.is_none_or(|was| geo::distance_bearing(was, here).0 > MOVED_M) {
                    (self.location.at, self.location.zones, self.location.outside) = (Some(here), Vec::new(), false);
                    self.find_zones();
                    self.go_here();
                }
            }
            Err(why) => self.say(why),
        }
    }

    /// Drops a location found a while before the Mac slept: a laptop may have travelled since.
    pub fn doubt_here(&mut self, now_ms: i64) {
        const KEEP_MS: i64 = 3600 * 1000;
        if now_ms - self.location.found_ms > KEEP_MS {
            self.location.at = None;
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

#[cfg(target_os = "macos")]
mod platform {
    use objc2::rc::Retained;
    use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
    use objc2::{AnyThread, DefinedClass, define_class, msg_send};
    use objc2_core_location::{CLAuthorizationStatus, CLLocation, CLLocationManager, CLLocationManagerDelegate};
    use objc2_foundation::{NSArray, NSError};

    use super::Hear;
    use crate::geo::Point;

    const DENIED: &str = "Turn on location for Doppler in System Settings \u{203a} Privacy & Security";
    const UNKNOWN: &str = "Your Mac couldn\u{2019}t find its location";

    define_class!(
        // SAFETY: NSObject has no subclassing requirements, and `Delegate` has no `Drop`.
        #[unsafe(super(NSObject))]
        #[ivars = Hear]
        struct Delegate;

        unsafe impl NSObjectProtocol for Delegate {}

        unsafe impl CLLocationManagerDelegate for Delegate {
            #[unsafe(method(locationManager:didUpdateLocations:))]
            fn updated(&self, _manager: &CLLocationManager, locations: &NSArray<CLLocation>) {
                if let Some(location) = locations.lastObject() {
                    let at = unsafe { location.coordinate() };
                    (self.ivars())(Ok(Point::from_lat_lon(at.latitude, at.longitude)));
                }
            }

            #[unsafe(method(locationManager:didFailWithError:))]
            fn failed(&self, manager: &CLLocationManager, _error: &NSError) {
                let denied = unsafe { manager.authorizationStatus() } == CLAuthorizationStatus::Denied;
                (self.ivars())(Err(if denied { DENIED } else { UNKNOWN }));
            }

            #[unsafe(method(locationManagerDidChangeAuthorization:))]
            fn authorized(&self, manager: &CLLocationManager) {
                // It also reports once when the manager is made, before anything was asked.
                if unsafe { manager.authorizationStatus() } != CLAuthorizationStatus::NotDetermined {
                    self.ask(manager);
                }
            }
        }
    );

    impl Delegate {
        fn ask(&self, manager: &CLLocationManager) {
            match unsafe { manager.authorizationStatus() } {
                CLAuthorizationStatus::NotDetermined => unsafe { manager.requestWhenInUseAuthorization() },
                CLAuthorizationStatus::Denied | CLAuthorizationStatus::Restricted => (self.ivars())(Err(DENIED)),
                _ => unsafe { manager.requestLocation() },
            }
        }
    }

    pub struct Locator {
        manager: Retained<CLLocationManager>,
        delegate: Retained<Delegate>,
    }

    impl Locator {
        /// Call on the main thread, whose run loop delivers the answers to `hear`.
        pub fn new(hear: impl Fn(Result<Point, &'static str>) + 'static) -> Self {
            let delegate = Delegate::alloc().set_ivars(Box::new(hear));
            let delegate: Retained<Delegate> = unsafe { msg_send![super(delegate), init] };
            let manager = unsafe { CLLocationManager::new() };
            // The manager holds its delegate weakly, so `Locator` keeps both.
            unsafe { manager.setDelegate(Some(ProtocolObject::from_ref(&*delegate))) };
            Self { manager, delegate }
        }

        /// Asks once, after asking permission the first time.
        pub fn request(&self) {
            self.delegate.ask(&self.manager);
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod platform {
    use super::Hear;
    use crate::geo::Point;

    pub struct Locator(Hear);

    impl Locator {
        pub fn new(hear: impl Fn(Result<Point, &'static str>) + 'static) -> Self {
            Self(Box::new(hear))
        }

        pub fn request(&self) {
            (self.0)(Err("Doppler can find your location only on a Mac"));
        }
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
