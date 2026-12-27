//! Translates the map's shaders to HLSL, just as Rune does on a PC, so that they can be compiled ahead of time.
//!
//! `cargo run -p doppler-shaders` writes `assets/windows/shaders/`: an HLSL file for each entry point, and `shaders.json`, which
//! lists them with the registers each uses and the name its compiled file has to have. Only Windows can compile them, with
//! `D3DCompile` from its own `d3dcompiler_47.dll` at `D3DCOMPILE_OPTIMIZATION_LEVEL3`, as Rune would.
//!
//! `cargo run -p doppler-shaders -- --check` changes nothing, and fails if any of it is missing or out of date.

#[path = "../../src/platform/windows/compiled.rs"]
#[allow(dead_code)]
mod compiled;
#[path = "../../src/gpu"]
mod gpu {
    #[allow(dead_code)]
    pub mod shaders;
}

use std::collections::BTreeMap;
use std::path::Path;
use std::process::ExitCode;

use compiled::{Listed, SHADERS, entry_points, made_from};
use gpu::shaders::Shader;
use rune_gpu::builtin_dxbc::{DXBC_MAGIC, archive_blake3_hex};
use rune_gpu::{BindGroupLayoutEntry, BindingType, BufferBindingType};
use rune_wgsl::{HlslOptions, compile_to_hlsl};
use serde::Serialize;

const FOLDER: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/windows/shaders");

#[derive(Serialize)]
struct Translated {
    #[serde(flatten)]
    listed: Listed,
    profile: &'static str,
    hlsl: String,
    registers: Vec<Register>,
}

/// Something the HLSL reads. The compiled file may leave out what turns out not to be needed, but never move it.
#[derive(Serialize)]
struct Register {
    name: String,
    register: String,
    space: u32,
    count: u32,
}

fn main() -> ExitCode {
    let check = std::env::args().any(|arg| arg == "--check");
    let (mut list, mut files) = (Vec::new(), BTreeMap::new());
    for shader in SHADERS {
        for (entry_point, given) in entry_points(shader) {
            let (translated, source) = translate(shader, entry_point, given);
            files.insert(translated.hlsl.clone(), source);
            list.push(translated);
        }
    }
    files.insert("shaders.json".to_owned(), serde_json::to_string_pretty(&list).expect("it's plain data") + "\n");

    let folder = Path::new(FOLDER);
    let mut wrong = Vec::new();
    for (name, text) in &files {
        if std::fs::read_to_string(folder.join(name)).is_ok_and(|there| there == *text) {
            continue;
        }
        if check {
            wrong.push(format!("{name} is out of date"));
        } else {
            std::fs::write(folder.join(name), text).expect("the folder is there");
        }
    }
    // What's left of shaders that have changed since.
    for file in std::fs::read_dir(folder).expect("the folder is there").flatten() {
        let name = file.file_name().to_string_lossy().into_owned();
        if files.contains_key(&name) || list.iter().any(|t| t.listed.dxbc == name) || !(name.ends_with(".hlsl") || name.ends_with(".dxbc")) {
            continue;
        }
        if check {
            wrong.push(format!("{name} is of no use any more"));
        } else {
            std::fs::remove_file(file.path()).expect("it's there");
        }
    }
    let compiled = |name: &str| std::fs::read(folder.join(name)).is_ok_and(|bytes| bytes.starts_with(DXBC_MAGIC));
    let missing = list.iter().filter(|t| !compiled(&t.listed.dxbc));
    wrong.extend(missing.map(|t| format!("{} has to be compiled on Windows, to {}", t.hlsl, t.listed.dxbc)));
    println!("{} entry points", list.len());
    for line in &wrong {
        eprintln!("{line}");
    }
    if check && !wrong.is_empty() { ExitCode::FAILURE } else { ExitCode::SUCCESS }
}

fn translate(shader: &Shader, entry_point: String, given: usize) -> (Translated, String) {
    let options = HlslOptions { entry_point: Some(entry_point.clone()), ..numbered(&shader.groups[..given]) };
    let made = compile_to_hlsl(shader.source, &options).unwrap_or_else(|error| panic!("{} {entry_point}: {error}", shader.name));
    let [(_, _, profile)] = made.entry_points[..] else { panic!("{} has no single {entry_point}", shader.name) };
    let name = format!("{}-{entry_point}", shader.name);
    let dxbc = format!("{name}-{}.dxbc", &archive_blake3_hex(made.source.as_bytes())[..16]);
    let listed = Listed { shader: shader.name.to_owned(), entry_point, made_from: made_from(shader, given), dxbc };
    let registers = made.source.lines().filter_map(register).collect();
    (Translated { listed, profile, hlsl: format!("{name}.hlsl"), registers }, made.source)
}

/// Gives out registers in the order Rune's `Dx12PipelineLayout` does. The map uses no immediates, so all are in space 0.
fn numbered(groups: &[&[BindGroupLayoutEntry]]) -> HlslOptions {
    let mut options = HlslOptions::default();
    let (mut buffers, mut textures) = (0, 0);
    for (group, entries) in (0..).zip(groups) {
        let (mut samplers, mut moving) = (0, Vec::new());
        for entry in *entries {
            assert!(entry.count.is_none(), "see how Rune numbers arrays, and add them here");
            let next = match entry.ty {
                BindingType::Texture { .. } => &mut textures,
                BindingType::Sampler(_) => &mut samplers,
                BindingType::Buffer { ty: BufferBindingType::Uniform, has_dynamic_offset: false, .. } => &mut buffers,
                BindingType::Buffer { ty: BufferBindingType::Uniform, .. } => {
                    moving.push(entry.binding);
                    continue;
                }
                _ => panic!("see how Rune numbers {:?}, and add it here", entry.ty),
            };
            options.resource_map.insert((group, entry.binding), (0, *next));
            *next += 1;
        }
        // Samplers are looked up in one long list, by numbers that come in a buffer of their own.
        if samplers > 0 {
            options.sampler_index_buffers.insert(group, (0, textures));
            textures += 1;
        }
        // Those with an offset that changes come after the rest of their group.
        for binding in moving {
            options.resource_map.insert((group, binding), (0, buffers));
            buffers += 1;
        }
    }
    // Where a drawing's first vertex and instance are told, after everything else.
    options.special_constants_register = Some((0, buffers));
    options
}

/// What a line of HLSL such as `Texture2D<uint4> codes : register(t0, space0);` declares.
fn register(line: &str) -> Option<Register> {
    let (declared, place) = line.split_once(" : register(")?;
    let (register, space) = place.split_once(')')?.0.split_once(", space")?;
    let name = declared.rsplit(' ').next()?;
    let (name, count) = name.trim_end_matches(']').split_once('[').unwrap_or((name, "1"));
    Some(Register { name: name.to_owned(), register: register.to_owned(), space: space.parse().ok()?, count: count.parse().ok()? })
}
