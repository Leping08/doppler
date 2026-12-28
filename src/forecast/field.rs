//! What a forecast can show. Every model's fields are in the same units and colours, so that one can be set
//! against another.

mod colors;

pub use colors::{COLORS, SNOW_BANDS};

use serde::{Deserialize, Serialize};

use super::ensemble::{self, Chance, Spread, View};
use crate::rainfall::MM_PER_INCH;
use crate::units::Units;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Field {
    /// What a radar would see 1 km above the ground, in dBZ.
    #[default]
    Radar,
    /// How fast rain and snow fall, in millimetres of water an hour: the average since the step before.
    Rate,
    /// All that falls from the start of the run, in millimetres of water. Snow counts as the water in it.
    Precipitation,
    /// How deep the snow that falls from the start of the run would lie, in millimetres.
    Snowfall,
    /// In degrees Celsius, 2 m up, as are dew points.
    Temperature,
    DewPoint,
    /// In m/s, 10 m up, with the bearing it blows from.
    Wind,
    /// In m/s.
    Gusts,
    /// In hPa, as it would be at sea level.
    Pressure,
    /// The energy a storm could draw on, in J/kg, for air rising from the ground.
    Cape,
    /// How hard storms' updrafts turn 2 to 5 km up, in m²/s²: the most since the hour before.
    Helicity,
    /// Smoke in the air people breathe, 8 m up, in micrograms per cubic metre. Only its fine particles, and only from fires.
    Smoke,
    /// All the smoke from the ground to the top of the sky, in milligrams over each square metre.
    SmokeOverhead,
    /// The wind at 250 mb, about 10 km up, in m/s and with the bearing it blows from.
    JetStream,
    /// How fast the air turns on the spot at 500 mb, about 5.5 km up, in hundred-thousandths a second: relative vorticity, without
    /// the earth's own turning. Against the clock is more than nought.
    Spin,
    /// In degrees Celsius at 850 mb, about 1.5 km up, with the bearing the wind there blows from.
    TemperatureAloft,
    /// All the water in the air from the ground to the top of the sky but for clouds' own, in millimetres if it all fell.
    Moisture,
    /// How far many forecasts of one of these disagree. Only an ensemble has them.
    Spread(Spread),
    /// How many in a hundred of them have something.
    Chance(Chance),
}

/// What fields are listed under.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Falling,
    Temperature,
    Wind,
    Storms,
    UpperAir,
    Smoke,
}

impl Group {
    pub const ALL: [Group; 6] = [Group::Falling, Group::Temperature, Group::Wind, Group::Storms, Group::UpperAir, Group::Smoke];

    pub fn name(self) -> &'static str {
        match self {
            Group::Falling => "Rain and snow",
            Group::Temperature => "Temperature",
            Group::Wind => "Wind and pressure",
            Group::Storms => "Storms",
            Group::UpperAir => "Upper air",
            Group::Smoke => "Smoke",
        }
    }
}

/// What reaches the ground.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Rain,
    Snow,
    /// Ice pellets or freezing rain, or more than one kind at once.
    Mix,
}

impl Kind {
    pub const ALL: [Kind; 3] = [Kind::Rain, Kind::Snow, Kind::Mix];

    pub fn name(self) -> &'static str {
        match self {
            Kind::Rain => "Rain",
            Kind::Snow => "Snow",
            Kind::Mix => "Ice or mix",
        }
    }
}

/// How a field's values are kept: 0 is no data, and the rest are even steps from one value to another, or of
/// their logarithm. The top two bits hold the [`Kind`], if the model gives one.
#[derive(Clone, Copy)]
struct Scale {
    least: f32,
    most: f32,
    /// Amounts below this take even steps, and those above it steps of an even ratio.
    knee: Option<f32>,
}

const KIND_SHIFT: u32 = 14;
const VALUE_BITS: u16 = (1 << KIND_SHIFT) - 1;
/// Steps between the least value and the most.
const STEPS: f32 = (VALUE_BITS - 1) as f32;

/// Less smoke than this isn't worth a word, near the ground and overhead. The models have a trace of it nearly everywhere.
pub const LITTLE_SMOKE: f32 = 1.0;
pub const LITTLE_OVERHEAD: f32 = 5.0;

/// Air that turns no faster than this either way isn't worth a word.
pub const LITTLE_SPIN: f32 = 3.0;

/// Less than this many millimetres an hour is dry. ECMWF's totals are rounded to steps of up to half a millimetre, so
/// what fell in six hours can't be told more finely.
pub const DRY_RATE: f32 = 0.1;

/// Where each of EPA's categories for fine particles begins, in micrograms per cubic metre, and its name: Table 2 in 40 CFR part
/// 58, appendix G, as it has been since May 2024. They're for an average over 24 hours, and for particles of every kind.
const EPA_STEPS: [(f64, &str); 6] =
    [(0.0, "Good"), (9.1, "Moderate"), (35.5, "Unhealthy for sensitive groups"), (55.5, "Unhealthy"), (125.5, "Very unhealthy"), (225.5, "Hazardous")];

impl Field {
    pub const ALL: [Field; 35] = [
        Field::Radar,
        Field::Rate,
        Field::Precipitation,
        Field::Snowfall,
        Field::Temperature,
        Field::DewPoint,
        Field::Wind,
        Field::Gusts,
        Field::Pressure,
        Field::Cape,
        Field::Helicity,
        Field::Smoke,
        Field::SmokeOverhead,
        Field::JetStream,
        Field::Spin,
        Field::TemperatureAloft,
        Field::Moisture,
        Field::Spread(Spread::Temperature),
        Field::Spread(Spread::DewPoint),
        Field::Spread(Spread::Wind),
        Field::Spread(Spread::Gusts),
        Field::Spread(Spread::Pressure),
        Field::Spread(Spread::Cape),
        Field::Spread(Spread::JetStream),
        Field::Spread(Spread::TemperatureAloft),
        Field::Spread(Spread::Moisture),
        Field::Chance(Chance::Rain10Mm),
        Field::Chance(Chance::RainHalfInch),
        Field::Chance(Chance::RainInch),
        Field::Chance(Chance::RainTwoInches),
        Field::Chance(Chance::SnowInch),
        Field::Chance(Chance::SnowThreeInches),
        Field::Chance(Chance::Freezing),
        Field::Chance(Chance::Gusts15),
        Field::Chance(Chance::Gusts25),
    ];

    /// Which of the three ways to look at many forecasts it is. A single forecast has only the first.
    pub fn view(self) -> View {
        match self {
            Field::Spread(_) => View::Disagreement,
            Field::Chance(_) => View::Chance,
            _ => View::Average,
        }
    }

    /// The nearest thing to it that a single forecast can have.
    pub fn plain(self) -> Self {
        match self {
            Field::Spread(spread) => spread.of(),
            Field::Chance(Chance::SnowInch | Chance::SnowThreeInches) => Field::Snowfall,
            Field::Chance(Chance::Freezing) => Field::Temperature,
            Field::Chance(Chance::Gusts15 | Chance::Gusts25) => Field::Gusts,
            Field::Chance(_) => Field::Precipitation,
            plain => plain,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Field::Radar => "Simulated radar",
            Field::Rate => "Rain and snow",
            Field::Precipitation => "Precipitation",
            Field::Snowfall => "Snowfall",
            Field::Temperature => "Temperature",
            Field::DewPoint => "Dew point",
            Field::Wind => "Wind",
            Field::Gusts => "Wind gusts",
            Field::Pressure => "Pressure",
            Field::Cape => "Storm energy",
            Field::Helicity => "Storm rotation",
            Field::Smoke => "Smoke",
            Field::SmokeOverhead => "Smoke overhead",
            Field::JetStream => "Jet stream",
            Field::Spin => "Spin aloft",
            Field::TemperatureAloft => "Temperature aloft",
            Field::Moisture => "Moisture overhead",
            Field::Spread(spread) => spread.name(),
            Field::Chance(chance) => chance.name(),
        }
    }

    /// For choosing it by.
    pub fn short_name(self) -> &'static str {
        match self {
            Field::Rate => "Rain and snow rate",
            Field::Precipitation => "Total rain",
            Field::Snowfall => "Total snow",
            Field::Gusts => "Gusts",
            other => other.name(),
        }
    }

    pub fn group(self) -> Group {
        match self {
            Field::Radar | Field::Rate | Field::Precipitation | Field::Snowfall => Group::Falling,
            Field::Temperature | Field::DewPoint => Group::Temperature,
            Field::Wind | Field::Gusts | Field::Pressure => Group::Wind,
            Field::Cape | Field::Helicity => Group::Storms,
            Field::JetStream | Field::Spin | Field::TemperatureAloft | Field::Moisture => Group::UpperAir,
            Field::Smoke | Field::SmokeOverhead => Group::Smoke,
            Field::Spread(spread) => spread.of().group(),
            Field::Chance(chance) => chance.group(),
        }
    }

    /// What it is, in a few words.
    pub fn about(self) -> &'static str {
        match self {
            Field::Radar => "Echoes about 1 km up",
            Field::Rate => "How fast it falls",
            Field::Precipitation => "Rain, and water in snow",
            Field::Snowfall => "New snow\u{2019}s depth",
            Field::Temperature => "Near the ground",
            Field::DewPoint => "How humid it is",
            Field::Wind => "Near the ground",
            Field::Gusts => "Strongest gusts",
            Field::Pressure => "At sea level",
            Field::Cape => "Fuel for storms",
            Field::Helicity => "In storms\u{2019} updrafts",
            Field::Smoke => "In the air near the ground",
            Field::SmokeOverhead => "From here to the top of the sky",
            // What forecasters call them.
            Field::JetStream => "250 mb wind, 6 miles up",
            Field::Spin => "Relative vorticity, 500 mb",
            Field::TemperatureAloft => "850 mb, a mile up",
            Field::Moisture => "Precipitable water",
            Field::Spread(_) => "How far they disagree",
            Field::Chance(chance) => chance.about(),
        }
    }

    /// The pressure at the level it's on, if it's on one.
    pub fn level_mb(self) -> Option<f32> {
        match self {
            Field::JetStream => Some(250.0),
            Field::Spin => Some(500.0),
            Field::TemperatureAloft => Some(850.0),
            Field::Spread(spread) => spread.of().level_mb(),
            _ => None,
        }
    }

    /// Its value is a wind's speed.
    pub fn is_wind(self) -> bool {
        matches!(self, Field::Wind | Field::JetStream)
    }

    /// Arrows show which way the wind blows.
    pub fn has_arrows(self) -> bool {
        self.is_wind() || self == Field::TemperatureAloft
    }

    /// Its colours depend on what falls.
    pub fn has_kinds(self) -> bool {
        matches!(self, Field::Radar | Field::Rate)
    }

    /// Adds up from the start of the run, rather than being true at one time.
    pub fn is_total(self) -> bool {
        matches!(self, Field::Precipitation | Field::Snowfall)
    }

    fn scale(self) -> Scale {
        let (least, most, knee) = match self {
            Field::Radar => (-10.0, 85.0, None),
            Field::Rate => (0.0, 300.0, Some(0.5)),
            Field::Precipitation => (0.0, 6553.5, Some(3.0)),
            Field::Snowfall => (0.0, 20_000.0, Some(10.0)),
            Field::Temperature | Field::DewPoint | Field::TemperatureAloft => (-90.0, 65.0, None),
            Field::Wind | Field::Gusts => (0.0, 120.0, None),
            Field::JetStream => (0.0, 150.0, None),
            Field::Spin => (-250.0, 250.0, None),
            Field::Moisture => (0.0, 120.0, None),
            Field::Pressure => (850.0, 1100.0, None),
            Field::Cape => (0.0, 10_000.0, None),
            Field::Helicity => (0.0, 1500.0, None),
            // Beside a large fire there can be a thousand times what's unhealthy.
            Field::Smoke => (0.0, 20_000.0, Some(5.0)),
            Field::SmokeOverhead => (0.0, 20_000.0, Some(10.0)),
            Field::Spread(spread) => (0.0, spread.steps()[7] * 10.0, Some(spread.steps()[0] * 2.0)),
            Field::Chance(_) => (0.0, 100.0, None),
        };
        Scale { least, most, knee }
    }

    /// The values at the ends of the scale that codes run along.
    pub fn ends(self) -> (f32, f32) {
        let Scale { least, most, .. } = self.scale();
        (least, most)
    }

    /// NaN is no data. Anything past the ends of the scale is at them.
    pub fn code(self, value: f32, kind: Option<Kind>) -> u16 {
        if value.is_nan() {
            return 0;
        }
        let kind = kind.map_or(0, |kind| kind as u16 + 1);
        kind << KIND_SHIFT | (1 + (self.along(value) * STEPS).round() as u16)
    }

    /// How far along the scale a value is, from 0 to 1.
    pub fn along(self, value: f32) -> f32 {
        let Scale { least, most, knee } = self.scale();
        let value = value.clamp(least, most);
        match knee {
            Some(knee) => (value / knee).ln_1p() / (most / knee).ln_1p(),
            None => (value - least) / (most - least),
        }
    }

    pub fn read(self, code: u16) -> Option<(f32, Option<Kind>)> {
        let along = (code & VALUE_BITS).checked_sub(1)? as f32 / STEPS;
        let kind = (code >> KIND_SHIFT).checked_sub(1).map(|kind| Kind::ALL[kind as usize]);
        Some((self.value(along), kind))
    }

    /// The value some way along the scale, from 0 to 1.
    fn value(self, along: f32) -> f32 {
        let Scale { least, most, knee } = self.scale();
        match knee {
            Some(knee) => (along * (most / knee).ln_1p()).exp_m1() * knee,
            None => least + along * (most - least),
        }
    }

    // ---- the legend

    /// The values at the ends of the legend. Depths have bands instead.
    pub fn legend(self) -> Option<(f32, f32)> {
        Some(match self {
            Field::Radar => (5.0, 75.0),
            Field::Rate => (0.0, 20.0),
            Field::Precipitation | Field::Snowfall => return None,
            Field::Temperature => (-35.0, 45.0),
            Field::TemperatureAloft => (-35.0, 35.0),
            Field::JetStream => (15.0, 105.0),
            Field::Spin => (-20.0, 50.0),
            Field::Moisture => (0.0, 65.0),
            Field::DewPoint => (-25.0, 28.0),
            Field::Wind | Field::Gusts => (0.0, 50.0),
            Field::Pressure => (970.0, 1050.0),
            Field::Cape => (0.0, 6000.0),
            Field::Helicity => (0.0, 300.0),
            Field::Smoke => (0.0, 500.0),
            Field::SmokeOverhead => (0.0, 2000.0),
            Field::Spread(spread) => (0.0, spread.steps()[7] * 1.4),
            Field::Chance(_) => (0.0, 100.0),
        })
    }

    /// Where a value sits along the legend, from 0 to 1.
    pub fn along_legend(self, value: f32) -> f32 {
        let (lo, hi) = self.legend().unwrap_or(self.ends());
        let along = match self.scale().knee {
            Some(knee) => (value.max(0.0) / knee).ln_1p() / (hi / knee).ln_1p(),
            None => (value - lo) / (hi - lo),
        };
        along.clamp(0.0, 1.0)
    }

    /// The value at a place along the legend.
    pub fn on_legend(self, along: f32) -> f32 {
        let (lo, hi) = self.legend().unwrap_or(self.ends());
        match self.scale().knee {
            Some(knee) => (along * (hi / knee).ln_1p()).exp_m1() * knee,
            None => lo + along * (hi - lo),
        }
    }

    /// The legend's marks, in the user's units: each one's value, and what it says.
    pub fn ticks(self, units: Units) -> Vec<(f32, String)> {
        let whole = |marks: &[f32]| marks.iter().map(|mark| (*mark, mark.to_string())).collect();
        match self {
            Field::Rate => rate_ticks(units),
            // Where EPA's steps begin, to the nearest one.
            Field::Smoke => whole(&[9.0, 35.0, 55.0, 125.0, 225.0]),
            Field::SmokeOverhead => whole(&[10.0, 50.0, 200.0, 500.0, 1000.0]),
            Field::Spread(spread) => spread.ticks(units),
            Field::Chance(_) => whole(&[10.0, 30.0, 50.0, 70.0, 90.0]),
            // To the half inch.
            Field::Moisture if !units.is_metric() => (1..=5).map(|half| ((half as f64 * MM_PER_INCH / 2.0) as f32, (half as f64 / 2.0).to_string())).collect(),
            _ => self.round_ticks(units),
        }
    }

    /// Marks at round numbers, an even way apart.
    fn round_ticks(self, units: Units) -> Vec<(f32, String)> {
        let Some((least, most)) = self.legend() else { return Vec::new() };
        let shown = |value: f32| match self {
            Field::Temperature | Field::DewPoint | Field::TemperatureAloft => units.temperature_number(value as f64),
            Field::Wind | Field::Gusts | Field::JetStream => units.wind_number(value as f64),
            _ => value as f64,
        };
        let (from, to) = (shown(least), shown(most));
        // Longer numbers need more room.
        let count = if to >= 1000.0 { 6.0 } else { 8.0 };
        let step =
            [1.0, 2.0, 5.0, 10.0, 20.0, 50.0, 100.0, 200.0, 500.0, 1000.0, 2000.0].into_iter().find(|step| (to - from) / step <= count).unwrap_or(5000.0);
        let marks = (1..).map(|i| ((from / step).floor() + i as f64) * step).take_while(|mark| *mark < to - step * 0.2);
        let words = |mark: f64| if self == Field::Cape { crate::units::thousands(mark as i64) } else { format!("{mark}") };
        marks.map(|mark| (least + ((mark - from) / (to - from)) as f32 * (most - least), words(mark))).collect()
    }

    /// A value as the user reads it.
    pub fn format(self, value: f32, units: Units) -> String {
        let value = value as f64;
        match self {
            Field::Radar => format!("{value:.0} dBZ"),
            Field::Rate => units.rate(value),
            Field::Precipitation | Field::Moisture => units.rain(value),
            Field::Snowfall => units.snow(value),
            Field::Temperature | Field::DewPoint | Field::TemperatureAloft => units.temperature(value),
            Field::Wind | Field::Gusts | Field::JetStream => units.wind(value),
            Field::Spin => format!("{value:.0} \u{d7} 10\u{207b}\u{2075}/s"),
            Field::Pressure => format!("{value:.0} mb"),
            Field::Cape => format!("{} J/kg", crate::units::thousands((value / 10.0).round() as i64 * 10)),
            Field::Helicity => format!("{value:.0} m\u{b2}/s\u{b2}"),
            Field::Smoke => format!("{} \u{b5}g/m\u{b3}", smoke_number(value)),
            Field::SmokeOverhead => format!("{} mg/m\u{b2}", smoke_number(value)),
            Field::Spread(spread) => spread.format(value as f32, units),
            Field::Chance(_) => ensemble::percent(value as f32),
        }
    }
}

/// Where some of the rate's steps begin, in both units.
fn rate_ticks(units: Units) -> Vec<(f32, String)> {
    let marks = [("0.01", "0.25"), ("0.05", "1.3"), ("0.1", "2.5"), ("0.2", "5"), ("0.5", "13")];
    let mark =
        |(inches, mm): (&str, &str)| ((inches.parse::<f64>().unwrap_or_default() * MM_PER_INCH) as f32, if units.is_metric() { mm } else { inches }.to_owned());
    marks.map(mark).to_vec()
}

/// To a tenth while that says something.
fn smoke_number(value: f64) -> String {
    if value < 9.95 { format!("{value:.1}") } else { crate::units::thousands(value.round() as i64) }
}

/// What EPA would call a 24-hour average of this much. It drops all but the first decimal before looking it up.
pub fn epa_category(micrograms: f32) -> &'static str {
    // A hair more, since a tenth has no exact form.
    let tenths = (micrograms as f64 * 10.0 + 1e-4).floor() / 10.0;
    EPA_STEPS[EPA_STEPS.partition_point(|step| step.0 <= tenths).saturating_sub(1)].1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_survive_their_codes() {
        // Finer than anyone reads them, and for depths within a thousandth.
        let known = [
            (Field::Radar, 47.3, 0.01),
            (Field::Rate, 1.2, 0.002),
            (Field::Precipitation, 0.254, 0.002),
            (Field::Precipitation, 812.0, 0.6),
            (Field::Snowfall, 25.4, 0.05),
            (Field::Temperature, -40.0, 0.01),
            (Field::Wind, 7.2, 0.01),
            (Field::Pressure, 1013.2, 0.02),
            (Field::Cape, 2500.0, 1.0),
            (Field::Helicity, 75.0, 0.1),
            (Field::Smoke, 9.0, 0.01),
            (Field::Smoke, 5219.0, 4.0),
            (Field::SmokeOverhead, 120.0, 0.1),
            (Field::JetStream, 71.3, 0.01),
            (Field::Spin, -4.2, 0.02),
            (Field::TemperatureAloft, -7.5, 0.01),
            (Field::Moisture, 23.4, 0.01),
        ];
        for (field, value, close) in known {
            for kind in [None, Some(Kind::Rain), Some(Kind::Snow), Some(Kind::Mix)] {
                let (back, same) = field.read(field.code(value, kind)).unwrap();
                assert!((back - value).abs() <= close && same == kind, "{field:?} {value} came back as {back} {same:?}");
            }
        }
    }

    #[test]
    fn no_data_is_not_a_value() {
        for field in Field::ALL {
            assert_eq!(field.read(field.code(f32::NAN, Some(Kind::Snow))), None);
            let Scale { least, most, .. } = field.scale();
            let ends = [f32::NEG_INFINITY, f32::INFINITY].map(|v| field.read(field.code(v, Some(Kind::Mix))).unwrap().0);
            assert!((ends[0] - least).abs() < 1e-3 && (ends[1] / most - 1.0).abs() < 1e-3, "{field:?} runs from {ends:?}");
        }
    }

    #[test]
    fn smoke_is_called_what_epa_calls_a_day_of_it() {
        let known = [
            (0.0, "Good"),
            (9.09, "Good"),
            (9.1, "Moderate"),
            (35.49, "Moderate"),
            (35.5, "Unhealthy for sensitive groups"),
            (55.5, "Unhealthy"),
            (125.4, "Unhealthy"),
            (125.5, "Very unhealthy"),
            (225.5, "Hazardous"),
            (20_000.0, "Hazardous"),
        ];
        for (micrograms, name) in known {
            assert_eq!(epa_category(micrograms), name, "{micrograms}");
        }
        assert_eq!(
            [3.21, 42.4, 5219.0].map(|value| Field::Smoke.format(value, Units::default())),
            ["3.2 \u{b5}g/m\u{b3}", "42 \u{b5}g/m\u{b3}", "5,219 \u{b5}g/m\u{b3}"]
        );
    }
}
