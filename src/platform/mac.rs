//! Doppler on a Mac.

use std::path::PathBuf;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use objc2::rc::Retained;
use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{AnyThread, DefinedClass, define_class, msg_send};
use objc2_core_location::{CLAuthorizationStatus, CLLocation, CLLocationManager, CLLocationManagerDelegate};
use objc2_foundation::{NSActivityOptions, NSArray, NSError, NSHomeDirectoryForUser, NSProcessInfo, NSUserDefaults, NSUserName, ns_string};
use rune::{App, RenderTier};

use crate::State;
use crate::geo::Point;
use crate::location::UNASKED;

/// What the user would call the machine.
pub const MACHINE: &str = "Mac";
/// It has the controls for fingers, and keeps and fetches less.
pub const IS_PHONE: bool = false;
/// How much of the top bar the window's own buttons take.
pub const BUTTONS_W: f32 = 84.0;
/// The menu bar has every command, and quits the app.
pub const HAS_MENU_BAR: bool = true;

/// Why no alerts come, and how to have them.
pub const ALERTS_DENIED: &str = "Alerts are off. Notifications for Doppler are turned off in System Settings.";
pub const OPEN_SETTINGS: &str = "Open System Settings";
pub const ALERT_SETTINGS: &str = "Open System Settings \u{203a} Notifications \u{203a} Doppler";
pub const NO_ALERTS: &str = "Alerts are off. macOS allows them only from the bundled Doppler app.";
/// What alerts depend on besides the network.
pub const TO_HEAR: &str = "Doppler must be running, though you can close its window, and your Mac awake. A Focus can silence them.";

/// Whether the app should open. A Mac never opens a second one.
pub fn begin() -> bool {
    true
}

/// The size to open the window at. macOS keeps it on the screen by itself.
pub fn that_fits(size: (f32, f32)) -> (f32, f32) {
    size
}

pub fn run(app: App<State>) {
    app.run();
}

/// How long the Mac has been awake, counted from the first time it's asked.
pub fn awake() -> Duration {
    // It stands still while a Mac sleeps.
    static START: LazyLock<Instant> = LazyLock::new(Instant::now);
    START.elapsed()
}

/// Hears what the window is drawn with, on a system whose graphics cards can't be counted on.
pub fn hear_drawing(_: Option<RenderTier>) {}

/// Says how the watch over the saved places goes. A Mac has nowhere to say it with the window closed.
pub fn show_watch(_: &'static str) {}

/// Keeps macOS from slowing the app down while its window is hidden, which would hold up warnings.
/// The Mac itself can still sleep.
pub fn stay_prompt() {
    let why = ns_string!("Checking for weather warnings");
    let activity = NSProcessInfo::processInfo().beginActivityWithOptions_reason(NSActivityOptions::UserInitiatedAllowingIdleSystemSleep, why);
    // Lasts until the app quits.
    std::mem::forget(activity);
}

/// Has Rune use the shaders that came compiled, on a system that's slow to compile them.
pub fn ready_shaders() {}

/// Writes a line in the log, on a system where the app keeps one. A Mac shows what's printed in Console.
pub fn note(_: &str) {}

/// Whether macOS looks dark, for the first frame. The windows say from then on.
pub fn system_dark() -> bool {
    NSUserDefaults::standardUserDefaults().stringForKey(ns_string!("AppleInterfaceStyle")).is_some_and(|style| style.to_string() == "Dark")
}

/// The folder all of the user's own files are somewhere in, whatever `HOME` says.
pub fn users_files() -> Option<PathBuf> {
    Some(PathBuf::from(NSHomeDirectoryForUser(Some(&NSUserName()))?.to_string()).join("Library"))
}

const DENIED: &str = "Turn on location for Doppler in System Settings \u{203a} Privacy & Security";
const UNKNOWN: &str = "Your Mac couldn\u{2019}t find its location";

type Hear = Box<dyn Fn(Result<Point, &'static str>)>;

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

    /// Asks once, and never the user.
    pub fn request_if_allowed(&self) {
        match unsafe { self.manager.authorizationStatus() } {
            CLAuthorizationStatus::NotDetermined => (self.delegate.ivars())(Err(UNASKED)),
            _ => self.request(),
        }
    }
}
