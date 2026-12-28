//! Doppler on an Android phone. What only Java can ask of Android is in `android/src`.

#[path = "android/widgets.rs"]
mod widgets;

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant};

use rune::{App, RenderTier};

use crate::State;
use crate::geo::Point;
use crate::location::UNASKED;

/// What the user would call the machine.
pub const MACHINE: &str = "phone";
/// It has the controls for fingers, and keeps and fetches less.
pub const IS_PHONE: bool = true;
/// How much of the top bar the window's own buttons take.
pub const BUTTONS_W: f32 = 0.0;
/// The menu bar has every command, and quits the app.
pub const HAS_MENU_BAR: bool = false;

/// Why no alerts come, and how to have them.
pub const ALERTS_DENIED: &str = "Alerts are off. Notifications for Doppler are turned off in your phone\u{2019}s Settings.";
pub const OPEN_SETTINGS: &str = "Open Settings";
pub const ALERT_SETTINGS: &str = "Open Settings \u{203a} Apps \u{203a} Doppler \u{203a} Notifications";
pub const NO_ALERTS: &str = "Alerts are off. Your phone didn\u{2019}t say why.";
/// What alerts depend on besides the network.
pub const TO_HEAR: &str = "Doppler must be open on your screen. Do Not Disturb can silence them.";

/// Whether the app should open.
pub fn begin() -> bool {
    true
}

/// The size to open the window at. A phone's is its screen's.
pub fn that_fits(size: (f32, f32)) -> (f32, f32) {
    size
}

pub fn run(app: App<State>) {
    app.run();
}

/// How long the phone has been awake, counted from the first time it's asked.
pub fn awake() -> Duration {
    // It stands still while a phone sleeps.
    static START: LazyLock<Instant> = LazyLock::new(Instant::now);
    START.elapsed()
}

/// Hears what the window is drawn with, on a system whose graphics cards can't be counted on.
pub fn hear_drawing(_: Option<RenderTier>) {}

/// Says how the watch over the saved places goes. With the app closed there's no watch.
pub fn show_watch(_: &'static str) {}

/// Doppler rests when it isn't on the screen, and Android may stop it. The places' sheet says that no alerts come then.
pub fn stay_prompt() {}

/// Has Rune use the shaders that came compiled, on a system that's slow to compile them.
pub fn ready_shaders() {}

/// Writes a line in the phone's own log.
pub fn note(line: &str) {
    eprintln!("{line}");
}

/// Whether the system looks dark, for the first frame. The windows say from then on.
pub fn system_dark() -> bool {
    true
}

/// The folder all of the user's own files are somewhere in, if it's known.
pub fn users_files() -> Option<PathBuf> {
    None
}

// ---- where the user is

type Hear = Arc<dyn Fn(Result<Point, &'static str>) + Send + Sync>;

/// `Where.kt` waits here for someone to ask, and answers through [`Java_dev_doppler_Where_heard`].
struct Desk {
    /// Each says whether Android may ask the user first.
    ask: Mutex<Option<Sender<bool>>>,
    asked: Mutex<Receiver<bool>>,
    hear: Mutex<Option<Hear>>,
}

static DESK: LazyLock<Desk> = LazyLock::new(|| {
    let (ask, asked) = mpsc::channel();
    Desk { ask: Mutex::new(Some(ask)), asked: Mutex::new(asked), hear: Mutex::new(None) }
});

/// Asks for the phone's location, only when the user wants it. The first time, Android asks the user.
pub struct Locator;

impl Locator {
    pub fn new(hear: impl Fn(Result<Point, &'static str>) + Send + Sync + 'static) -> Self {
        *DESK.hear.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(hear));
        Self
    }

    pub fn request(&self) {
        send(true);
    }

    /// Asks once, and never the user.
    pub fn request_if_allowed(&self) {
        send(false);
    }
}

fn send(may_ask_the_user: bool) {
    if let Some(ask) = &*DESK.ask.lock().unwrap_or_else(PoisonError::into_inner) {
        ask.send(may_ask_the_user).ok();
    }
}

/// Takes what Android knows only by number: the white shape an alert shows at the top of the screen.
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_doppler_Where_begin(_env: *mut std::ffi::c_void, _this: *mut std::ffi::c_void, alert_icon: i32) {
    rune_notify::android::set_small_icon(alert_icon);
}

/// Waits until the location is wanted, and says whether the user may be asked first. Its caller is a thread that does nothing else.
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_doppler_Where_waitForAsk(_env: *mut std::ffi::c_void, _this: *mut std::ffi::c_void) -> u8 {
    DESK.asked.lock().unwrap_or_else(PoisonError::into_inner).recv().unwrap_or(false).into()
}

/// Takes the answer: a place, or why there's none. The numbers are the same in `Where.kt`.
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_doppler_Where_heard(_env: *mut std::ffi::c_void, _this: *mut std::ffi::c_void, answer: i32, lat: f64, lon: f64) {
    let hear = DESK.hear.lock().unwrap_or_else(PoisonError::into_inner).clone();
    if let Some(hear) = hear {
        hear(understood(answer, lat, lon));
    }
}

fn understood(answer: i32, lat: f64, lon: f64) -> Result<Point, &'static str> {
    match answer {
        0 if lat.is_finite() && lon.is_finite() => Ok(Point::from_lat_lon(lat, lon)),
        1 => Err("Allow location in Settings \u{203a} Apps \u{203a} Doppler \u{203a} Permissions"),
        2 => Err("Location is turned off in your phone\u{2019}s Settings"),
        4 => Err(UNASKED),
        _ => Err("Couldn\u{2019}t find your location. Try again outside or near a window"),
    }
}
