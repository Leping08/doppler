//! Small pictures of the weather, drawn in lines as the app's others are.

use super::*;
use crate::week::read::Kind;

/// How wide its lines are.
pub const LINE: f32 = 1.7;

const SUN: &str = "M12 7.4A4.6 4.6 0 1 1 12 16.6A4.6 4.6 0 1 1 12 7.4Z";
const RAYS: &str = "M12 2.2V4M12 20V21.8M2.2 12H4M20 12H21.8M5.1 5.1L6.4 6.4M17.6 17.6L18.9 18.9M5.1 18.9L6.4 17.6M17.6 6.4L18.9 5.1";
const MOON: &str = "M20 14.4A8.6 8.6 0 1 1 9.8 3.9A6.8 6.8 0 0 0 20 14.4Z";
const CLOUD: &str = "M7 18.5H17A4 4 0 0 0 17.6 10.6A6 6 0 0 0 6.2 9.8A4.4 4.4 0 0 0 7 18.5Z";
/// The same, higher up, with room for what falls from it.
const HIGH_CLOUD: &str = "M7 15H17A4 4 0 0 0 17.6 7.1A6 6 0 0 0 6.2 6.3A4.4 4.4 0 0 0 7 15Z";
/// A smaller one in front of the sun, and what shows of the sun behind it.
const LOW_CLOUD: &str = "M6 20.4H14.2A3.3 3.3 0 0 0 14.7 13.9A4.9 4.9 0 0 0 5.4 13.2A3.6 3.6 0 0 0 6 20.4Z";
const SUN_BEHIND: &str = "M10.1 7.1A4.3 4.3 0 1 1 17.6 11.3";
const RAYS_BEHIND: &str = "M14 1.6V3M7.7 4.2L8.7 5.2M20.3 4.2L19.3 5.2M21.4 8.9H20M19.6 13.6L18.8 12.9";
const MOON_BEHIND: &str = "M17.6 12.4A6 6 0 0 0 20.8 9.6A4.8 4.8 0 0 1 14.6 3.2A6 6 0 0 0 10.6 7.2";
/// Only a little of the sun over a large cloud.
const SUN_PEEPING: &str = "M14.6 5.2A3.4 3.4 0 0 1 20.6 8.4M17.8 1.4V2.4M22.4 3.4L21.6 4.2M13.2 3.2L13.9 4";
const MOON_PEEPING: &str = "M20.6 9.4A5 5 0 0 0 22.6 7A4 4 0 0 1 17.8 2.6A5 5 0 0 0 15 4.6";
const RAIN: &str = "M8.6 17.6L7.5 21M12.6 17.6L11.5 21M16.6 17.6L15.5 21";
const BOLT: &str = "M12.8 13L9.8 17.6H13.4L11 21.6";
const FLAKES: &str = "M8 17.4V20.6M6.6 18.2L9.4 19.8M9.4 18.2L6.6 19.8M16 17.4V20.6M14.6 18.2L17.4 19.8M17.4 18.2L14.6 19.8";
const DROP_AND_FLAKE: &str = "M8.6 17.4L7.4 21M16 17.4V20.6M14.6 18.2L17.4 19.8M17.4 18.2L14.6 19.8";
const FREEZING: &str = "M8.6 17.2L8 19M12.6 17.2L12 19M16.6 17.2L16 19M6 21.6H18";
const FOG: &str = "M4 8H16M7 12H20M4 16H17M8 20H19";
const HAZE: &str = "M4 17H20M7 20.6H17";
const SPIRAL: &str = "M12 9A3 3 0 1 1 12 15A3 3 0 1 1 12 9ZM15 12C15 6.6 11.6 3.6 6.4 4M9 12C9 17.4 12.4 20.4 17.6 20";

/// The lines a picture is made of, each with its colour, 24 points to a side.
pub fn lines(t: Theme, kind: Kind, by_day: bool) -> Vec<(&'static str, Color)> {
    let (cloud, wet) = (t.cloud(), t.accent());
    let light = if by_day { t.sunrise() } else { t.moon() };
    match kind {
        Kind::Clear if by_day => vec![(SUN, light), (RAYS, light)],
        Kind::Clear => vec![(MOON, light)],
        Kind::PartlyCloudy if by_day => vec![(SUN_BEHIND, light), (RAYS_BEHIND, light), (LOW_CLOUD, cloud)],
        Kind::PartlyCloudy => vec![(MOON_BEHIND, light), (LOW_CLOUD, cloud)],
        Kind::MostlyCloudy => vec![(if by_day { SUN_PEEPING } else { MOON_PEEPING }, light), (CLOUD, cloud)],
        Kind::Cloudy => vec![(CLOUD, cloud)],
        Kind::Fog => vec![(FOG, cloud)],
        Kind::Haze => vec![("M7.6 13A4.6 4.6 0 1 1 16.4 13M12 3.4V4.8M4.6 7.2L5.8 8M19.4 7.2L18.2 8", light), (HAZE, cloud)],
        Kind::Rain => vec![(HIGH_CLOUD, cloud), (RAIN, wet)],
        Kind::Storms => vec![(HIGH_CLOUD, cloud), (BOLT, t.sunset())],
        Kind::Snow => vec![(HIGH_CLOUD, cloud), (FLAKES, t.ink())],
        Kind::Mixed => vec![(HIGH_CLOUD, cloud), (DROP_AND_FLAKE, wet)],
        Kind::FreezingRain => vec![(HIGH_CLOUD, cloud), (FREEZING, wet)],
        Kind::Hurricane => vec![(SPIRAL, cloud)],
        Kind::Unknown => Vec::new(),
    }
}

pub fn picture(t: Theme, kind: Kind, by_day: bool, size: f32) -> El {
    let shape = lines(t, kind, by_day).into_iter().fold(Shape::new(), |shape, (path, color)| shape.stroke_svg(path, LINE, LineCap::Round, color));
    let label = kind.words(by_day);
    let drawing = canvas(shape).size(24.0, 24.0).scale(size / 24.0);
    row().size(size, size).items_center().justify_center().role("img").label(label).child(drawing)
}
