//! What differs between the systems Doppler runs on, so that nothing else has to ask which one it's on.
//!
//! Each system has a file here with the same names in it. A new one starts as a copy of `other`, and
//! the compiler asks for whatever it leaves out.

#[cfg(target_os = "macos")]
#[path = "platform/mac.rs"]
mod system;
#[cfg(windows)]
#[path = "platform/windows.rs"]
mod system;
#[cfg(target_os = "android")]
#[path = "platform/android.rs"]
mod system;
#[cfg(not(any(target_os = "macos", windows, target_os = "android")))]
#[path = "platform/other.rs"]
mod system;

#[cfg(any(windows, test))]
#[path = "platform/windows/report.rs"]
mod report;

#[cfg(any(windows, test))]
#[path = "platform/windows/compiled.rs"]
mod compiled;

pub use system::*;
