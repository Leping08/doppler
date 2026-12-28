//! Made-up clouds, for scenes and tests.

use std::sync::Arc;

use super::kind::{DARK, Kind, Scale};
use super::nowcoast::Frame;
use super::{Codes, Ground, Layer, Origin, Picture, Plan, Sheet};
use crate::State;
use crate::geo::Camera;
use crate::recovery::now_ms;
use crate::rotation::{self, Spot};

/// Made-up clouds around the radar, 12 minutes behind a made-up scan, for a snapshot.
pub fn example(s: &mut State) {
    example_of(s, Kind::Infrared, false);
}

/// The same of any kind, with the sun down over half the view if it's `dusk`.
pub fn example_of(s: &mut State, kind: Kind, dusk: bool) {
    let now = now_ms();
    s.show_example(rotation::example(Spot { ground_m: 62_000.0, bearing: 228.0 }, now), Camera { center: s.site.at, zoom: 15.6 });
    (s.layers.satellite, s.layers.clouds, s.staged) = (true, kind, true);
    let Some(frame) = Frame::around(s.camera, s.size, Kind::Infrared) else { return };
    let hash = |x: i32, y: i32| (((x as f32 * 12.9898 + y as f32 * 78.233).sin() * 43758.547).fract()).abs();
    let ease = |t: f32| t * t * (3.0 - 2.0 * t);
    let noise = |x: f32, y: f32| {
        let (i, j, fx, fy) = (x.floor() as i32, y.floor() as i32, ease(x.fract()), ease(y.fract()));
        let along = |j: i32| hash(i, j) * (1.0 - fx) + hash(i + 1, j) * fx;
        along(j) * (1.0 - fy) + along(j + 1) * fy
    };
    let cloudy = |i: usize| {
        let (x, y) = ((i % frame.cols) as f32, (i / frame.cols) as f32);
        let night = dusk && x > frame.cols as f32 * 0.55 + y * 0.2;
        // Stretched along the wind, with a clear slot across the middle.
        let (along, across) = ((x + y * 0.5) / 170.0, (y * 1.0 - x * 0.35 + 400.0) / 70.0);
        let puffs = (0..4).map(|o| noise(along * (1 << o) as f32, across * (1 << o) as f32) / (2 << o) as f32).sum::<f32>();
        (((puffs - 0.36) * 2.4).clamp(0.0, 1.0), night)
    };
    let clouds: Vec<(f32, bool)> = (0..frame.cols * frame.rows).map(cloudy).collect();
    let deep = |scale: Scale, clear: f32, colder: f32| Codes::Deep(clouds.iter().map(|(cloud, _)| scale.code(clear - colder * cloud)).collect());
    let main = match kind {
        Kind::Infrared => deep(Scale::Tops, 10.0, 88.0),
        Kind::WaterVapor => deep(Scale::Vapor, -4.0, 62.0),
        _ => Codes::Bytes(clouds.iter().map(|(cloud, night)| if *night { DARK as u8 } else { Scale::Light.code(0.06 + 0.8 * cloud) as u8 }).collect()),
    };
    let sheet = |layer, codes| Sheet::new(layer, Ground::Map(frame), codes);
    let mut sheets = vec![sheet(Layer::Main, main)];
    if kind == Kind::TrueColor {
        // Brown ground, and white cloud.
        sheets.push(sheet(Layer::Tint, Codes::Pairs(clouds.iter().map(|(cloud, _)| [118 + (cloud * 10.0) as u8, 98 + (cloud * 30.0) as u8]).collect())));
    }
    if kind.has_night() {
        sheets.push(sheet(Layer::Tops, deep(Scale::Tops, 10.0, 88.0)));
    }
    let plan = Plan { kind, windows: Vec::new(), frame: Some(frame) };
    s.satellite.pictures = vec![Arc::new(Picture { ms: s.clouds_ms() - 12 * 60_000, plan, origin: Origin::Files, rough: false, sheets })];
}
