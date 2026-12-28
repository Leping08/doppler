//! Keeps a plain log beside the app, and says on screen when Doppler can't start, draw or go on.
//! Without a console, an app that fails on Windows otherwise only vanishes.
//!
//! The log never has the user's location or places in it, so that they can send it to anyone. That's
//! why what the feeds print doesn't go there.

use std::backtrace::Backtrace;
use std::fs::OpenOptions;
use std::io::Write;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use rune::{AppHandle, DiagnosticCode, DiagnosticSeverity, MessageButton, MessageDialog};
use windows::Win32::Foundation::HMODULE;
use windows::Win32::System::Diagnostics::Debug::{EXCEPTION_POINTERS, SetUnhandledExceptionFilter};
use windows::Win32::System::LibraryLoader::{
    GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, GetModuleFileNameW, GetModuleHandleExW,
};
use windows::core::PCWSTR;
use windows_registry::LOCAL_MACHINE;

use super::super::report;
use crate::State;

const NAME: &str = "Doppler log.txt";
const MOST: usize = 60_000;

static FILE: OnceLock<PathBuf> = OnceLock::new();
/// What Rune says goes wrong with drawing, until `watch` reads it. Its hook mustn't write files itself.
static HEARD: Mutex<Option<Receiver<Heard>>> = Mutex::new(None);

/// The window is drawn without the graphics card, which leaves the map blank.
pub static WITHOUT_CARD: AtomicBool = AtomicBool::new(false);
/// Rune may do that for a moment as it starts, and tries the card a few times.
const PATIENCE: Duration = Duration::from_secs(15);

struct Heard {
    line: String,
    /// The graphics card refused something Doppler draws with.
    refused: bool,
}

/// Starts the log, and has everything that can end the app written there first.
pub fn begin() {
    _ = FILE.set(place());
    write(&format!("\r\nDoppler {} on {}", env!("CARGO_PKG_VERSION"), windows_name()));
    cards().iter().for_each(|card| write(&format!("Graphics card: {card}")));

    std::panic::set_hook(Box::new(|panic| {
        let thread = std::thread::current().name().unwrap_or("unnamed").to_owned();
        let place = panic.location().map(|at| format!(" at {at}")).unwrap_or_default();
        let why = report::without_places(panic.payload_as_str().unwrap_or("no reason given"));
        write(&format!("Stopped on the {thread} thread{place}: {why}\r\n{}", Backtrace::force_capture()));
        // Any other thread takes only its own work with it.
        if thread == "main" {
            tell("Doppler stopped working");
        }
    }));
    // SAFETY: `crashed` has the signature Windows calls, and is there for as long as the app is.
    unsafe { SetUnhandledExceptionFilter(Some(crashed)) };

    let (feed, heard) = channel();
    listen(feed);
    *HEARD.lock().unwrap_or_else(PoisonError::into_inner) = Some(heard);
}

fn listen(feed: Sender<Heard>) {
    rune::on_diagnostic(move |d| {
        let line = format!("Drawing: {} ({}, {:?})", d.message(), d.severity(), d.code());
        let refused = d.severity() != DiagnosticSeverity::Degraded && d.code() == DiagnosticCode::GpuUncapturedError;
        _ = feed.send(Heard { line, refused });
    });
}

/// Writes down what's heard of drawing, and speaks up if the window can't be drawn at all.
pub fn watch(app: AppHandle<State>) {
    let Some(heard) = HEARD.lock().unwrap_or_else(PoisonError::into_inner).take() else { return };
    // Without a thread for this, the app goes on all the same.
    _ = std::thread::Builder::new().name("trouble".to_owned()).spawn(move || Watch::new(app).run(&heard));
}

struct Watch {
    app: AppHandle<State>,
    /// The log says which card the window is drawn with.
    named: bool,
    /// The user has been told that something is wrong with drawing, which once is enough for.
    told: bool,
    /// The map is blank for want of the graphics card.
    undrawn: bool,
    /// When the card was last in use.
    drawn: Instant,
}

impl Watch {
    fn new(app: AppHandle<State>) -> Self {
        Self { app, named: false, told: false, undrawn: false, drawn: Instant::now() }
    }

    fn run(mut self, heard: &Receiver<Heard>) {
        loop {
            match heard.recv_timeout(Duration::from_secs(1)) {
                Ok(heard) => self.hear(heard),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            self.name_card();
            self.check_card();
            if self.quit_without_window() {
                return;
            }
        }
    }

    fn hear(&mut self, Heard { line, refused }: Heard) {
        write(&line);
        if refused {
            self.tell_once("Doppler is having trouble drawing the map");
        }
    }

    fn name_card(&mut self) {
        if let Some(card) = self.app.gpu_adapter_info().filter(|_| !self.named) {
            self.named = true;
            write(&format!("Drawing with {} ({:?}, driver {} {})", card.name, card.backend, card.driver, card.driver_info));
        }
    }

    /// Notices when the map goes blank for want of the graphics card, and when it's back.
    fn check_card(&mut self) {
        if !WITHOUT_CARD.load(Ordering::Relaxed) {
            self.drawn = Instant::now();
        }
        let undrawn = self.drawn.elapsed() > PATIENCE;
        if undrawn == self.undrawn {
            return;
        }
        self.undrawn = undrawn;
        self.app.update(move |s, _| s.undrawn = undrawn);
        write(if undrawn { "The graphics card can't be used, so the map is blank" } else { "The graphics card can be used again" });
        if undrawn {
            self.tell_once("Doppler can\u{2019}t draw the map with this graphics card");
        }
    }

    /// Quits if Rune has given up on the window. Without one the app would only seem to have vanished.
    fn quit_without_window(&self) -> bool {
        let Some(error) = self.app.window_error() else { return false };
        write(&format!("The window can't be drawn: {error}"));
        tell("Doppler can\u{2019}t draw its window");
        self.app.quit();
        true
    }

    fn tell_once(&mut self, what: &str) {
        if !std::mem::replace(&mut self.told, true) {
            tell(what);
        }
    }
}

/// Adds a line to the log. There's nobody to tell if that fails.
pub fn write(line: &str) {
    let Some(file) = FILE.get() else { return };
    let time = jiff::Timestamp::now().strftime("%Y-%m-%d %H:%M:%S UTC");
    let line = match line.strip_prefix("\r\n") {
        Some(line) => format!("\r\n{time}  {line}\r\n"),
        None => format!("{time}  {line}\r\n"),
    };
    _ = OpenOptions::new().create(true).append(true).open(file).and_then(|mut file| file.write_all(line.as_bytes()));
}

/// Says what happened and where the log is, and waits until that's been read.
pub fn tell(what: &str) {
    if rune::is_headless() {
        return;
    }
    let Some(file) = FILE.get() else { return };
    let detail = format!(
        "What went wrong is written in this file:\n{}\n\nSend it back so that it can be fixed. It doesn\u{2019}t have your location or saved places in it.",
        file.display()
    );
    let dialog = MessageDialog::error(what)
        .title("Doppler")
        .detail(detail)
        .button(MessageButton::default_action("Show the file"))
        .button(MessageButton::cancel("Close"));
    // On a thread of its own, since this one may be in the middle of drawing the window.
    let shown = std::thread::spawn(move || dialog.show()).join();
    if let Ok(Some(0)) = shown {
        show();
    }
}

/// Opens the log's folder with the log picked out.
pub fn show() {
    if let Some(file) = FILE.get() {
        // Explorer reads this its own way, with quotes only around the path.
        _ = Command::new("explorer.exe").raw_arg(format!("/select,\"{}\"", file.display())).spawn();
    }
}

/// Beside the app, where it's easy to find, or with the app's own files if that folder can't be written to.
fn place() -> PathBuf {
    let beside = std::env::current_exe().ok().and_then(|exe| Some(exe.parent()?.join(NAME)));
    let own = || {
        let logs = rune::dirs::AppDirs::new("doppler")?.logs().to_path_buf();
        std::fs::create_dir_all(&logs).ok()?;
        Some(logs.join(NAME))
    };
    beside.filter(|file| can_write(file)).or_else(own).unwrap_or_else(|| std::env::temp_dir().join(NAME))
}

fn can_write(file: &Path) -> bool {
    let kept = std::fs::read(file).map(|log| String::from_utf8_lossy(&log).into_owned()).unwrap_or_default();
    std::fs::write(file, report::newest(&kept, MOST)).is_ok()
}

fn windows_name() -> String {
    let Ok(key) = LOCAL_MACHINE.open(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion") else { return "Windows".to_owned() };
    let build = key.get_string("CurrentBuildNumber").unwrap_or_else(|_| "unknown".to_owned());
    report::windows_name(&build, key.get_u32("UBR").ok(), key.get_string("DisplayVersion").ok().as_deref())
}

/// Every graphics card Windows has a driver for, whether or not Doppler gets as far as drawing with one.
fn cards() -> Vec<String> {
    const CLASS: &str = r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}";
    let card = |i: u32| {
        let key = LOCAL_MACHINE.open(format!(r"{CLASS}\{i:04}")).ok()?;
        let driver = key.get_string("DriverVersion").unwrap_or_else(|_| "unknown".to_owned());
        Some(format!("{}, driver {driver}", key.get_string("DriverDesc").ok()?))
    };
    (0..10).filter_map(card).collect()
}

/// Windows calls this as it ends the app for a fault no Rust code caught, such as one in the graphics driver.
unsafe extern "system" fn crashed(info: *const EXCEPTION_POINTERS) -> i32 {
    const END_QUIETLY: i32 = 1;
    // SAFETY: Windows passes a record of the fault that lasts for the call.
    let record = unsafe { info.as_ref().and_then(|info| info.ExceptionRecord.as_ref()) };
    if let Some(record) = record {
        let at = record.ExceptionAddress as usize;
        let (module, start) = module_at(at);
        write(&format!("Crashed with {:#010x} in {module} at +{:#x}", record.ExceptionCode.0, at.wrapping_sub(start)));
        tell("Doppler stopped working");
    }
    END_QUIETLY
}

/// The program or library some code is in, and where that starts.
fn module_at(address: usize) -> (String, usize) {
    let (mut module, mut path) = (HMODULE::default(), [0u16; 512]);
    let flags = GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT;
    // SAFETY: with these flags the address is only looked up, and both places written to outlive the calls.
    let length = unsafe {
        if GetModuleHandleExW(flags, PCWSTR(address as *const u16), &mut module).is_err() {
            return ("no known file".to_owned(), 0);
        }
        GetModuleFileNameW(Some(module), &mut path) as usize
    };
    (report::file_name(&String::from_utf16_lossy(&path[..length])).to_owned(), module.0 as usize)
}
