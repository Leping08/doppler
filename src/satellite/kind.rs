//! The kinds of cloud picture: what each measures, and how it's coloured.

use serde::{Deserialize, Serialize};

use crate::theme::Theme;
use crate::units::Units;

/// Codes that aren't measurements. The rest run from [`FIRST`] to 255.
pub const NO_DATA: u8 = 0;
/// The sun is too low for a visible picture.
pub const DARK: u8 = 1;
const FIRST: f32 = 2.0;
const STEPS: f32 = 253.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// Channel 13, which sees how cold cloud tops are, day and night.
    #[default]
    Infrared,
    /// Channel 9, which sees moisture a few miles up.
    WaterVapor,
    /// Channel 2, which sees sunlight, four times finer than the rest.
    Visible,
}

/// A measurement and its sRGB colour, with straight alpha: degrees Celsius, or the share of sunlight
/// sent back.
type Stop = (f32, [u8; 4]);

impl Kind {
    pub const ALL: [Kind; 3] = [Kind::Infrared, Kind::WaterVapor, Kind::Visible];

    pub fn name(self) -> &'static str {
        match self {
            Kind::Infrared => "Infrared",
            Kind::WaterVapor => "Water vapor",
            Kind::Visible => "Visible",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Kind::Infrared => Kind::WaterVapor,
            Kind::WaterVapor => Kind::Visible,
            Kind::Visible => Kind::Infrared,
        }
    }

    /// The satellite's channel.
    pub fn channel(self) -> u8 {
        match self {
            Kind::Infrared => 13,
            Kind::WaterVapor => 9,
            Kind::Visible => 2,
        }
    }

    /// The measurements at the first code and the last, so that a higher code is always more cloud.
    fn span(self) -> (f32, f32) {
        match self {
            Kind::Infrared => (50.0, -100.0),
            Kind::WaterVapor => (10.0, -90.0),
            // As square roots, which keep more steps for the dim end, as eyes do.
            Kind::Visible => (0.0, 1.1),
        }
    }

    pub fn code(self, value: f32) -> u8 {
        let (first, last) = self.span();
        let value = if self == Kind::Visible { value.max(0.0).sqrt() } else { value };
        (FIRST + ((value - first) / (last - first)).clamp(0.0, 1.0) * STEPS).round() as u8
    }

    fn value(self, code: f32) -> f32 {
        let (first, last) = self.span();
        let value = first + (code - FIRST).max(0.0) / STEPS * (last - first);
        if self == Kind::Visible { value * value } else { value }
    }

    /// Radar owns the bright colours. These stay grey, with a quiet blue for the coldest tops and a
    /// quiet brown for dry air, so that neither passes for an echo.
    fn stops(self, theme: Theme) -> &'static [Stop] {
        match (self, theme) {
            // Clear, cold ground can be -20 C, so what's warmer than that stays faint.
            (Kind::Infrared, Theme::Dark | Theme::Satellite) => &[
                (18.0, [120, 132, 150, 0]),
                (5.0, [124, 136, 154, 26]),
                (-5.0, [128, 140, 158, 58]),
                (-20.0, [150, 161, 178, 110]),
                (-38.0, [190, 199, 212, 176]),
                (-52.0, [232, 237, 244, 214]),
                (-58.0, [206, 220, 238, 222]),
                (-66.0, [128, 160, 204, 230]),
                (-76.0, [66, 92, 150, 238]),
                (-88.0, [30, 38, 84, 244]),
            ],
            (Kind::Infrared, Theme::Light) => &[
                (18.0, [150, 156, 166, 0]),
                (5.0, [148, 154, 165, 26]),
                (-5.0, [146, 153, 165, 58]),
                (-20.0, [134, 142, 156, 104]),
                (-38.0, [116, 126, 143, 160]),
                (-52.0, [98, 110, 130, 196]),
                (-58.0, [84, 104, 138, 206]),
                (-66.0, [62, 88, 142, 218]),
                (-76.0, [38, 58, 116, 230]),
                (-88.0, [20, 26, 66, 240]),
            ],
            (Kind::WaterVapor, Theme::Dark | Theme::Satellite) => &[
                (-2.0, [104, 74, 50, 236]),
                (-12.0, [70, 55, 46, 230]),
                (-20.0, [40, 42, 50, 226]),
                (-30.0, [84, 94, 110, 226]),
                (-42.0, [158, 170, 188, 230]),
                (-54.0, [226, 232, 240, 236]),
                (-64.0, [128, 160, 204, 240]),
                (-78.0, [50, 70, 128, 244]),
            ],
            (Kind::WaterVapor, Theme::Light) => &[
                (-2.0, [176, 142, 110, 236]),
                (-12.0, [206, 186, 164, 230]),
                (-20.0, [236, 232, 226, 226]),
                (-30.0, [200, 207, 217, 226]),
                (-42.0, [152, 163, 180, 230]),
                (-54.0, [108, 122, 146, 236]),
                (-64.0, [66, 90, 142, 240]),
                (-78.0, [32, 44, 96, 244]),
            ],
            (Kind::Visible, Theme::Dark | Theme::Satellite) => &[
                (0.0, [10, 13, 18, 240]),
                (0.06, [30, 34, 41, 240]),
                (0.15, [62, 67, 75, 242]),
                (0.35, [122, 128, 137, 246]),
                (0.65, [186, 191, 199, 250]),
                (1.0, [230, 233, 238, 252]),
            ],
            (Kind::Visible, Theme::Light) => &[
                (0.0, [96, 108, 124, 240]),
                (0.06, [122, 132, 145, 240]),
                (0.15, [152, 160, 171, 242]),
                (0.35, [198, 203, 211, 246]),
                (0.65, [236, 238, 242, 250]),
                (1.0, [255, 255, 255, 252]),
            ],
        }
    }

    pub fn color(self, theme: Theme, value: f32) -> [u8; 4] {
        // Temperatures are listed from warm to cold.
        let along = |v: f32| if self == Kind::Visible { v } else { -v };
        let stops = self.stops(theme);
        let next = stops.partition_point(|s| along(s.0) <= along(value));
        let (Some(&(lo, a)), Some(&(hi, b))) = (stops.get(next.wrapping_sub(1)), stops.get(next)) else { return stops[next.min(stops.len() - 1)].1 };
        let t = (value - lo) / (hi - lo);
        std::array::from_fn(|i| (a[i] as f32 + (b[i] as f32 - a[i] as f32) * t).round() as u8)
    }

    /// Each code's colour.
    pub fn table(self, theme: Theme) -> [[u8; 4]; 256] {
        std::array::from_fn(|code| self.color(theme, self.value(code as f32)))
    }

    /// The measurements at the ends of the key. A visible picture needs none.
    pub fn key(self) -> Option<(f32, f32)> {
        match self {
            Kind::Infrared => Some((5.0, -85.0)),
            Kind::WaterVapor => Some((-2.0, -75.0)),
            Kind::Visible => None,
        }
    }

    /// Where a code falls along the key, from 0 to 1.
    pub fn along_key(self, code: u8) -> Option<f32> {
        let (from, to) = self.key().filter(|_| code > DARK)?;
        Some(((self.value(code as f32) - from) / (to - from)).clamp(0.0, 1.0))
    }

    /// The key's marks: where each is, in degrees Celsius, and what it says. For infrared they're the
    /// temperatures of cloud tops.
    pub fn marks(self, units: Units) -> Vec<(f32, String)> {
        match self {
            Kind::Infrared => [0.0, -20.0, -40.0, -60.0, -80.0].map(|c| (c, units.temperature(c as f64))).into(),
            Kind::WaterVapor => vec![(-8.0, "Dry".into()), (-37.0, "Moist".into()), (-65.0, "High cloud".into())],
            Kind::Visible => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_keep_measurements_and_never_pass_for_missing_ones() {
        for kind in Kind::ALL {
            let step = if kind == Kind::Visible { 0.009 } else { 0.6 };
            let values: &[f32] = if kind == Kind::Visible { &[0.001, 0.05, 0.3, 0.9, 1.2] } else { &[5.0, -20.0, -55.0, -85.0] };
            for &value in values {
                let back = kind.value(kind.code(value) as f32);
                assert!((back - value).abs() < step, "{kind:?} {value} came back as {back}");
            }
            for wild in [-1e9, 1e9, -300.0, 300.0] {
                assert!(kind.code(wild) > DARK);
            }
        }
        assert!(Kind::Infrared.code(-70.0) > Kind::Infrared.code(10.0), "colder is higher");
    }

    #[test]
    fn colours_run_smoothly_and_warm_ground_is_clear() {
        for (kind, theme) in Kind::ALL.into_iter().flat_map(|k| [(k, Theme::Dark), (k, Theme::Light)]) {
            let table = kind.table(theme);
            for pair in table[2..].windows(2) {
                assert!((0..4).all(|i| pair[0][i].abs_diff(pair[1][i]) < 12), "{kind:?} {theme:?} {pair:?}");
            }
            assert_eq!(kind.color(theme, 1e6), kind.table(theme)[if kind == Kind::Visible { 255 } else { 2 }]);
        }
        assert_eq!(Kind::Infrared.color(Theme::Dark, 25.0)[3], 0);
    }

    /// Radar's colours are vivid. A cloud's never are, whatever the picture.
    #[test]
    fn no_cloud_is_as_vivid_as_an_echo() {
        for (kind, theme) in Kind::ALL.into_iter().flat_map(|k| [(k, Theme::Dark), (k, Theme::Light)]) {
            for [r, g, b, _] in kind.table(theme) {
                let (low, high) = (r.min(g).min(b), r.max(g).max(b));
                assert!(high - low <= 90, "{kind:?} {theme:?}: {r} {g} {b}");
                assert!(g <= r.max(b), "{kind:?} {theme:?}: green is rain");
            }
        }
    }
}
