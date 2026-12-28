//! Doppler on Windows: one running copy, an icon by the clock, and a log in case of trouble.

#[path = "windows/trouble.rs"]
mod trouble;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Once, PoisonError};
use std::time::Duration;

use rune::{App, AppHandle, CloseResponse, RenderTier, Tray, TrayError, TrayEvent, TrayIcon, TrayItem, TraySpec, Tx};
use rune_gpu::BuiltinDxbcEntry;
use rune_notify::Identity;
use windows::Devices::Geolocation::{GeolocationAccessStatus, Geolocator};
use windows::Security::Authorization::AppCapabilityAccess::{AppCapability, AppCapabilityAccessStatus};
use windows::Win32::Foundation::{E_ACCESSDENIED, RECT};
use windows::Win32::System::WindowsProgramming::QueryUnbiasedInterruptTime;
use windows::Win32::UI::HiDpi::GetDpiForSystem;
use windows::Win32::UI::WindowsAndMessaging::{SPI_GETWORKAREA, SystemParametersInfoW};
use windows::core::h;
use windows_registry::CURRENT_USER;

use super::compiled;
use crate::geo::Point;
use crate::location::UNASKED;
use crate::{State, notify, threads};

/// What the user would call the machine.
pub const MACHINE: &str = "PC";
/// It has the controls for fingers, and keeps and fetches less.
pub const IS_PHONE: bool = false;
/// How much of the top bar the window's own buttons take.
pub const BUTTONS_W: f32 = 138.0;
/// There's none in a window like ours, so everything is in the window's own menus.
pub const HAS_MENU_BAR: bool = false;

/// Why no alerts come, and how to have them.
pub const ALERTS_DENIED: &str = "Alerts are off. Notifications for Doppler, or all of them, are turned off in Windows Settings.";
pub const OPEN_SETTINGS: &str = "Open Windows Settings";
pub const ALERT_SETTINGS: &str = "Open Windows Settings \u{203a} System \u{203a} Notifications \u{203a} Doppler";
pub const NO_ALERTS: &str = "Alerts are off. Windows won\u{2019}t take notifications from Doppler.";
/// What alerts depend on besides the network.
pub const TO_HEAR: &str = "Doppler must be running, and your PC awake. You can close the window: Doppler stays by the clock and goes on watching these places. Do not disturb can silence alerts.";

/// The same as the Mac app's.
const ID: &str = "dev.doppler.Doppler";
/// Clicks on notifications come back as links that start with this.
const SCHEME: &str = "dev-doppler";
/// The app's icon without the empty edge Mac icons have.
const ICON: &[u8] = include_bytes!("../../assets/windows/icon.png");
/// As `assets/windows/doppler.rc` numbers it in the exe.
const ICON_RESOURCE: u16 = 1;

/// There's an icon by the clock, so the app can be found again without its window.
static BY_THE_CLOCK: AtomicBool = AtomicBool::new(false);
/// That icon, while the app runs, and what it says when pointed at.
static ICON_BY_THE_CLOCK: Mutex<(Option<Tray>, &str)> = Mutex::new((None, "Doppler"));

/// Whether the app should open. If it's already running, that one comes forward instead.
pub fn begin() -> bool {
    rune::url_schemes([SCHEME]);
    if !rune::single_instance(ID) {
        return false;
    }
    trouble::begin();
    rune::set_app_icon_resource(ICON_RESOURCE);
    let mut identity = Identity::new(ID, "Doppler").activation(SCHEME);
    if let Some(icon) = icon_file() {
        identity = identity.icon(icon);
    }
    if let Err(error) = rune_notify::register(&identity) {
        trouble::write(&format!("Windows won't take notifications: {error}"));
    }
    true
}

/// Windows shows a notification's icon from a file. The app's own folder may be moved or thrown away.
fn icon_file() -> Option<PathBuf> {
    let folder = rune::dirs::AppDirs::new("doppler")?.cache().to_path_buf();
    let file = folder.join("icon.png");
    std::fs::create_dir_all(folder).ok()?;
    std::fs::write(&file, ICON).ok()?;
    Some(file)
}

/// The size to open the window at. Windows would let it reach under the taskbar and off a small or much enlarged
/// screen, along with the controls at its bottom.
pub fn that_fits((w, h): (f32, f32)) -> (f32, f32) {
    let mut free = RECT::default();
    // SAFETY: this call writes one `RECT`, which `free` is.
    let (found, dpi) = unsafe { (SystemParametersInfoW(SPI_GETWORKAREA, 0, Some((&raw mut free).cast()), Default::default()), GetDpiForSystem()) };
    if found.is_err() || dpi == 0 {
        return (w, h);
    }
    let points = |from: i32, to: i32| (to - from) as f32 * 96.0 / dpi as f32;
    (w.min(points(free.left, free.right)), h.min(points(free.top, free.bottom)))
}

pub fn run(app: App<State>) {
    if rune::is_headless() {
        return app.run();
    }
    let app = app.centered().on_close_request(close).on_open_url(open_link);
    trouble::watch(app.handle());
    match tray(app.handle()) {
        Ok(tray) => by_the_clock().0 = Some(tray),
        Err(error) => trouble::write(&format!("No icon by the clock: {error}")),
    }
    // Quitting ends the process there and then, so only a failed start comes back here.
    rune::fast_exit(|| trouble::write("Quit"));
    if let Err(error) = app.try_run() {
        trouble::write(&format!("Couldn't start: {error}"));
        trouble::tell("Doppler couldn\u{2019}t start");
    }
    // Left there, the icon would stay until pointed at.
    let tray = by_the_clock().0.take();
    drop(tray);
}

fn by_the_clock() -> MutexGuard<'static, (Option<Tray>, &'static str)> {
    ICON_BY_THE_CLOCK.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Hears what the window is drawn with. Rune can draw the controls without a graphics card, but not the map.
pub fn hear_drawing(with: Option<RenderTier>) {
    trouble::WITHOUT_CARD.store(with == Some(RenderTier::SoftwareCpu), Ordering::Relaxed);
}

/// Has the icon by the clock say how the watch over the saved places goes. It may be all there is to see of the app.
pub fn show_watch(words: &'static str) {
    let mut icon = by_the_clock();
    let (Some(tray), said) = &mut *icon else { return };
    if *said != words {
        tray.set_tooltip(words);
        *said = words;
    }
}

fn tray(app: AppHandle<State>) -> Result<Tray, TrayError> {
    let mut icon = TrayIcon::from_png_resized(ICON, 16)?;
    // The sizes it's drawn at when the screen is scaled up.
    for size in [20, 24, 32, 48] {
        icon = icon.with_representation(TrayIcon::from_png_resized(ICON, size)?);
    }
    let menu = vec![
        TrayItem::action("open", "Open Doppler"),
        TrayItem::action("log", "Show the log file"),
        TrayItem::Separator,
        TrayItem::action("quit", "Quit Doppler"),
    ];
    let tray = Tray::new(TraySpec::new(ID, "Doppler", icon).tooltip("Doppler").menu(menu), move |event| match event {
        TrayEvent::Activate { .. } => app.open(),
        TrayEvent::Menu(id) => match id.as_str() {
            "open" => app.open(),
            "log" => trouble::show(),
            _ => app.quit(),
        },
        TrayEvent::HostChanged(shown) => BY_THE_CLOCK.store(shown, Ordering::Relaxed),
        _ => {}
    })?;
    if tray.host_shown() != Some(false) {
        BY_THE_CLOCK.store(true, Ordering::Relaxed);
    }
    Ok(tray)
}

/// Closing the window leaves the app watching the saved places. With none to watch, or no way back to it, it quits.
fn close(s: &mut State, tx: &mut Tx) -> CloseResponse {
    if !s.is_watching() || !BY_THE_CLOCK.load(Ordering::Relaxed) {
        tx.quit();
    }
    CloseResponse::Close
}

/// Opens the warning behind a clicked notification.
fn open_link(s: &mut State, link: &str, _: &mut Tx) {
    let Some(key) = rune_notify::click_from_url(link).as_ref().and_then(notify::about) else { return };
    if let Some(app) = &s.app {
        app.open();
    }
    s.open_alert(key);
}

/// How long the PC has been awake since it started. `Instant` goes on counting while it sleeps.
pub fn awake() -> Duration {
    let mut tenths_of_us = 0;
    // SAFETY: it writes the one number it's given, and fails only without one.
    _ = unsafe { QueryUnbiasedInterruptTime(&mut tenths_of_us) };
    Duration::from_nanos(tenths_of_us * 100)
}

/// Windows leaves an app without a window running at its usual pace.
pub fn stay_prompt() {}

/// Writes a line in the log. Never of where the user is, since they may send it to someone.
pub fn note(line: &str) {
    trouble::write(line);
}

/// Starts a compiled shader at a multiple of 16, as those from Windows' own compiler do. Bytes in an exe can start anywhere.
#[repr(align(16))]
struct Aligned<T>(T);

// `COMPILED`: every file in `assets/windows/shaders` that was compiled, by name. `build.rs` lists them.
include!(concat!(env!("OUT_DIR"), "/shaders.rs"));

/// Has Rune use the shaders that came compiled. Windows compiles the rest as they're first used, which can take many seconds.
pub fn ready_shaders() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let (fit, missing) = compiled::fitting(include_str!("../../assets/windows/shaders/shaders.json"), COMPILED);
        note(&format!("{} shaders came compiled", fit.len()));
        if !missing.is_empty() {
            note(&format!("Windows has to compile {}, since what came is missing or out of date: {}", missing.len(), missing.join(", ")));
        }
        for (key, shader) in fit {
            // Rune keeps them for as long as the app runs.
            let entry = BuiltinDxbcEntry { key: key.leak(), byte_offset: 0, byte_len: shader.len() as u32 };
            rune_gpu::register_builtin_dxbc_library(shader, Box::leak(Box::new([entry])));
        }
    });
}

/// Whether Windows has apps look dark, for the first frame. The windows say from then on.
pub fn system_dark() -> bool {
    let light = CURRENT_USER.open(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize").and_then(|key| key.get_u32("AppsUseLightTheme"));
    light.is_ok_and(|light| light == 0)
}

/// The folder all of the user's own files are somewhere in. Nobody runs the app without a window here, so
/// there's nothing to keep away from them.
pub fn users_files() -> Option<PathBuf> {
    None
}

const DENIED: &str = "Turn on location in Windows Settings \u{203a} Privacy & security \u{203a} Location, or save a place instead";
const UNKNOWN: &str = "Windows couldn\u{2019}t find your location. Go to \u{203a} Save a place works without it";
const VAGUE: &str = "Windows knows only roughly where this PC is. Go to \u{203a} Save a place works without it";

type Hear = Arc<dyn Fn(Result<Point, &'static str>) + Send + Sync>;

pub struct Locator(Hear);

impl Locator {
    pub fn new(hear: impl Fn(Result<Point, &'static str>) + Send + Sync + 'static) -> Self {
        Self(Arc::new(hear))
    }

    /// Asks once. Windows may ask the user first.
    pub fn request(&self) {
        let hear = self.0.clone();
        threads::start("location", move || hear(find()));
    }

    /// Asks once, and never the user.
    pub fn request_if_allowed(&self) {
        let hear = self.0.clone();
        threads::start("location", move || hear(allowed().and_then(|()| find())));
    }
}

/// Whether Windows says where the PC is without asking the user first. One too old to tell counts as having yet to ask.
fn allowed() -> Result<(), &'static str> {
    match AppCapability::Create(h!("location")).and_then(|location| location.CheckAccess()) {
        Ok(AppCapabilityAccessStatus::Allowed) => Ok(()),
        Ok(AppCapabilityAccessStatus::DeniedByUser | AppCapabilityAccessStatus::DeniedBySystem) => Err(DENIED),
        _ => Err(UNASKED),
    }
}

fn find() -> Result<Point, &'static str> {
    let denied = |error: windows::core::Error| if error.code() == E_ACCESSDENIED { DENIED } else { UNKNOWN };
    // If it can't be asked, looking still tells whether it's allowed.
    if Geolocator::RequestAccessAsync().and_then(|asked| asked.join()) == Ok(GeolocationAccessStatus::Denied) {
        return Err(DENIED);
    }
    let (at_most_old, patience) = (Duration::from_secs(600), Duration::from_secs(20));
    let found = Geolocator::new()
        .and_then(|geolocator| geolocator.GetGeopositionAsyncWithAgeAndTimeout(at_most_old.into(), patience.into())?.join())
        .map_err(denied)?;
    let coordinate = found.Coordinate().map_err(denied)?;
    // Without Wi-Fi it goes by the internet address, which can be a city or two away, and that's no place to watch for warnings.
    const NEAR_ENOUGH_M: f64 = 10_000.0;
    if coordinate.Accuracy().map_err(denied)? > NEAR_ENOUGH_M {
        return Err(VAGUE);
    }
    let at = coordinate.Point().and_then(|point| point.Position()).map_err(denied)?;
    Ok(Point::from_lat_lon(at.Latitude, at.Longitude))
}
