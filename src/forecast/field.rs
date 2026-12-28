//! What a forecast can show. Every model's fields are in the same units and colours, so that one can be set
//! against another.

use serde::{Deserialize, Serialize};

use super::ensemble::{self, Chance, Spread, View};
use crate::palette::Product;
use crate::rainfall::{BANDS, MM_PER_INCH};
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

/// A value and its sRGB colour, with straight alpha.
type Stop = (f32, [u8; 4]);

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
/// Colours in a row of [`Field::table`]. There's a row for no kind, then one for each.
pub const COLORS: usize = 4096;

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

    // ---- colours

    /// The same in dark and light, as the radar's are. A test holds them to steps that can be told apart, with common kinds
    /// of colour blindness too.
    fn stops(self) -> &'static [Stop] {
        match self {
            // The radar's own, rain's depths and snow's are elsewhere, as are those of many forecasts.
            Field::Radar | Field::Rate | Field::Precipitation | Field::Snowfall | Field::Spread(_) | Field::Chance(_) => &[],
            // The palest blue meets a dark teal at freezing. Lightness runs up to it, up again to mild and down through heat,
            // so that a couple of degrees show anywhere, and without telling red from green.
            Field::Temperature | Field::TemperatureAloft => &[
                (-51.1, [255, 232, 224, 240]),
                (-43.3, [222, 148, 147, 240]),
                (-37.2, [152, 33, 88, 240]),
                (-31.7, [215, 163, 213, 240]),
                (-25.0, [133, 54, 146, 240]),
                (-19.4, [53, 22, 102, 240]),
                (-13.3, [40, 74, 178, 240]),
                (-6.7, [53, 157, 228, 240]),
                (0.0, [194, 242, 248, 240]),
                (0.0, [0, 71, 78, 240]),
                (3.9, [0, 127, 108, 240]),
                (8.6, [81, 179, 107, 240]),
                (13.3, [180, 218, 131, 240]),
                (16.9, [244, 244, 165, 240]),
                (20.0, [255, 206, 39, 240]),
                (24.4, [238, 123, 0, 240]),
                (30.0, [193, 42, 22, 240]),
                (35.6, [123, 5, 25, 240]),
                (40.6, [60, 8, 26, 240]),
                (45.6, [145, 27, 106, 240]),
                (51.7, [220, 170, 222, 240]),
            ],
            // Brown is dry, and teal to violet is humid.
            Field::DewPoint => &[
                (-40.0, [34, 17, 11, 240]),
                (-28.9, [87, 51, 32, 240]),
                (-17.8, [152, 100, 56, 240]),
                (-8.9, [206, 162, 106, 240]),
                (-1.7, [245, 236, 198, 240]),
                (3.3, [131, 204, 181, 240]),
                (7.8, [48, 157, 139, 240]),
                (12.2, [0, 103, 99, 240]),
                (15.6, [0, 63, 79, 240]),
                (18.3, [0, 124, 171, 240]),
                (21.1, [130, 193, 226, 240]),
                (23.9, [93, 105, 203, 240]),
                (26.7, [78, 21, 134, 240]),
                (30.0, [203, 90, 183, 240]),
            ],
            // Calm is dark, and it brightens to a strong wind before it turns to orange, red and violet.
            Field::Wind | Field::Gusts => &[
                (0.0, [31, 33, 43, 240]),
                (2.0, [51, 54, 107, 240]),
                (4.0, [48, 87, 163, 240]),
                (6.0, [39, 133, 189, 240]),
                (8.0, [44, 178, 191, 240]),
                (10.5, [115, 222, 164, 240]),
                (13.5, [246, 245, 147, 240]),
                (17.0, [255, 195, 26, 240]),
                (21.0, [236, 111, 0, 240]),
                (26.0, [186, 31, 28, 240]),
                (33.0, [107, 0, 33, 240]),
                (40.0, [176, 27, 142, 240]),
                (50.0, [232, 162, 229, 240]),
                (60.0, [253, 235, 253, 240]),
            ],
            // Lows are blue to violet and highs gold to dark red, darker the further they are from the usual.
            Field::Pressure => &[
                (940.0, [237, 175, 203, 240]),
                (955.0, [173, 61, 154, 240]),
                (971.0, [66, 16, 103, 240]),
                (982.0, [59, 51, 168, 240]),
                (992.0, [32, 104, 203, 240]),
                (1001.0, [78, 156, 218, 240]),
                (1008.0, [149, 205, 233, 240]),
                (1013.0, [230, 243, 232, 240]),
                (1017.0, [240, 219, 132, 240]),
                (1022.0, [231, 162, 38, 240]),
                (1027.0, [201, 104, 17, 240]),
                (1033.0, [153, 52, 30, 240]),
                (1040.0, [101, 13, 26, 240]),
                (1050.0, [43, 7, 18, 240]),
                (1065.0, [149, 64, 116, 240]),
            ],
            Field::Cape => &[
                (50.0, [47, 47, 106, 0]),
                (200.0, [52, 66, 152, 190]),
                (450.0, [42, 117, 186, 240]),
                (750.0, [43, 165, 194, 240]),
                (1150.0, [107, 219, 164, 240]),
                (1700.0, [246, 245, 147, 240]),
                (2400.0, [254, 191, 18, 240]),
                (3200.0, [234, 106, 9, 240]),
                (4000.0, [186, 31, 28, 240]),
                (5000.0, [103, 2, 35, 240]),
                (6200.0, [179, 32, 145, 240]),
                (7500.0, [232, 173, 229, 240]),
            ],
            Field::Helicity => &[
                (10.0, [92, 120, 160, 0]),
                (25.0, [88, 130, 184, 200]),
                (50.0, [64, 168, 170, 235]),
                (75.0, [244, 212, 88, 240]),
                (100.0, [238, 138, 52, 245]),
                (150.0, [208, 46, 54, 250]),
                (250.0, [150, 34, 112, 255]),
                (400.0, [242, 206, 242, 255]),
            ],
            // Tan to brown to plum, never as dark as the dark map, and then ash for smoke past all of EPA's steps. None of its greens, yellows and reds,
            // which would pass for radar here.
            Field::Smoke => &[
                (LITTLE_SMOKE, [196, 178, 156, 0]),
                (4.0, [196, 178, 156, 120]),
                (9.0, [194, 170, 142, 205]),
                (20.0, [178, 144, 112, 235]),
                (35.0, [156, 116, 86, 240]),
                (55.0, [132, 90, 66, 245]),
                (125.0, [106, 60, 52, 250]),
                (225.0, [86, 40, 58, 255]),
                (500.0, [118, 78, 112, 255]),
                (1500.0, [194, 172, 194, 255]),
            ],
            // Greys with a little violet, so that it's never taken for what's at the ground.
            Field::SmokeOverhead => &[
                (LITTLE_OVERHEAD, [170, 164, 184, 0]),
                (15.0, [170, 164, 184, 120]),
                (40.0, [152, 143, 172, 210]),
                (100.0, [124, 112, 150, 240]),
                (250.0, [102, 86, 134, 250]),
                (500.0, [82, 64, 118, 255]),
                (1500.0, [60, 44, 98, 255]),
                (5000.0, [150, 128, 180, 255]),
            ],
            // Nothing until it's a jet. Then pale to deep blue, and through violet to a glow at its core.
            Field::JetStream => &[
                (22.0, [178, 214, 238, 0]),
                (28.0, [166, 208, 236, 190]),
                (36.0, [104, 166, 222, 235]),
                (45.0, [54, 112, 200, 240]),
                (54.0, [48, 48, 150, 240]),
                (62.0, [104, 26, 130, 240]),
                (71.0, [176, 36, 118, 240]),
                (81.0, [226, 92, 76, 240]),
                (92.0, [248, 168, 62, 240]),
                (105.0, [254, 236, 150, 240]),
            ],
            // Against the clock is warm, and stands out. With it is a quiet blue, never as dark as the other's purple.
            Field::Spin => &[
                (-40.0, [22, 112, 180, 240]),
                (-18.0, [58, 134, 188, 220]),
                (-8.0, [96, 160, 196, 150]),
                (-LITTLE_SPIN, [128, 180, 204, 0]),
                (LITTLE_SPIN, [252, 232, 150, 0]),
                (6.0, [252, 222, 120, 200]),
                (10.0, [246, 184, 58, 240]),
                (15.0, [234, 124, 34, 240]),
                (21.0, [200, 52, 44, 240]),
                (28.0, [140, 18, 70, 240]),
                (37.0, [84, 16, 104, 240]),
                (52.0, [184, 100, 196, 240]),
                (80.0, [244, 214, 244, 240]),
            ],
            // Brown is dry and teal to violet is humid, as for dew points.
            Field::Moisture => &[
                (0.0, [62, 34, 22, 240]),
                (5.0, [122, 76, 42, 240]),
                (10.0, [190, 142, 88, 240]),
                (16.0, [245, 236, 198, 240]),
                (22.0, [131, 204, 181, 240]),
                (28.0, [48, 157, 139, 240]),
                (34.0, [0, 103, 99, 240]),
                (40.0, [0, 63, 79, 240]),
                (46.0, [0, 124, 171, 240]),
                (52.0, [130, 193, 226, 240]),
                (58.0, [93, 105, 203, 240]),
                (66.0, [78, 21, 134, 240]),
                (76.0, [203, 90, 183, 240]),
            ],
        }
    }

    /// Where each step of colour begins, for the fields drawn in steps with crisp edges. Below the first there's no colour.
    pub fn steps(self) -> &'static [f32] {
        match self {
            Field::Radar => &[10.0, 15.0, 20.0, 25.0, 30.0, 35.0, 40.0, 45.0, 50.0, 55.0, 60.0, 65.0, 70.0, 75.0],
            // From the least that isn't dry, and then at round hundredths of an inch.
            Field::Rate => &[DRY_RATE, 0.254, 0.635, 1.27, 2.54, 5.08, 12.7, 25.4],
            Field::Spread(spread) => spread.steps(),
            Field::Chance(_) => &ensemble::CHANCES,
            _ => &[],
        }
    }

    /// The value whose colour a whole step has: the one in its middle.
    fn stands_for(self, value: f32) -> f32 {
        let steps = self.steps();
        match (steps.partition_point(|step| *step <= value), steps) {
            (_, []) => value,
            (0, _) => self.ends().0,
            (n, _) => steps.get(n).map_or(steps[n - 1], |next| self.value((self.along(steps[n - 1]) + self.along(*next)) / 2.0)),
        }
    }

    /// The colour of a value. Only simulated radar's and the rate's depend on what falls.
    pub fn color(self, value: f32, kind: Option<Kind>) -> [u8; 4] {
        let value = self.stands_for(value);
        match (self, kind) {
            (Field::Radar, Some(Kind::Snow)) => blend(SNOW_ECHO, value),
            (Field::Radar, Some(Kind::Mix)) => blend(MIX_ECHO, value),
            (Field::Radar, _) => Product::Reflectivity.color(value),
            (Field::Rate, Some(Kind::Snow)) => blend(SNOW_RATE, value),
            (Field::Rate, Some(Kind::Mix)) => blend(MIX_RATE, value),
            (Field::Rate, _) => blend(RAIN_RATE, value),
            (Field::Precipitation, _) => band(&BANDS, value),
            (Field::Snowfall, _) => band(&SNOW_BANDS, value),
            (Field::Spread(spread), _) => ensemble::stepped(spread.steps(), &ensemble::APART, value),
            (Field::Chance(_), _) => ensemble::stepped(&ensemble::CHANCES, &ensemble::LIKELY, value),
            _ => blend(self.stops(), value),
        }
    }

    /// Colours at even steps along the scale: a row for no kind, then one for each.
    pub fn table(self) -> Vec<[u8; 4]> {
        let kinds = [None, Some(Kind::Rain), Some(Kind::Snow), Some(Kind::Mix)];
        // Each has the colour of the most it's used for, so that a value right where a step begins is in that step.
        let color = |i: usize, kind| self.color(self.value((i as f32 + 0.5) / (COLORS - 1) as f32), kind);
        kinds.iter().flat_map(|kind| (0..COLORS).map(move |i| color(i, *kind))).collect()
    }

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
        if self == Field::Rate {
            // Where some of its steps begin, in both units.
            let marks = [("0.01", "0.25"), ("0.05", "1.3"), ("0.1", "2.5"), ("0.2", "5"), ("0.5", "13")];
            let mark = |(inches, mm): (&str, &str)| {
                ((inches.parse::<f64>().unwrap_or_default() * MM_PER_INCH) as f32, if units.is_metric() { mm } else { inches }.to_owned())
            };
            return marks.map(mark).to_vec();
        }
        let whole = |marks: &[f32]| marks.iter().map(|mark| (*mark, mark.to_string())).collect();
        match self {
            // Where EPA's steps begin, to the nearest one.
            Field::Smoke => return whole(&[9.0, 35.0, 55.0, 125.0, 225.0]),
            Field::SmokeOverhead => return whole(&[10.0, 50.0, 200.0, 500.0, 1000.0]),
            Field::Spread(spread) => return spread.ticks(units),
            Field::Chance(_) => return whole(&[10.0, 30.0, 50.0, 70.0, 90.0]),
            // To the half inch.
            Field::Moisture if !units.is_metric() => {
                return (1..=5).map(|half| ((half as f64 * MM_PER_INCH / 2.0) as f32, (half as f64 / 2.0).to_string())).collect();
            }
            _ => {}
        }
        let Some((lo, hi)) = self.legend() else { return Vec::new() };
        let shown = |value: f32| match self {
            Field::Temperature | Field::DewPoint | Field::TemperatureAloft => units.temperature_number(value as f64),
            Field::Wind | Field::Gusts | Field::JetStream => units.wind_number(value as f64),
            _ => value as f64,
        };
        let (from, to) = (shown(lo), shown(hi));
        // Longer numbers need more room.
        let most = if to >= 1000.0 { 6.0 } else { 8.0 };
        let step = [1.0, 2.0, 5.0, 10.0, 20.0, 50.0, 100.0, 200.0, 500.0, 1000.0, 2000.0].into_iter().find(|step| (to - from) / step <= most).unwrap_or(5000.0);
        let marks = (1..).map(|i| ((from / step).floor() + i as f64) * step).take_while(|mark| *mark < to - step * 0.2);
        marks
            .map(|mark| {
                (
                    lo + ((mark - from) / (to - from)) as f32 * (hi - lo),
                    if self == Field::Cape { crate::units::thousands(mark as i64) } else { format!("{mark}") },
                )
            })
            .collect()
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

/// Snow in blues and mixes in pinks, neither of which the radar's colours for rain have below hail's.
const SNOW_ECHO: &[Stop] = &[
    (4.0, [150, 176, 214, 0]),
    (10.0, [156, 184, 222, 110]),
    (16.0, [132, 176, 232, 215]),
    (22.0, [92, 144, 226, 250]),
    (28.0, [58, 104, 208, 255]),
    (34.0, [48, 68, 172, 255]),
    (42.0, [40, 38, 124, 255]),
    (55.0, [28, 22, 78, 255]),
];
const MIX_ECHO: &[Stop] = &[
    (4.0, [226, 170, 206, 0]),
    (10.0, [228, 176, 210, 110]),
    (16.0, [234, 158, 204, 215]),
    (22.0, [232, 122, 188, 250]),
    (30.0, [212, 76, 164, 255]),
    (38.0, [170, 44, 138, 255]),
    (48.0, [120, 26, 106, 255]),
    (60.0, [78, 14, 72, 255]),
];

/// Less smoke than this isn't worth a word, near the ground and overhead. The models have a trace of it nearly everywhere.
pub const LITTLE_SMOKE: f32 = 1.0;
pub const LITTLE_OVERHEAD: f32 = 5.0;

/// Air that turns no faster than this either way isn't worth a word.
pub const LITTLE_SPIN: f32 = 3.0;

/// To a tenth while that says something.
fn smoke_number(value: f64) -> String {
    if value < 9.95 { format!("{value:.1}") } else { crate::units::thousands(value.round() as i64) }
}

/// Where each of EPA's categories for fine particles begins, in micrograms per cubic metre, and its name: Table 2 in 40 CFR part
/// 58, appendix G, as it has been since May 2024. They're for an average over 24 hours, and for particles of every kind.
const EPA_STEPS: [(f64, &str); 6] =
    [(0.0, "Good"), (9.1, "Moderate"), (35.5, "Unhealthy for sensitive groups"), (55.5, "Unhealthy"), (125.5, "Very unhealthy"), (225.5, "Hazardous")];

/// What EPA would call a 24-hour average of this much. It drops all but the first decimal before looking it up.
pub fn epa_category(micrograms: f32) -> &'static str {
    // A hair more, since a tenth has no exact form.
    let tenths = (micrograms as f64 * 10.0 + 1e-4).floor() / 10.0;
    EPA_STEPS[EPA_STEPS.partition_point(|step| step.0 <= tenths).saturating_sub(1)].1
}

/// Less than this many millimetres an hour is dry. ECMWF's totals are rounded to steps of up to half a millimetre, so
/// what fell in six hours can't be told more finely.
pub const DRY_RATE: f32 = 0.1;

/// Rain in a dull green that only darkens, so that it doesn't pass for radar, with snow in blues and mixes in pinks as in
/// simulated radar.
const RAIN_RATE: &[Stop] = &[
    (DRY_RATE, [176, 190, 146, 0]),
    (0.2, [172, 188, 140, 130]),
    (0.5, [152, 168, 116, 205]),
    (1.0, [130, 146, 94, 235]),
    (2.5, [102, 118, 72, 250]),
    (5.0, [76, 90, 56, 255]),
    (10.0, [54, 66, 44, 255]),
    (25.0, [34, 42, 32, 255]),
];
const SNOW_RATE: &[Stop] = &[
    (DRY_RATE, [156, 184, 222, 0]),
    (0.2, [150, 184, 226, 150]),
    (0.5, [118, 164, 230, 225]),
    (1.0, [84, 134, 222, 250]),
    (2.0, [56, 98, 204, 255]),
    (4.0, [46, 64, 168, 255]),
    (8.0, [38, 34, 116, 255]),
];
const MIX_RATE: &[Stop] = &[
    (DRY_RATE, [228, 176, 210, 0]),
    (0.2, [230, 168, 208, 150]),
    (0.5, [234, 144, 198, 225]),
    (1.0, [226, 106, 180, 250]),
    (2.5, [200, 66, 154, 255]),
    (5.0, [156, 40, 126, 255]),
    (10.0, [106, 24, 94, 255]),
];

/// Bands from each depth of snow, in inches, to the next.
pub const SNOW_BANDS: [(f64, [u8; 4]); 11] = [
    (0.1, [150, 176, 208, 120]),
    (1.0, [160, 196, 234, 215]),
    (2.0, [104, 158, 224, 245]),
    (4.0, [58, 112, 204, 255]),
    (6.0, [46, 72, 168, 255]),
    (8.0, [86, 58, 168, 255]),
    (12.0, [142, 62, 178, 255]),
    (18.0, [198, 72, 168, 255]),
    (24.0, [236, 112, 152, 255]),
    (36.0, [248, 172, 160, 255]),
    (48.0, [252, 232, 214, 255]),
];

fn blend(stops: &[Stop], value: f32) -> [u8; 4] {
    let next = stops.partition_point(|s| s.0 <= value);
    let (Some(&(lo, a)), Some(&(hi, b))) = (stops.get(next.wrapping_sub(1)), stops.get(next)) else {
        return stops[next.min(stops.len() - 1)].1;
    };
    let t = (value - lo) / (hi - lo);
    std::array::from_fn(|i| (a[i] as f32 + (b[i] as f32 - a[i] as f32) * t).round() as u8)
}

/// The colour of a depth's band, which leans toward the next one's as the depth nears it. A small step is left between them,
/// so that the edge of each still shows.
fn band(bands: &[(f64, [u8; 4])], mm: f32) -> [u8; 4] {
    const LEAN: f64 = 0.78;
    let inches = mm as f64 / MM_PER_INCH;
    match bands.partition_point(|b| b.0 * MM_PER_INCH <= mm as f64) {
        0 => [0; 4],
        n => {
            let (from, a) = bands[n - 1];
            let Some((to, b)) = bands.get(n) else { return a };
            let t = ((inches - from) / (to - from)).clamp(0.0, 1.0) * LEAN;
            std::array::from_fn(|i| (a[i] as f64 + (b[i] as f64 - a[i] as f64) * t).round() as u8)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::Theme;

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
    fn what_a_model_leaves_out_and_calm_dry_weather_let_the_map_through() {
        for (field, value) in [
            (Field::Radar, -10.0),
            (Field::Rate, 0.0),
            (Field::Rate, DRY_RATE * 0.99),
            (Field::Precipitation, 0.0),
            (Field::Snowfall, 0.0),
            (Field::Cape, 0.0),
            (Field::Helicity, 0.0),
            (Field::Smoke, 0.5),
            (Field::SmokeOverhead, 3.0),
            (Field::JetStream, 20.0),
            (Field::Spin, 0.0),
        ] {
            for kind in [None, Some(Kind::Snow), Some(Kind::Mix)] {
                assert_eq!(field.color(value, kind)[3], 0, "{field:?}");
            }
        }
    }

    #[test]
    fn rain_looks_as_the_radar_shows_it_and_snow_and_ice_do_not() {
        for dbz in [12.5, 17.5, 27.5, 37.5, 47.5, 57.5, 67.5] {
            let rain = Field::Radar.color(dbz, Some(Kind::Rain));
            // The middle of a step, to within rounding.
            assert!(rain.iter().zip(Product::Reflectivity.color(dbz)).all(|(a, b)| a.abs_diff(b) <= 1), "{dbz} dBZ: {rain:?}");
            let apart = |a: [u8; 4], b: [u8; 4]| a.iter().zip(b).map(|(a, b)| a.abs_diff(b) as u32).sum::<u32>();
            let (snow, mix) = (Field::Radar.color(dbz, Some(Kind::Snow)), Field::Radar.color(dbz, Some(Kind::Mix)));
            assert!(apart(rain, snow) > 60 && apart(rain, mix) > 60 && apart(snow, mix) > 60, "{dbz} dBZ: {rain:?} {snow:?} {mix:?}");
        }
    }

    #[test]
    fn a_step_is_one_colour_with_a_crisp_edge_and_nothing_shows_below_the_first() {
        for field in [Field::Radar, Field::Rate, Field::Spread(Spread::Gusts), Field::Chance(Chance::RainInch)] {
            let (steps, table) = (field.steps(), field.table());
            // As the shader finds it, from the code a cell has.
            let shown = |value: f32, kind: Kind| {
                let along = (field.code(value, Some(kind)) & VALUE_BITS) as f32 - 1.0;
                table[(kind as usize + 1) * COLORS + (along / STEPS * (COLORS - 1) as f32).round() as usize]
            };
            for kind in Kind::ALL {
                assert_eq!(shown(steps[0] * 0.98, kind)[3], 0, "{field:?}");
                for step in steps.windows(2) {
                    let [first, last] = [step[0], step[0] + (step[1] - step[0]) * 0.98].map(|value| shown(value, kind));
                    assert!(
                        first == last && first == field.color(step[0], Some(kind)) && first[3] > 60,
                        "{field:?} {kind:?} from {step:?}: {first:?} {last:?}"
                    );
                    let apart: u32 = first.iter().zip(shown(step[1], kind)).map(|(a, b)| a.abs_diff(b) as u32).sum();
                    // Snow and ice are as dark as they get near the top.
                    let darkest = kind != Kind::Rain && step[1] >= if field == Field::Radar { 55.0 } else { 12.7 };
                    assert!(apart > 20 || darkest, "{field:?} {kind:?} at {}: {apart}", step[1]);
                }
            }
        }
    }

    #[test]
    fn rates_never_pass_for_radar_and_mean_the_same_kinds() {
        let apart = |a: [u8; 4], b: [u8; 4]| a[..3].iter().zip(&b[..3]).map(|(a, b)| a.abs_diff(*b) as u32).sum::<u32>();
        for tenths in 2..250 {
            let rain = Field::Rate.color(tenths as f32 / 10.0, Some(Kind::Rain));
            // The radar's echoes, from the weakest that isn't see-through.
            let nearest = (18..75).map(|dbz| apart(rain, Product::Reflectivity.color(dbz as f32))).min().unwrap();
            assert!(nearest > 50, "{} mm/h is {nearest} from an echo", tenths as f32 / 10.0);
        }
        let [_, green, blue, _] = [0, 1, 2, 3].map(|i| Field::Rate.color(1.0, Some(Kind::Snow))[i]);
        assert!(blue > green && Field::Rate.color(1.0, None) == Field::Rate.color(1.0, Some(Kind::Rain)));
    }

    #[test]
    fn smoke_never_passes_for_radar_or_rain() {
        let apart = |a: [u8; 4], b: [u8; 4]| a[..3].iter().zip(&b[..3]).map(|(a, b)| a.abs_diff(*b) as u32).sum::<u32>();
        for field in [Field::Smoke, Field::SmokeOverhead] {
            for step in 0..200 {
                let value = field.on_legend(step as f32 / 100.0);
                let smoke = field.color(value, None);
                if smoke[3] < 100 {
                    continue;
                }
                let echoes = (18..75).map(|dbz| Product::Reflectivity.color(dbz as f32));
                let kinds = [Kind::Snow, Kind::Mix];
                let others = kinds.iter().flat_map(|kind| (18..45).map(|dbz| Field::Radar.color(dbz as f32, Some(*kind))));
                let (nearest, color) = echoes.chain(others).map(|echo| (apart(smoke, echo), echo)).min().unwrap();
                assert!(nearest > 40, "{field:?} {value}: {smoke:?} is {nearest} from {color:?}");
            }
        }
    }

    #[test]
    fn each_step_of_smoke_looks_unlike_the_next_whatever_colours_the_eye_can_tell_apart() {
        // The middle of each of EPA's categories, and then ten times past the last.
        let steps = [4.5, 22.0, 45.0, 90.0, 175.0, 400.0, 4000.0];
        for (eye, cones) in EYES.iter().enumerate() {
            for pair in steps.windows(2) {
                let apart = look_apart(Field::Smoke, pair[0], pair[1], cones);
                assert!(apart > 0.06 || pair[0] < 9.0, "{pair:?} for eye {eye}: {apart:.3}");
            }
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

    #[test]
    fn the_table_holds_the_scales_colours() {
        let table = Field::Radar.table();
        assert_eq!(table.len(), COLORS * 4);
        let i = ((45.0f32 + 10.0) / 95.0 * (COLORS - 1) as f32).round() as usize;
        let close = |a: [u8; 4], b: [u8; 4]| a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= 3);
        assert!(close(table[i], Field::Radar.color(45.0, None)) && close(table[2 * COLORS + i], Field::Radar.color(45.0, Some(Kind::Snow))));
    }

    /// Lightness, and how green to red and blue to yellow a colour is, on a scale where equal steps look equal: Oklab.
    fn looks([r, g, b]: [f64; 3]) -> [f64; 3] {
        let l = (0.412_221 * r + 0.536_333 * g + 0.051_446 * b).cbrt();
        let m = (0.211_903 * r + 0.680_700 * g + 0.107_397 * b).cbrt();
        let s = (0.088_302 * r + 0.281_719 * g + 0.629_979 * b).cbrt();
        [0.210_454 * l + 0.793_618 * m - 0.004_072 * s, 1.977_998 * l - 2.428_592 * m + 0.450_594 * s, 0.025_904 * l + 0.782_772 * m - 0.808_676 * s]
    }

    // As everyone else sees them, then without green cones and without red ones, by Machado's figures.
    const EYES: [[[f64; 3]; 3]; 3] = [
        [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        [[0.367_322, 0.860_646, -0.227_968], [0.280_085, 0.672_501, 0.047_413], [-0.011_820, 0.042_940, 0.968_881]],
        [[0.152_286, 1.052_583, -0.204_868], [0.114_503, 0.786_281, 0.099_216], [-0.003_882, -0.048_116, 1.051_998]],
    ];

    /// How far apart two values' colours look to one of [`EYES`]. About 0.02 can just be told apart.
    fn look_apart(field: Field, a: f32, b: f32, cones: &[[f64; 3]; 3]) -> f64 {
        colors_apart([a, b].map(|value| [0, 1, 2].map(|i| field.color(value, None)[i] as f64 / 255.0)), cones)
    }

    fn colors_apart(colors: [[f64; 3]; 2], cones: &[[f64; 3]; 3]) -> f64 {
        let [a, b] = colors.map(|color| {
            let linear = color.map(|part| part.powf(2.2));
            looks(cones.map(|row| (0..3).map(|i| row[i] * linear[i]).sum::<f64>().max(0.0)))
        });
        (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f64>().sqrt()
    }

    #[test]
    fn small_changes_show_whatever_colours_the_eye_can_tell_apart() {
        // Each field's everyday values, and a change that should show: 2.5 degrees Fahrenheit, 2 hPa, or 3 mph.
        let fields = [
            (Field::Temperature, -30.0, 42.0, 1.39),
            (Field::DewPoint, -30.0, 27.0, 1.39),
            (Field::Wind, 0.0, 45.0, 1.35),
            (Field::Pressure, 972.0, 1050.0, 2.0),
            (Field::Cape, 400.0, 4500.0, 200.0),
            // 10 mph, and a tenth of an inch.
            (Field::JetStream, 28.0, 100.0, 4.5),
            (Field::Spin, 6.0, 50.0, 3.0),
            (Field::Moisture, 0.0, 70.0, 2.54),
        ];
        for (field, from, to, change) in fields {
            for (eye, cones) in EYES.iter().enumerate() {
                let count = ((to - from) / change * 4.0) as usize;
                let steps: Vec<f64> = (0..count).map(|i| from + i as f32 * change / 4.0).map(|value| look_apart(field, value, value + change, cones)).collect();
                // Where lightness turns round, some eyes have less to go by.
                let plain = steps.iter().filter(|step| **step >= 0.02).count() as f64 / count as f64;
                let least = steps.iter().copied().fold(f64::MAX, f64::min);
                assert!(plain > 0.9 && (eye > 0 || least > 0.008), "{field:?} for eye {eye}: {plain:.2} of steps show, the least by {least:.3}");
            }
        }
    }

    #[test]
    fn spin_with_the_clock_never_looks_like_spin_against_it() {
        for cones in &EYES {
            for (with, against) in [(-6.0, 6.0), (-10.0, 10.0), (-20.0, 15.0), (-20.0, 28.0), (-40.0, 37.0)] {
                let apart = look_apart(Field::Spin, with, against, cones);
                assert!(apart > 0.1, "{with} and {against}: {apart:.3}");
            }
        }
    }

    /// The middle of each step of a spread or a chance.
    fn middles(field: Field) -> Vec<f32> {
        field.steps().iter().map(|step| field.color(*step, None)).zip(field.steps()).map(|(_, step)| *step * 1.001).collect()
    }

    /// The land of the dark map and of the white one.
    fn lands() -> [[f64; 3]; 2] {
        [Theme::Dark, Theme::Light].map(|theme| theme.paint().land.map(f64::from))
    }

    /// A value's colour as it's seen with the land under it.
    fn on_land(field: Field, value: f32, land: [f64; 3]) -> [f64; 3] {
        let color = field.color(value, None).map(|part| part as f64 / 255.0);
        [0, 1, 2].map(|i| color[i] * color[3] + land[i] * (1.0 - color[3]))
    }

    /// How much one colour stands out from another, as WCAG has it: from 1 to 21.
    fn contrast(a: [f64; 3], b: [f64; 3]) -> f64 {
        let [a, b] = [a, b].map(|color| {
            let [r, g, b] = color.map(|part| if part <= 0.04045 { part / 12.92 } else { ((part + 0.055) / 1.055).powf(2.4) });
            0.2126 * r + 0.7152 * g + 0.0722 * b + 0.05
        });
        a.max(b) / a.min(b)
    }

    #[test]
    fn steps_of_spread_and_chance_differ_whatever_colours_the_eye_can_tell_apart() {
        for field in Field::ALL.into_iter().filter(|field| field.view() != View::Average) {
            for (eye, cones) in EYES.iter().enumerate() {
                for land in lands() {
                    for pair in middles(field).windows(2) {
                        let apart = colors_apart([pair[0], pair[1]].map(|value| on_land(field, value, land)), cones);
                        assert!(apart > 0.036, "{field:?} at {pair:?} for eye {eye} on {land:?}: {apart:.3}");
                    }
                }
            }
        }
    }

    #[test]
    fn more_spread_and_a_better_chance_stand_out_more_on_dark_and_white_alike() {
        for field in Field::ALL.into_iter().filter(|field| field.view() != View::Average) {
            for land in lands() {
                let stands_out: Vec<f64> = middles(field).into_iter().map(|value| contrast(on_land(field, value, land), land)).collect();
                let (first, last) = (stands_out[0], stands_out[stands_out.len() - 1]);
                assert!(first < 2.0 && last > first * 2.0, "{field:?} on {land:?}: {stands_out:.1?}");
                assert!(stands_out[stands_out.len() - 3..].iter().all(|step| *step > 3.0), "{field:?} on {land:?}: {stands_out:.1?}");
                // The strongest few differ by how vivid they are, and hardly at all by this.
                assert!(stands_out.windows(2).all(|pair| pair[1] > pair[0] * 0.97), "{field:?} on {land:?}: {stands_out:.1?}");
            }
        }
    }

    #[test]
    fn little_spread_and_a_slim_chance_let_the_map_through() {
        for field in Field::ALL.into_iter().filter(|field| field.view() != View::Average) {
            let first = field.steps()[0];
            assert_eq!([0.0, first * 0.98].map(|value| field.color(value, None)[3]), [0, 0], "{field:?}");
            assert!(field.color(first * 1.01, None)[3] > 100);
            // None of it is still a value, unlike a place the model leaves out.
            assert!(field.read(field.code(0.0, None)).is_some_and(|read| read.0 == 0.0));
        }
        assert_eq!(Field::Chance(Chance::Freezing).steps()[0], 5.0);
    }

    #[test]
    fn spreads_and_chances_never_pass_for_radar_or_for_each_other_or_for_what_they_are_of() {
        let apart = |a: [u8; 4], b: [u8; 4]| a[..3].iter().zip(&b[..3]).map(|(a, b)| a.abs_diff(*b) as u32).sum::<u32>();
        let (spread, chance) = (Field::Spread(Spread::Temperature), Field::Chance(Chance::RainInch));
        for field in [spread, chance] {
            for value in middles(field) {
                let color = field.color(value, None);
                // The radar's echoes, from the weakest that isn't see-through.
                let nearest = (18..75).map(|dbz| apart(color, Product::Reflectivity.color(dbz as f32))).min().unwrap();
                assert!(nearest > 38, "{field:?} {value} is {nearest} from an echo");
            }
        }
        for a in middles(spread) {
            for b in middles(chance) {
                assert!(apart(spread.color(a, None), chance.color(b, None)) > 45, "{a} and {b}");
            }
        }
        for field in Field::ALL {
            let Field::Spread(spread) = field else { continue };
            let of = spread.of();
            for value in middles(field) {
                let nearest = (0..=200)
                    .map(|i| of.color(of.on_legend(i as f32 / 200.0), None))
                    .filter(|color| color[3] > 100)
                    .map(|color| apart(field.color(value, None), color))
                    .min()
                    .unwrap();
                assert!(nearest > 12, "{field:?} {value} is {nearest} from {of:?}'s own");
            }
        }
    }

    #[test]
    fn freezing_is_a_clear_break() {
        let [below, above] = [-0.05, 0.05].map(|c| Field::Temperature.color(c, None));
        assert!(below[..3].iter().zip(&above[..3]).all(|(a, b)| a.abs_diff(*b) > 150), "{below:?} {above:?}");
        // The table has it within a tenth of a degree.
        let table = Field::Temperature.table();
        let at = |c: f32| table[((c + 90.0) / 155.0 * (COLORS - 1) as f32).round() as usize];
        assert_eq!((at(-0.1)[0] > 180, at(0.1)[0] < 10), (true, true));
    }

    #[test]
    fn depths_shade_toward_the_next_band_and_keep_its_edge() {
        let color = |inches: f64| Field::Precipitation.color((inches * MM_PER_INCH) as f32 + 1e-4, None);
        assert_eq!(color(1.0), BANDS[4].1, "each band starts at the colour in the legend");
        assert!(color(0.25) != color(0.35) && color(0.35) != color(0.48));
        let edge: u32 = color(0.499).iter().zip(color(0.501)).map(|(a, b)| a.abs_diff(b) as u32).sum();
        assert!(edge > 10, "{edge}");
        assert_eq!(color(40.0), BANDS[12].1);
    }
}
