//! Puts the icon, name, version and compiled shaders into the Windows exe. Does nothing for any other system.

use std::env::var;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/windows");
    if var("CARGO_CFG_WINDOWS").is_err() {
        return;
    }
    list_shaders();
    if var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu") {
        link_resources();
    }
}

/// Has the exe carry its icon, name and version.
fn link_resources() {
    let [major, minor, patch, version] =
        ["MAJOR", "MINOR", "PATCH", ""].map(|part| var(format!("CARGO_PKG_VERSION_{part}").trim_end_matches('_')).expect("Cargo sets it"));
    let object = format!("{}/doppler-resources.o", var("OUT_DIR").expect("Cargo sets it"));
    let made = Command::new("x86_64-w64-mingw32-windres")
        .args(["--input", "assets/windows/doppler.rc", "--include-dir", "assets/windows", "--output-format", "coff", "--output", &object])
        .arg(format!("-DDOPPLER_NUMBERS={major},{minor},{patch},0"))
        .arg(format!("-DDOPPLER_VERSION=\\\"{version}\\\""))
        .status();
    assert!(made.is_ok_and(|status| status.success()), "windres comes with mingw-w64, and has to be on the path");
    println!("cargo:rustc-link-arg-bins={object}");
}

/// Writes the list of compiled shaders that `src/platform/windows.rs` takes in. The app does without any that aren't there.
fn list_shaders() {
    let folder = format!("{}/assets/windows/shaders", var("CARGO_MANIFEST_DIR").expect("Cargo sets it"));
    let files = std::fs::read_dir(folder).expect("the shaders are there").flatten().map(|file| file.path());
    let mut files: Vec<_> = files.filter(|path| path.extension().is_some_and(|kind| kind == "dxbc")).collect();
    files.sort();
    let lines: String =
        files.iter().map(|path| format!("    ({:?}, &Aligned(*include_bytes!({path:?})).0),\n", path.file_name().expect("it's a file"))).collect();
    let list = format!("static COMPILED: &[(&str, &[u8])] = &[\n{lines}];\n");
    std::fs::write(format!("{}/shaders.rs", var("OUT_DIR").expect("Cargo sets it")), list).expect("Cargo's folder can be written to");
}
