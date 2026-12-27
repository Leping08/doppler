//! Doppler on a system it isn't made for yet. It runs, but can't find the user or tell them of warnings.

use std::path::PathBuf;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use rune::{App, RenderTier};

use crate::State;
use crate::geo::Point;

/// What the user would call the machine.
pub const MACHINE: &str = "computer";
/// It has the controls for fingers, and keeps and fetches less.
pub const IS_PHONE: bool = false;
/// How much of the top bar the window's own buttons take.
pub const BUTTONS_W: f32 = 84.0;
/// The menu bar has every command, and quits the app.
pub const HAS_MENU_BAR: bool = true;

/// Why no alerts come, and how to have them.
pub const ALERTS_DENIED: &str = "Alerts are off. Notifications for Doppler are turned off in your settings.";
pub const OPEN_SETTINGS: &str = "Open settings";
pub const ALERT_SETTINGS: &str = "Allow notifications from Doppler in your settings";
pub const NO_ALERTS: &str = "Alerts are off. This system doesn\u{2019}t allow them.";
/// What alerts depend on besides the network.
pub const TO_HEAR: &str = "Doppler must be running, and your computer awake.";

/// Whether the app should open.
pub fn begin() -> bool {
    true
}

/// The size to open the window at.
pub fn that_fits(size: (f32, f32)) -> (f32, f32) {
    size
}

pub fn run(app: App<State>) {
    app.run();
}

/// How long the computer has been awake, counted from the first time it's asked.
pub fn awake() -> Duration {
    static START: LazyLock<Instant> = LazyLock::new(Instant::now);
    START.elapsed()
}

/// Hears what the window is drawn with, on a system whose graphics cards can't be counted on.
pub fn hear_drawing(_: Option<RenderTier>) {}

/// Says how the watch over the saved places goes, on a system with somewhere to say it.
pub fn show_watch(_: &'static str) {}

/// Keeps the system from slowing the app down while its window is hidden, which would hold up warnings.
pub fn stay_prompt() {}

/// Has Rune use the shaders that came compiled, on a system that's slow to compile them.
pub fn ready_shaders() {}

/// Writes a line in the log, on a system where the app keeps one.
pub fn note(_: &str) {}

/// Whether the system looks dark, for the first frame. The windows say from then on.
pub fn system_dark() -> bool {
    true
}

/// The folder all of the user's own files are somewhere in, if it's known.
pub fn users_files() -> Option<PathBuf> {
    None
}

pub struct Locator(Box<dyn Fn(Result<Point, &'static str>)>);

impl Locator {
    pub fn new(hear: impl Fn(Result<Point, &'static str>) + 'static) -> Self {
        Self(Box::new(hear))
    }

    pub fn request(&self) {
        (self.0)(Err("Doppler can\u{2019}t find your location here. Save a place instead"));
    }

    pub fn request_if_allowed(&self) {
        self.request();
    }
}
