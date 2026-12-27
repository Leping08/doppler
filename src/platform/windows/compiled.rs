//! Which of the shaders compiled ahead for Direct3D fit the app as it is. Windows can take many seconds over them itself.
//!
//! `tools/shaders` translates and compiles them and writes the list of them, and is built with this file too.

use rune_gpu::builtin_dxbc::{DXBC_MAGIC, archive_blake3_hex};
use serde::{Deserialize, Serialize};

use crate::gpu::shaders::{self, Shader};

pub static SHADERS: [&Shader; 4] = [&shaders::MAP, &shaders::GROUND, &shaders::CLOUDS, &shaders::FORECAST];

/// One entry point, as the list has it.
#[derive(Serialize, Deserialize)]
pub struct Listed {
    pub shader: String,
    pub entry_point: String,
    pub made_from: String,
    /// The compiled file. Part of its name is a hash of the HLSL, so one compiled from anything else is never taken for it.
    pub dxbc: String,
}

/// A shader's entry points, and how many of its groups each is given.
pub fn entry_points(shader: &Shader) -> impl Iterator<Item = (String, usize)> {
    shader.pipelines.iter().flat_map(|(name, given)| ["vs", "fs"].map(|stage| (format!("{name}_{stage}"), *given)))
}

/// A hash of all that decides how an entry point is translated: the shader, what it's given, and which Rune does it.
pub fn made_from(shader: &Shader, given: usize) -> String {
    let rune: Vec<&str> = include_str!("../../../Cargo.toml").lines().filter(|line| line.starts_with("rune") && line.contains("rev = ")).collect();
    archive_blake3_hex(format!("{rune:?}\n{:?}\n{}", &shader.groups[..given], shader.source).as_bytes())
}

/// The compiled shaders that fit, each under the key Rune looks for, and the names of those that are missing or out of date.
pub fn fitting(list: &str, files: &[(&str, &'static [u8])]) -> (Vec<(String, &'static [u8])>, Vec<String>) {
    let list: Vec<Listed> = serde_json::from_str(list).unwrap_or_default();
    let (mut fit, mut missing) = (Vec::new(), Vec::new());
    for shader in SHADERS {
        let hash = archive_blake3_hex(shader.source.as_bytes());
        for (entry_point, given) in entry_points(shader) {
            let listed = list.iter().find(|l| l.shader == shader.name && l.entry_point == entry_point && l.made_from == made_from(shader, given));
            let file = listed.and_then(|l| files.iter().find(|(name, bytes)| *name == l.dxbc && bytes.starts_with(DXBC_MAGIC)));
            match file {
                Some((_, bytes)) => fit.push((format!("{}:{entry_point}", &hash[..32]), *bytes)),
                None => missing.push(format!("{} {entry_point}", shader.name)),
            }
        }
    }
    (fit, missing)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FOLDER: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/assets/windows/shaders");

    fn list() -> String {
        std::fs::read_to_string(format!("{FOLDER}/shaders.json")).unwrap()
    }

    #[test]
    fn every_shader_has_been_translated_for_windows_since_it_last_changed() {
        const AGAIN: &str = "has changed. Run `cargo run -p doppler-shaders`, then `python tools/shaders/compile.py` on Windows";
        let list: Vec<Listed> = serde_json::from_str(&list()).unwrap();
        for shader in SHADERS {
            for (entry_point, given) in entry_points(shader) {
                let name = format!("{}-{entry_point}", shader.name);
                let listed = list.iter().find(|l| l.shader == shader.name && l.entry_point == entry_point).unwrap_or_else(|| panic!("{name} {AGAIN}"));
                assert!(listed.made_from == made_from(shader, given), "{name} {AGAIN}");
                let hlsl = std::fs::read(format!("{FOLDER}/{name}.hlsl")).unwrap();
                assert_eq!(listed.dxbc, format!("{name}-{}.dxbc", &archive_blake3_hex(&hlsl)[..16]));
            }
        }
        assert_eq!(list.len(), SHADERS.into_iter().flat_map(entry_points).count());
    }

    #[test]
    fn every_shader_comes_compiled_and_whole() {
        let listed: Vec<Listed> = serde_json::from_str(&list()).unwrap();
        let read = |name: &str| std::fs::read(format!("{FOLDER}/{name}")).unwrap_or_default().leak();
        let files: Vec<(&str, &'static [u8])> = listed.iter().map(|l| (l.dxbc.as_str(), &*read(&l.dxbc))).collect();
        let (_, missing) = fitting(&list(), &files);
        assert!(missing.is_empty(), "Run `python tools/shaders/compile.py` on Windows for {missing:?}");
        for (name, bytes) in files {
            // Each says how long it is, 24 bytes in.
            assert_eq!(bytes[24..28], (bytes.len() as u32).to_le_bytes(), "{name} was cut short");
        }
    }

    #[test]
    fn a_shader_that_is_missing_or_out_of_date_is_left_for_windows_to_compile() {
        let mut listed: Vec<Listed> = serde_json::from_str(&list()).unwrap();
        let names: Vec<String> = listed.iter().map(|l| l.dxbc.clone()).collect();
        let mut files: Vec<(&str, &'static [u8])> = names.iter().map(|name| (name.as_str(), b"DXBC and more".as_slice())).collect();
        let (fit, missing) = fitting(&list(), &files);
        assert_eq!((fit.len(), missing.len()), (names.len(), 0));

        listed[0].made_from = "something else".to_owned();
        files[1].1 = b"not one";
        files.pop();
        let (fit, missing) = fitting(&serde_json::to_string(&listed).unwrap(), &files);
        assert_eq!((fit.len(), missing), (names.len() - 3, ["map fill_vs", "map fill_fs", "forecast forecast_fs"].map(str::to_owned).to_vec()));
    }

    #[test]
    fn no_two_pipelines_share_an_entry_point() {
        for shader in SHADERS {
            let mut names: Vec<_> = shader.pipelines.iter().map(|(name, _)| name).collect();
            names.sort();
            names.dedup();
            assert_eq!(names.len(), shader.pipelines.len(), "{}", shader.name);
        }
    }
}
