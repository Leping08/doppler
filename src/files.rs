//! Where Doppler keeps its files, and how it saves one without ever losing what was there.

use std::io;
use std::path::{Path, PathBuf};

/// Where the app keeps its files. Tests have nowhere, and nor does a snapshot unless it's been given
/// a home of its own, so neither can see or change what the user has saved.
pub fn folder() -> Option<PathBuf> {
    own(rune::dirs::AppDirs::new("doppler")?.data())
}

/// Where it keeps what it can fetch again.
pub fn cache() -> Option<PathBuf> {
    own(rune::dirs::AppDirs::new("doppler")?.cache())
}

fn own(folder: &Path) -> Option<PathBuf> {
    let users = || home().is_none_or(|home| folder.starts_with(home.join("Library")));
    (!cfg!(test) && !(rune::is_headless() && users())).then(|| folder.to_path_buf())
}

/// The user's home folder, whatever `HOME` says.
#[cfg(target_os = "macos")]
fn home() -> Option<PathBuf> {
    use objc2_foundation::{NSHomeDirectoryForUser, NSUserName};
    Some(NSHomeDirectoryForUser(Some(&NSUserName()))?.to_string().into())
}

#[cfg(not(target_os = "macos"))]
fn home() -> Option<PathBuf> {
    None
}

/// Saves a file, first keeping a copy of the one there if it couldn't be read. Failing to keep the
/// copy leaves that file alone.
pub fn replace(file: &Path, json: &str, unreadable: bool) -> io::Result<()> {
    file.parent().map_or(Ok(()), std::fs::create_dir_all)?;
    if unreadable {
        std::fs::copy(file, spare(file))?;
    }
    // Moved into place whole, so quitting halfway can't damage it.
    let whole = file.with_extension(format!("json.new-{}", std::process::id()));
    std::fs::write(&whole, json)?;
    std::fs::rename(&whole, file).inspect_err(|_| drop(std::fs::remove_file(&whole)))
}

/// A name beside `file` that nothing has yet.
fn spare(file: &Path) -> PathBuf {
    let stem = file.file_stem().unwrap_or_default().to_string_lossy();
    let name = |i: u32| file.with_file_name(if i == 1 { format!("{stem}-unreadable.json") } else { format!("{stem}-unreadable-{i}.json") });
    (1..).map(name).find(|f| !f.exists()).expect("some number is free")
}
