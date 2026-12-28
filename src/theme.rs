//! The looks, shared by the controls and the map: dark, white, and satellite, which has photos of the
//! ground under dark controls.

use rune::{Color, ColorScheme};
use serde::{Deserialize, Serialize};

use crate::kinds::{Family, Kind};

/// The map the user chose. The controls go with it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Appearance {
    #[default]
    Dark,
    Light,
    Satellite,
    /// Dark or light, whichever the system is.
    System,
}

impl Appearance {
    pub fn theme(self, system_dark: bool) -> Theme {
        match self {
            Appearance::Dark => Theme::Dark,
            Appearance::Light => Theme::Light,
            Appearance::Satellite => Theme::Satellite,
            Appearance::System => {
                if system_dark {
                    Theme::Dark
                } else {
                    Theme::Light
                }
            }
        }
    }

    pub fn scheme(self) -> ColorScheme {
        match self {
            Appearance::Dark | Appearance::Satellite => ColorScheme::Dark,
            Appearance::Light => ColorScheme::Light,
            Appearance::System => ColorScheme::System,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Theme {
    Dark,
    Light,
    Satellite,
}

/// The map's own colours.
pub struct Paint {
    pub land: [f32; 3],
    /// Borders, coasts and the range ring.
    pub ink: [f32; 3],
    /// Set behind lines and dots so they hold up over echoes.
    pub halo: [f32; 3],
    pub road: [f32; 3],
    pub site: [f32; 3],
    pub current_site: [f32; 3],
    pub measure: [f32; 3],
    pub rotation: [f32; 3],
    /// Wildfires, and the pale middle of their marks.
    pub fire: [f32; 3],
    pub fire_core: [f32; 3],
    /// Laid over land and water where it's fully night, and where it's day.
    pub night: [f32; 4],
    pub day: [f32; 4],
    /// The line where the sun is rising, and where it's setting.
    pub sunrise: [f32; 3],
    pub sunset: [f32; 3],
}

/// The colours of streets and what's between them.
pub struct Streets {
    pub green: [f32; 3],
    pub water: [f32; 3],
    pub airfield: [f32; 3],
    pub building: [f32; 3],
    pub building_edge: [f32; 3],
    /// Paths, tracks and railways.
    pub path: [f32; 3],
    pub minor: [f32; 3],
    pub major: [f32; 3],
    pub motorway: [f32; 3],
    /// The edges of roads.
    pub casing: [f32; 3],
    pub border: [f32; 3],
    /// How strongly the lines show on the ground, and again over the radar.
    pub under: f32,
    pub over: f32,
}

/// How photos of the ground are toned down, so that the radar stands out from them.
pub struct Photos {
    pub color: f32,
    pub light: f32,
}

pub const PHOTOS: Photos = Photos { color: 0.82, light: 0.7 };

fn hex(rgb: u32) -> [f32; 3] {
    [16, 8, 0].map(|shift| (rgb >> shift & 255) as f32 / 255.0)
}

impl Theme {
    fn pick<T>(self, dark: T, light: T) -> T {
        match self {
            Theme::Dark | Theme::Satellite => dark,
            Theme::Light => light,
        }
    }

    /// The next map style around, chosen outright.
    pub fn next(self) -> Appearance {
        match self {
            Theme::Dark => Appearance::Light,
            Theme::Light => Appearance::Satellite,
            Theme::Satellite => Appearance::Dark,
        }
    }

    /// The white map, or the dark one when it's already white.
    pub fn other(self) -> Appearance {
        self.pick(Appearance::Light, Appearance::Dark)
    }

    /// The ground shows as photos.
    pub fn has_photos(self) -> bool {
        self == Theme::Satellite
    }

    // ---- controls

    pub fn ink(self) -> Color {
        Color::srgb(self.pick(0xf1f4f9, 0x151a22))
    }

    pub fn soft(self) -> Color {
        Color::srgb(self.pick(0x98a2b3, 0x59636f))
    }

    /// Long text.
    pub fn prose(self) -> Color {
        Color::srgb(self.pick(0xc6cdd8, 0x343c47))
    }

    pub fn amber(self) -> Color {
        Color::srgb(self.pick(0xff9f45, 0xb45309))
    }

    pub fn live(self) -> Color {
        Color::srgb(self.pick(0x3ddc84, 0x13803f))
    }

    pub fn accent(self) -> Color {
        Color::srgb(self.pick(0x5b9dff, 0x1f66e0))
    }

    /// A forecast's own colour, which nothing live has. White is legible on it.
    pub fn forecast(self) -> Color {
        Color::srgb(self.pick(0x6b4fd8, 0x6544cf))
    }

    /// The same for words and small marks, legible on the controls.
    pub fn forecast_ink(self) -> Color {
        Color::srgb(self.pick(0xbcabff, 0x5636c0))
    }

    /// Behind the chosen one of a forecast's choices.
    pub fn forecast_wash(self) -> Color {
        self.forecast().alpha(self.pick(0.42, 0.15))
    }

    /// Behind a button that may have bad news on it. Amber needs a paler grey on white.
    pub fn news(self, open: bool) -> Color {
        self.tint(if open { self.pick(0.14, 0.09) } else { self.pick(0.08, 0.05) })
    }

    /// Temperatures at weather stations.
    pub fn warm(self) -> Color {
        Color::srgb(self.pick(0xffb09c, 0xb02a1a))
    }

    /// The day's temperatures as a line. It and the accent beside it can be told apart by people who don't see red or green.
    pub fn warmth(self) -> Color {
        Color::srgb(self.pick(0xe8743a, 0xc24a0c))
    }

    /// Behind a widget's words on a phone's home screen.
    pub fn widget(self) -> Color {
        Color::srgb(self.pick(0x171c26, 0xffffff))
    }

    /// Dew points at weather stations.
    pub fn damp(self) -> Color {
        Color::srgb(self.pick(0x8ce8b4, 0x0b6b3a))
    }

    /// Where and when the sun rises, and the sun itself. Paler than a severe thunderstorm's gold.
    pub fn sunrise(self) -> Color {
        Color::srgb(self.pick(0xffe8a3, 0xa87900))
    }

    pub fn sunset(self) -> Color {
        Color::srgb(self.pick(0xff945a, 0xc24a0c))
    }

    /// Warnings and watches, sRGB, 0..=255. The Weather Service's own yellow for tornado watches and dark red for flash
    /// floods are lost beside the other warnings and the echoes, so those two differ. The rest go by what they're of, in
    /// colours that the urgent ones and the strong echoes don't have.
    pub fn warning(self, kind: Kind) -> [u8; 3] {
        match kind {
            Kind::Tornado => [255, 69, 84],
            Kind::Severe => [255, 196, 66],
            Kind::FlashFlood => [84, 224, 92],
            Kind::TornadoWatch => [168, 120, 255],
            Kind::SevereWatch => [226, 116, 156],
            Kind::Pressing(family) | Kind::Slow(family) => match family {
                Family::Civil => self.pick([240, 243, 250], [44, 50, 62]),
                Family::Tropical => self.pick([255, 104, 218], [190, 20, 150]),
                Family::Wind => self.pick([214, 178, 132], [138, 94, 36]),
                Family::Winter => self.pick([138, 208, 255], [18, 116, 196]),
                Family::Water => self.pick([64, 200, 188], [0, 124, 118]),
                Family::Heat => self.pick([255, 142, 98], [190, 72, 22]),
                Family::Sea => self.pick([116, 148, 206], [66, 92, 150]),
                Family::New => self.pick([180, 188, 202], [92, 100, 112]),
            },
        }
    }

    /// The moon in pictures of the weather, and clouds.
    pub fn moon(self) -> Color {
        Color::srgb(self.pick(0xc3cdea, 0x55618a))
    }

    pub fn cloud(self) -> Color {
        Color::srgb(self.pick(0xb9c2d0, 0x6b7684))
    }

    /// Wildfires' names.
    pub fn fire(self) -> Color {
        Color::srgb(self.pick(0xffa27a, 0xa62a02))
    }

    /// A wash over a surface, for fills, borders and hovers.
    pub fn tint(self, alpha: f32) -> Color {
        Color::srgb(self.pick(0xffffff, 0x0b1424)).alpha(alpha)
    }

    /// The chosen one of a group.
    pub fn chosen(self) -> Color {
        self.pick(self.tint(0.13), Color::srgb(0xffffff))
    }

    /// What controls sit on.
    pub fn surface(self) -> Color {
        Color::srgb(self.pick(0x12161d, 0xffffff))
    }

    pub fn shadow(self) -> Color {
        self.pick(Color::srgb(0x000000).alpha(0.38), Color::srgb(0x0b1424).alpha(0.16))
    }

    /// A high's mark, and a low's. Their letters say it without the colour.
    pub fn high(self) -> Color {
        Color::srgb(self.pick(0xbfd8ff, 0x123c9c))
    }

    pub fn low(self) -> Color {
        Color::srgb(self.pick(0xffc4bd, 0xa11212))
    }

    // ---- the map

    pub fn water(self) -> Color {
        Color::srgb(self.pick(0x0b0e14, 0xdbe5ee))
    }

    /// Set behind the names of places.
    pub fn name_halo(self) -> Color {
        match self {
            // Photos are busier than a drawn map.
            Theme::Satellite => Color::srgb(0x05070a).alpha(0.88),
            _ => self.pick(Color::srgb(0x0a0d12).alpha(0.72), Color::srgb(0xffffff).alpha(0.85)),
        }
    }

    /// Counties' names: quieter than towns, and solid so that echoes don't tint them.
    pub fn county(self) -> Color {
        Color::srgb(self.pick(0xa9b1be, 0x4d5662))
    }

    /// Behind an interstate's number.
    pub fn shield(self) -> Color {
        Color::srgb(self.pick(0x34539a, 0x3c62ad))
    }

    /// Streets' names: quieter than towns.
    pub fn street(self) -> Color {
        match self {
            Theme::Satellite => Color::srgb(0xf2f4f7),
            _ => self.pick(Color::srgb(0xaab2bf), Color::srgb(0x4a525e)),
        }
    }

    /// The names of parts of a city.
    pub fn area(self) -> Color {
        Color::srgb(self.pick(0xb9c4d6, 0x5a6472))
    }

    pub fn streets(self) -> Streets {
        match self {
            Theme::Dark => Streets {
                green: hex(0x16211f),
                water: hex(0x0b0e14),
                airfield: hex(0x20252e),
                building: hex(0x1c212a),
                building_edge: hex(0x282e39),
                path: hex(0x2b313c),
                minor: hex(0x323945),
                major: hex(0x434c5b),
                motorway: hex(0x6b5f49),
                casing: hex(0x10131a),
                border: hex(0x7f8794),
                under: 1.0,
                over: 0.5,
            },
            Theme::Light => Streets {
                green: hex(0xebf4e8),
                water: hex(0xdbe5ee),
                airfield: hex(0xeceef2),
                building: hex(0xf3f4f6),
                building_edge: hex(0xdfe3e8),
                path: hex(0xd9dde3),
                minor: hex(0xe4e7ec),
                major: hex(0xd8dde4),
                motorway: hex(0xf3d9a4),
                casing: hex(0xc3cad3),
                border: hex(0x6d7683),
                under: 1.0,
                over: 0.55,
            },
            Theme::Satellite => Streets {
                water: hex(0x15273a),
                path: hex(0xaeb4bc),
                minor: hex(0xc9ced6),
                major: hex(0xe3e6eb),
                motorway: hex(0xf0cf86),
                casing: hex(0x14171c),
                border: hex(0xffffff),
                under: 0.42,
                over: 0.3,
                ..Theme::Dark.streets()
            },
        }
    }

    pub fn paint(self) -> Paint {
        self.pick(
            Paint {
                land: [0.082, 0.094, 0.118],
                ink: [0.86, 0.91, 1.0],
                halo: [0.02, 0.03, 0.05],
                road: [0.72, 0.66, 0.56],
                site: [0.62, 0.68, 0.78],
                current_site: [1.0, 1.0, 1.0],
                measure: [0.36, 0.74, 1.0],
                rotation: [0.95, 0.68, 1.0],
                fire: [1.0, 0.36, 0.13],
                fire_core: [1.0, 0.86, 0.6],
                night: [0.0, 0.004, 0.02, 0.62],
                day: [0.9, 0.93, 1.0, 0.07],
                sunrise: [1.0, 0.91, 0.64],
                sunset: [1.0, 0.56, 0.3],
            },
            Paint {
                land: [1.0, 1.0, 1.0],
                ink: [0.16, 0.21, 0.29],
                halo: [1.0, 1.0, 1.0],
                road: [0.62, 0.44, 0.2],
                site: [0.36, 0.42, 0.52],
                current_site: [0.06, 0.08, 0.12],
                measure: [0.05, 0.36, 0.86],
                rotation: [0.52, 0.08, 0.72],
                fire: [0.84, 0.2, 0.02],
                fire_core: [1.0, 0.88, 0.66],
                night: [0.13, 0.17, 0.36, 0.36],
                day: [1.0, 1.0, 1.0, 0.0],
                sunrise: [0.86, 0.66, 0.1],
                sunset: [0.88, 0.36, 0.08],
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_forecasts_words_are_legible_on_every_map_good_news_or_bad() {
        let light = |c: Color| 0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b + 0.05;
        for t in [Theme::Dark, Theme::Light, Theme::Satellite] {
            for (what, words) in [("violet", t.forecast_ink()), ("amber", t.amber())] {
                let (a, b) = (light(words), light(t.surface()));
                let contrast = a.max(b) / a.min(b);
                assert!(contrast >= 4.5, "{what} on {t:?}: {contrast:.1}");
            }
        }
    }
}
