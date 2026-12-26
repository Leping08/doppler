//! The kinds of cloud picture: what each measures, and how it's coloured.

use serde::{Deserialize, Serialize};

use crate::theme::Theme;
use crate::units::Units;

/// Codes that aren't measurements. The rest run from [`FIRST`] to a scale's last.
pub const NO_DATA: u16 = 0;
/// The sun is too low for a visible picture.
pub const DARK: u16 = 1;
const FIRST: f32 = 2.0;

/// What a pixel's code stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scale {
    /// How cold a cloud's top is, or the ground where it's clear.
    Tops,
    /// How cold the moist air a few miles up is.
    Vapor,
    /// The share of sunlight sent back.
    Light,
}

impl Scale {
    /// The measurements at the first code and the last, so that a higher code is always more cloud.
    fn span(self) -> (f32, f32) {
        match self {
            Scale::Tops => (50.0, -100.0),
            Scale::Vapor => (10.0, -90.0),
            // As square roots, which keep more steps for the dim end, as eyes do.
            Scale::Light => (0.0, 1.1),
        }
    }

    /// Light fits a byte. Half of all neighbouring pixels in cloud are less than 0.6 degrees apart,
    /// which is all a byte could tell, so temperatures have steps of 0.04, finer than the satellite's own.
    pub fn last(self) -> u16 {
        if self == Scale::Light { 255 } else { 4095 }
    }

    pub fn code(self, value: f32) -> u16 {
        let (first, last) = self.span();
        let value = if self == Scale::Light { value.max(0.0).sqrt() } else { value };
        (FIRST + ((value - first) / (last - first)).clamp(0.0, 1.0) * (self.last() as f32 - FIRST)).round() as u16
    }

    /// The measurement a share of the way from the first code to the last.
    fn at(self, share: f32) -> f32 {
        let (first, last) = self.span();
        let value = first + share.clamp(0.0, 1.0) * (last - first);
        if self == Scale::Light { value * value } else { value }
    }

    fn value(self, code: u16) -> f32 {
        self.at((code as f32 - FIRST) / (self.last() as f32 - FIRST))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// Channel 13, which sees how cold cloud tops are, day and night.
    #[default]
    Infrared,
    /// Channel 9, which sees moisture a few miles up.
    WaterVapor,
    /// Infrared's colours on the visible picture's detail. Forecasters call it a sandwich.
    StormTops,
    /// Channels 1, 2 and 3 together, much as an eye up there would see it.
    TrueColor,
    /// Channel 2, which sees sunlight, four times finer than infrared.
    Visible,
}

/// A measurement and its sRGB colour, with straight alpha: degrees Celsius, or the share of sunlight
/// sent back.
type Stop = (f32, [u8; 4]);

/// How many colours a table has across, and its rows: the picture's own, infrared's for the night, and
/// what tints storm tops.
pub const COLORS: usize = 1024;
pub const ROWS: usize = 3;

impl Kind {
    pub const ALL: [Kind; 5] = [Kind::Infrared, Kind::WaterVapor, Kind::StormTops, Kind::TrueColor, Kind::Visible];

    pub fn name(self) -> &'static str {
        match self {
            Kind::Infrared => "Infrared",
            Kind::WaterVapor => "Water vapor",
            Kind::StormTops => "Storm tops",
            Kind::TrueColor => "True color",
            Kind::Visible => "Visible",
        }
    }

    pub fn next(self) -> Self {
        let at = Self::ALL.iter().position(|k| *k == self).unwrap_or(0);
        Self::ALL[(at + 1) % Self::ALL.len()]
    }

    /// What its finest pixels measure.
    pub fn scale(self) -> Scale {
        match self {
            Kind::Infrared => Scale::Tops,
            Kind::WaterVapor => Scale::Vapor,
            Kind::StormTops | Kind::TrueColor | Kind::Visible => Scale::Light,
        }
    }

    pub fn needs_sun(self) -> bool {
        self.scale() == Scale::Light
    }

    /// It has infrared to show where the sun is down.
    pub fn has_night(self) -> bool {
        matches!(self, Kind::StormTops | Kind::TrueColor)
    }

    /// Radar owns the bright colours, and blue, which is light rain. These stay grey, with quiet mauves and
    /// tans for the coldest tops and a quiet brown for dry air, so that none passes for an echo or hides one.
    /// Where the greys run out they turn back from light to dark, and then again, so that a few degrees
    /// always show.
    fn stops(self, theme: Theme) -> &'static [Stop] {
        match (self, theme) {
            (Kind::Infrared, Theme::Dark) => &[
                (35.0, [12, 15, 20, 150]),
                (18.0, [27, 31, 38, 170]),
                (8.0, [52, 57, 65, 196]),
                (-2.0, [88, 94, 103, 216]),
                (-12.0, [120, 126, 135, 228]),
                (-24.0, [160, 166, 174, 238]),
                (-34.0, [198, 203, 210, 244]),
                (-42.0, [234, 237, 242, 248]),
                (-50.0, [190, 166, 194, 250]),
                (-56.0, [146, 110, 150, 250]),
                (-62.0, [94, 58, 96, 250]),
                (-66.0, [124, 78, 92, 250]),
                (-72.0, [190, 144, 132, 250]),
                (-78.0, [244, 226, 212, 250]),
                (-84.0, [140, 116, 98, 250]),
                (-92.0, [44, 36, 32, 250]),
            ],
            // Clear ground lets the photo show.
            (Kind::Infrared, Theme::Satellite) => &[
                (24.0, [120, 126, 136, 0]),
                (12.0, [132, 138, 148, 40]),
                (4.0, [142, 148, 157, 92]),
                (-6.0, [152, 158, 167, 148]),
                (-16.0, [168, 174, 182, 192]),
                (-26.0, [186, 191, 199, 220]),
                (-34.0, [206, 211, 218, 238]),
                (-42.0, [236, 239, 244, 246]),
                (-50.0, [190, 166, 194, 248]),
                (-56.0, [146, 110, 150, 250]),
                (-62.0, [94, 58, 96, 250]),
                (-66.0, [124, 78, 92, 250]),
                (-72.0, [190, 144, 132, 250]),
                (-78.0, [244, 226, 212, 250]),
                (-84.0, [140, 116, 98, 250]),
                (-92.0, [44, 36, 32, 250]),
            ],
            (Kind::Infrared, Theme::Light) => &[
                (35.0, [250, 251, 252, 150]),
                (18.0, [238, 240, 243, 170]),
                (8.0, [216, 220, 225, 196]),
                (-2.0, [190, 195, 203, 216]),
                (-12.0, [164, 170, 180, 228]),
                (-24.0, [132, 139, 151, 238]),
                (-34.0, [102, 109, 122, 244]),
                (-42.0, [74, 81, 95, 248]),
                (-50.0, [172, 148, 176, 250]),
                (-56.0, [146, 110, 150, 250]),
                (-62.0, [90, 54, 92, 250]),
                (-66.0, [120, 76, 90, 250]),
                (-72.0, [186, 142, 130, 250]),
                (-78.0, [242, 224, 210, 250]),
                (-84.0, [140, 116, 98, 250]),
                (-92.0, [44, 36, 32, 250]),
            ],
            (Kind::WaterVapor, Theme::Dark | Theme::Satellite) => &[
                (4.0, [156, 114, 80, 240]),
                (-8.0, [118, 84, 58, 238]),
                (-16.0, [68, 51, 42, 236]),
                (-22.0, [24, 25, 31, 236]),
                (-28.0, [60, 66, 78, 236]),
                (-36.0, [116, 125, 140, 238]),
                (-44.0, [176, 185, 198, 240]),
                (-52.0, [234, 238, 244, 244]),
                (-59.0, [192, 168, 196, 246]),
                (-66.0, [138, 104, 142, 248]),
                (-72.0, [90, 56, 92, 250]),
                (-80.0, [188, 146, 138, 250]),
            ],
            (Kind::WaterVapor, Theme::Light) => &[
                (4.0, [150, 112, 78, 240]),
                (-8.0, [184, 150, 118, 238]),
                (-16.0, [218, 200, 180, 236]),
                (-22.0, [246, 244, 240, 236]),
                (-28.0, [214, 219, 227, 236]),
                (-36.0, [168, 177, 191, 238]),
                (-44.0, [120, 131, 149, 240]),
                (-52.0, [74, 85, 106, 244]),
                (-59.0, [172, 148, 176, 246]),
                (-66.0, [130, 96, 134, 248]),
                (-72.0, [84, 52, 86, 250]),
                (-80.0, [182, 142, 134, 250]),
            ],
            (Kind::Visible | Kind::StormTops, Theme::Dark | Theme::Satellite) => &[
                (0.0, [10, 13, 18, 240]),
                (0.06, [30, 34, 41, 240]),
                (0.15, [62, 67, 75, 242]),
                (0.35, [122, 128, 137, 246]),
                (0.65, [186, 191, 199, 250]),
                (1.0, [230, 233, 238, 252]),
            ],
            (Kind::Visible | Kind::StormTops, Theme::Light) => &[
                (0.0, [96, 108, 124, 240]),
                (0.06, [122, 132, 145, 240]),
                (0.15, [152, 160, 171, 242]),
                (0.35, [198, 203, 211, 246]),
                (0.65, [236, 238, 242, 250]),
                (1.0, [255, 255, 255, 252]),
            ],
            // Each of red, green and blue goes through these alone, so they have no colour of their own.
            (Kind::TrueColor, Theme::Dark | Theme::Satellite) => &[
                (0.0, [8, 8, 8, 246]),
                (0.03, [32, 32, 32, 246]),
                (0.08, [62, 62, 62, 246]),
                (0.16, [92, 92, 92, 248]),
                (0.35, [138, 138, 138, 250]),
                (0.65, [192, 192, 192, 252]),
                (1.0, [234, 234, 234, 252]),
            ],
            (Kind::TrueColor, Theme::Light) => &[
                (0.0, [72, 72, 72, 246]),
                (0.03, [98, 98, 98, 246]),
                (0.08, [126, 126, 126, 246]),
                (0.16, [154, 154, 154, 248]),
                (0.35, [194, 194, 194, 250]),
                (0.65, [234, 234, 234, 252]),
                (1.0, [255, 255, 255, 252]),
            ],
        }
    }

    pub fn color(self, theme: Theme, value: f32) -> [u8; 4] {
        blend(self.stops(theme), value)
    }

    /// Every colour the shader needs, a row after another, each from its scale's first code to its last.
    pub fn table(self, theme: Theme) -> Vec<[u8; 4]> {
        let share = |i: usize| i as f32 / (COLORS - 1) as f32;
        let row = |of: &dyn Fn(f32) -> [u8; 4]| (0..COLORS).map(|i| of(share(i))).collect::<Vec<_>>();
        [
            row(&|s| self.color(theme, self.scale().at(s))),
            row(&|s| Kind::Infrared.color(theme, Scale::Tops.at(s))),
            row(&|s| blend(TINTS, Scale::Tops.at(s))),
        ]
        .concat()
    }

    /// The colour at a measurement on the key.
    pub fn key_color(self, theme: Theme, value: f32) -> [u8; 4] {
        if self != Kind::StormTops {
            return self.color(theme, value);
        }
        // As on a bright cloud.
        let ([r, g, b, a], cloud) = (blend(TINTS, value), self.color(theme, 0.8));
        let mix = |tint: u8, plain: u8| (plain as f32 + (tint as f32 - plain as f32) * a as f32 / 255.0) as u8;
        [mix(r, cloud[0]), mix(g, cloud[1]), mix(b, cloud[2]), 255]
    }

    /// The measurements at the ends of the key. A picture that looks like clouds needs none.
    pub fn key(self) -> Option<(f32, f32)> {
        match self {
            Kind::Infrared => Some((20.0, -90.0)),
            Kind::WaterVapor => Some((0.0, -80.0)),
            Kind::StormTops => Some((-15.0, -90.0)),
            Kind::TrueColor | Kind::Visible => None,
        }
    }

    /// The scale its key is in.
    pub fn key_scale(self) -> Scale {
        if self == Kind::WaterVapor { Scale::Vapor } else { Scale::Tops }
    }

    /// Where a code of the key's scale falls along the key, from 0 to 1.
    pub fn along_key(self, code: u16) -> Option<f32> {
        let (from, to) = self.key().filter(|_| code > DARK)?;
        Some(((self.key_scale().value(code) - from) / (to - from)).clamp(0.0, 1.0))
    }

    /// The key's marks: where each is, in degrees Celsius, and what it says. For infrared they're the
    /// temperatures of cloud tops.
    pub fn marks(self, units: Units) -> Vec<(f32, String)> {
        let temperatures = |at: &[f32]| at.iter().map(|&c| (c, units.temperature(c as f64))).collect();
        match self {
            Kind::Infrared => temperatures(&[10.0, -10.0, -30.0, -50.0, -70.0]),
            Kind::StormTops => temperatures(&[-20.0, -40.0, -60.0, -80.0]),
            Kind::WaterVapor => vec![(-8.0, "Dry".into()), (-38.0, "Moist".into()), (-66.0, "High cloud".into())],
            Kind::TrueColor | Kind::Visible => Vec::new(),
        }
    }
}

/// What storm tops are tinted, by temperature, and how strongly. Clouds warmer than these keep the
/// visible picture's grey.
const TINTS: &[Stop] = &[
    (-20.0, [234, 236, 240, 0]),
    (-32.0, [218, 204, 222, 120]),
    (-44.0, [186, 154, 190, 200]),
    (-54.0, [146, 108, 152, 222]),
    (-62.0, [128, 82, 108, 230]),
    (-70.0, [192, 138, 126, 230]),
    (-78.0, [244, 218, 194, 230]),
    (-88.0, [150, 118, 92, 235]),
];

/// The colour at a value, blended between the stops on either side.
fn blend(stops: &[Stop], value: f32) -> [u8; 4] {
    // Temperatures are listed from warm to cold, and light from dim to bright.
    let along = |v: f32| if stops[0].0 < stops[1].0 { v } else { -v };
    let next = stops.partition_point(|s| along(s.0) <= along(value));
    let (Some(&(lo, a)), Some(&(hi, b))) = (stops.get(next.wrapping_sub(1)), stops.get(next)) else { return stops[next.min(stops.len() - 1)].1 };
    let t = (value - lo) / (hi - lo);
    std::array::from_fn(|i| (a[i] as f32 + (b[i] as f32 - a[i] as f32) * t).round() as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    const THEMES: [Theme; 3] = [Theme::Dark, Theme::Light, Theme::Satellite];

    #[test]
    fn codes_keep_measurements_and_never_pass_for_missing_ones() {
        for (scale, step, values) in [
            (Scale::Tops, 0.04, [5.0, -20.0, -55.0, -85.0]),
            (Scale::Vapor, 0.04, [5.0, -20.0, -55.0, -85.0]),
            (Scale::Light, 0.009, [0.001, 0.05, 0.3, 0.9]),
        ] {
            for value in values {
                let back = scale.value(scale.code(value));
                assert!((back - value).abs() < step, "{scale:?} {value} came back as {back}");
            }
            for wild in [-1e9, 1e9, -300.0, 300.0] {
                assert!((DARK + 1..=scale.last()).contains(&scale.code(wild)));
            }
        }
        assert!(Scale::Light.last() <= u8::MAX as u16, "it's kept in bytes");
        assert!(Scale::Tops.code(-70.0) > Scale::Tops.code(10.0), "colder is higher");
    }

    #[test]
    fn colours_run_smoothly_and_clear_ground_shows_a_photo() {
        for (kind, theme) in Kind::ALL.into_iter().flat_map(|k| THEMES.map(|t| (k, t))) {
            let table = kind.table(theme);
            assert_eq!(table.len(), COLORS * ROWS);
            for pair in table.chunks(COLORS).flat_map(|row| row.windows(2)) {
                assert!((0..4).all(|i| pair[0][i].abs_diff(pair[1][i]) < 5), "{kind:?} {theme:?} {pair:?}");
            }
        }
        assert_eq!(Kind::Infrared.color(Theme::Satellite, 25.0)[3], 0);
    }

    /// Radar's colours are vivid. A cloud's never are, whatever the picture.
    #[test]
    fn no_cloud_is_as_vivid_as_an_echo() {
        for (kind, theme) in Kind::ALL.into_iter().flat_map(|k| THEMES.map(|t| (k, t))) {
            for [r, g, b, _] in kind.table(theme) {
                let (low, high) = (r.min(g).min(b), r.max(g).max(b));
                assert!(high - low <= 90, "{kind:?} {theme:?}: {r} {g} {b}");
                assert!(g <= r.max(b), "{kind:?} {theme:?}: green is rain");
                assert!(b <= r.saturating_add(36), "{kind:?} {theme:?}: {r} {g} {b} is light rain");
            }
        }
    }

    /// Wherever clouds are, three degrees make a difference an eye can see.
    #[test]
    fn a_few_degrees_always_show() {
        let light = |[r, g, b, a]: [u8; 4], under: f32| (0.3 * r as f32 + 0.59 * g as f32 + 0.11 * b as f32) * a as f32 / 255.0 + under * (1.0 - a as f32 / 255.0);
        for theme in [Theme::Dark, Theme::Light] {
            let under = if theme == Theme::Light { 245.0 } else { 26.0 };
            for (kind, from, to) in [(Kind::Infrared, 10, -88), (Kind::WaterVapor, 0, -76)] {
                // Where the brightness turns, a step may straddle the turn.
                let flat = (to..from).filter(|&c| (light(kind.color(theme, c as f32), under) - light(kind.color(theme, c as f32 + 3.0), under)).abs() < 6.0).count();
                assert!(flat <= 14, "{kind:?} {theme:?}: {flat} degrees look the same as their neighbours");
            }
        }
    }

    #[test]
    fn every_kind_comes_round_and_visible_gives_way_to_infrared() {
        let mut kind = Kind::Infrared;
        for _ in 0..Kind::ALL.len() {
            kind = kind.next();
        }
        assert_eq!((kind, Kind::Visible.next()), (Kind::Infrared, Kind::Infrared));
    }
}
