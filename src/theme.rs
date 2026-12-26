//! The dark and light looks, shared by the controls and the map.

use rune::{Color, ColorScheme};
use serde::{Deserialize, Serialize};

/// The look the user chose.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Appearance {
    #[default]
    Dark,
    Light,
    /// Whatever macOS is.
    System,
}

impl Appearance {
    pub fn theme(self, system_dark: bool) -> Theme {
        match self {
            Appearance::Dark => Theme::Dark,
            Appearance::Light => Theme::Light,
            Appearance::System => if system_dark { Theme::Dark } else { Theme::Light },
        }
    }

    pub fn scheme(self) -> ColorScheme {
        match self {
            Appearance::Dark => ColorScheme::Dark,
            Appearance::Light => ColorScheme::Light,
            Appearance::System => ColorScheme::System,
        }
    }
}

/// Whether macOS looks dark, for the first frame. The windows say from then on.
#[cfg(target_os = "macos")]
pub fn system_dark() -> bool {
    use objc2_foundation::{NSUserDefaults, ns_string};
    NSUserDefaults::standardUserDefaults().stringForKey(ns_string!("AppleInterfaceStyle")).is_some_and(|style| style.to_string() == "Dark")
}

#[cfg(not(target_os = "macos"))]
pub fn system_dark() -> bool {
    true
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Theme {
    Dark,
    Light,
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
    /// The coldest cloud tops, and how strongly they show.
    pub cloud: [f32; 4],
    /// Laid over land and water where it's fully night, and where it's day.
    pub night: [f32; 4],
    pub day: [f32; 4],
    /// The line where the sun is rising, and where it's setting.
    pub sunrise: [f32; 3],
    pub sunset: [f32; 3],
}

impl Theme {
    fn pick<T>(self, dark: T, light: T) -> T {
        match self {
            Theme::Dark => dark,
            Theme::Light => light,
        }
    }

    /// The look that isn't this one, chosen outright.
    pub fn other(self) -> Appearance {
        self.pick(Appearance::Light, Appearance::Dark)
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

    /// Temperatures at weather stations.
    pub fn warm(self) -> Color {
        Color::srgb(self.pick(0xffb09c, 0xb02a1a))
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

    // ---- the map

    pub fn water(self) -> Color {
        Color::srgb(self.pick(0x0b0e14, 0xdbe5ee))
    }

    /// Set behind the names of places.
    pub fn name_halo(self) -> Color {
        self.pick(Color::srgb(0x0a0d12).alpha(0.72), Color::srgb(0xffffff).alpha(0.85))
    }

    /// Counties' names: quieter than towns, and solid so that echoes don't tint them.
    pub fn county(self) -> Color {
        Color::srgb(self.pick(0xa9b1be, 0x4d5662))
    }

    /// Behind an interstate's number.
    pub fn shield(self) -> Color {
        Color::srgb(self.pick(0x34539a, 0x3c62ad))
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
                cloud: [0.74, 0.8, 0.9, 0.36],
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
                cloud: [0.47, 0.46, 0.47, 0.36],
                night: [0.13, 0.17, 0.36, 0.36],
                day: [1.0, 1.0, 1.0, 0.0],
                sunrise: [0.86, 0.66, 0.1],
                sunset: [0.88, 0.36, 0.08],
            },
        )
    }
}
