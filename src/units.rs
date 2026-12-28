//! How distances, heights, winds, temperatures and times of day are written.

use jiff::{Timestamp, Zoned};
use serde::{Deserialize, Serialize};

use crate::palette::{Moment, Product};

const MILE_M: f64 = 1609.344;
const FEET_PER_M: f64 = 3.280_84;
const KNOTS_PER_MPS: f64 = 1.943_844;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Distance {
    #[default]
    Miles,
    Kilometres,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Height {
    #[default]
    Feet,
    Metres,
}

/// Radar velocities come in knots unless the user says otherwise, as aviation and the Weather Service have them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Wind {
    #[default]
    Knots,
    MilesPerHour,
    KilometresPerHour,
    MetresPerSecond,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Temperature {
    #[default]
    Fahrenheit,
    Celsius,
}

impl Wind {
    pub fn name(self) -> &'static str {
        match self {
            Wind::Knots => "kt",
            Wind::MilesPerHour => "mph",
            Wind::KilometresPerHour => "km/h",
            Wind::MetresPerSecond => "m/s",
        }
    }

    fn per_mps(self) -> f64 {
        match self {
            Wind::Knots => KNOTS_PER_MPS,
            Wind::MilesPerHour => 3600.0 / MILE_M,
            Wind::KilometresPerHour => 3.6,
            Wind::MetresPerSecond => 1.0,
        }
    }

    /// Round numbers along a legend that reaches 100 knots each way.
    fn velocity_ticks(self) -> &'static [i32] {
        match self {
            Wind::Knots => &[-75, -50, -25, 0, 25, 50, 75],
            Wind::MilesPerHour => &[-90, -60, -30, 0, 30, 60, 90],
            Wind::KilometresPerHour => &[-120, -60, 0, 60, 120],
            Wind::MetresPerSecond => &[-40, -20, 0, 20, 40],
        }
    }

    /// Round numbers along a legend that reaches 30 knots.
    fn width_ticks(self) -> &'static [i32] {
        match self {
            Wind::Knots => &[5, 10, 15, 20, 25],
            Wind::MilesPerHour => &[5, 10, 15, 20, 25, 30],
            Wind::KilometresPerHour => &[10, 20, 30, 40, 50],
            Wind::MetresPerSecond => &[3, 6, 9, 12],
        }
    }
}

/// The units the user reads.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Units {
    pub distance: Distance,
    pub height: Height,
    pub wind: Wind,
    pub temperature: Temperature,
}

impl Units {
    /// These for an everyday forecast, whose wind few people think of in knots. Settings are saved whole, so knots that were chosen
    /// can't be told from knots that were left alone, and only another unit counts as a choice.
    pub fn everyday(self) -> Self {
        let wind = match (self.wind, self.temperature) {
            (Wind::Knots, Temperature::Fahrenheit) => Wind::MilesPerHour,
            (Wind::Knots, Temperature::Celsius) => Wind::KilometresPerHour,
            (chosen, _) => chosen,
        };
        Self { wind, ..self }
    }

    fn far(self, metres: f64) -> (f64, &'static str) {
        match self.distance {
            Distance::Miles => (metres / MILE_M, "mi"),
            Distance::Kilometres => (metres / 1000.0, "km"),
        }
    }

    /// Such as "3.2 mi", or "48 mi" from ten up.
    pub fn distance(self, metres: f64) -> String {
        match self.far(metres) {
            (near @ ..10.0, unit) => format!("{near:.1} {unit}"),
            (far, unit) => format!("{} {unit}", thousands(far.round() as i64)),
        }
    }

    /// A distance that's only known roughly, such as "48 mi".
    pub fn rough_distance(self, metres: f64) -> String {
        let (far, unit) = self.far(metres);
        format!("{} {unit}", thousands(far.round() as i64))
    }

    /// A short distance known to about half a mile, such as "1.5 mi" or "2 km". Never none.
    pub fn half_mile_distance(self, metres: f64) -> String {
        match self.far(metres) {
            (miles, "mi") => format!("{} mi", (miles * 2.0).round().max(1.0) / 2.0),
            (far, unit) => format!("{} {unit}", far.round().max(1.0)),
        }
    }

    /// To the nearest hundred feet or fifty metres, such as "12,300 ft".
    pub fn height(self, metres: f64) -> String {
        match self.height {
            Height::Feet => format!("{} ft", thousands((metres * FEET_PER_M / 100.0).round() as i64 * 100)),
            Height::Metres => format!("{} m", thousands((metres / 50.0).round() as i64 * 50)),
        }
    }

    /// Land, such as "3 acres" or "48,210 acres". Kilometres bring hectares.
    pub fn area(self, acres: f64) -> String {
        const ACRES_PER_HECTARE: f64 = 2.471_054;
        let (area, one, more) = if self.is_metric() { (acres / ACRES_PER_HECTARE, "hectare", "hectares") } else { (acres, "acre", "acres") };
        match (area * 10.0).round() / 10.0 {
            ..0.1 => format!("Less than 0.1 {more}"),
            1.0 => format!("1 {one}"),
            small @ ..10.0 => format!("{small} {more}"),
            _ => format!("{} {more}", thousands(area.round() as i64)),
        }
    }

    pub fn wind(self, metres_per_second: f64) -> String {
        format!("{} {}", whole(self.wind_number(metres_per_second)), self.wind.name())
    }

    /// A wind that varies, such as "5 to 9 mph".
    pub fn wind_range(self, least: f64, most: f64) -> String {
        match [least, most].map(|speed| whole(self.wind_number(speed))) {
            [low, high] if low < high => format!("{low} to {high} {}", self.wind.name()),
            _ => self.wind(most),
        }
    }

    /// A hurricane's wind, to the nearest five as the Hurricane Center gives it: it isn't known any better.
    pub fn rough_wind(self, metres_per_second: f64) -> String {
        let to = if self.wind == Wind::MetresPerSecond { 1.0 } else { 5.0 };
        format!("{} {}", whole(self.wind_number(metres_per_second) / to) * to as i64, self.wind.name())
    }

    pub fn temperature(self, celsius: f64) -> String {
        format!("{}\u{b0}", whole(self.temperature_number(celsius)))
    }

    // ---- bare numbers, for legends

    pub fn wind_number(self, metres_per_second: f64) -> f64 {
        metres_per_second * self.wind.per_mps()
    }

    pub fn temperature_number(self, celsius: f64) -> f64 {
        if self.temperature == Temperature::Celsius { celsius } else { celsius * 1.8 + 32.0 }
    }

    /// Degrees between two temperatures.
    pub fn degrees_apart(self, celsius: f64) -> f64 {
        self.temperature_number(celsius) - self.temperature_number(0.0)
    }

    pub fn is_metric(self) -> bool {
        self.distance == Distance::Kilometres
    }

    // ---- what the radar measures

    pub fn wind_name(self) -> &'static str {
        self.wind.name()
    }

    /// A speed in knots, which radar colours are set by.
    pub fn knots(self, knots: f32) -> String {
        self.wind(knots as f64 / KNOTS_PER_MPS)
    }

    /// The legend's marks for a speed: where each sits, in knots, and what it says.
    pub fn speed_ticks(self, product: Product) -> Vec<(f32, String)> {
        let ticks = if product.moment() == Moment::SpectrumWidth { self.wind.width_ticks() } else { self.wind.velocity_ticks() };
        ticks.iter().map(|&n| ((n as f64 / self.wind.per_mps() * KNOTS_PER_MPS) as f32, n.to_string())).collect()
    }

    /// An estimated depth of rain, such as "0.25 in", "2.4 in" or "12 in". Kilometres bring millimetres.
    pub fn rain(self, mm: f64) -> String {
        rain(mm, self.distance == Distance::Kilometres)
    }

    /// How fast rain falls, or the water in snow, such as "0.05 in/h". Too little to matter is no number at all.
    pub fn rate(self, mm: f64) -> String {
        let (rate, unit) = if self.distance == Distance::Kilometres { (mm, "mm/h") } else { (mm / 25.4, "in/h") };
        match (mm, unit) {
            (..0.0999, _) => "Little or none".into(),
            (_, "in/h") if rate < 0.0095 => "Less than 0.01 in/h".into(),
            (_, "in/h") => format!("{rate:.2} in/h"),
            _ => format!("{rate:.1} mm/h"),
        }
    }

    /// A forecast depth of snow, such as "0.4 in" or "14 in". Kilometres bring centimetres.
    pub fn snow(self, mm: f64) -> String {
        let (depth, unit) = if self.distance == Distance::Kilometres { (mm / 10.0, "cm") } else { (mm / 25.4, "in") };
        match depth {
            ..0.095 => format!("Less than 0.1 {unit}"),
            ..9.95 => format!("{depth:.1} {unit}"),
            _ => format!("{depth:.0} {unit}"),
        }
    }
}

/// No finer than an estimate deserves, and never "0" for the least of rain.
fn rain(mm: f64, metric: bool) -> String {
    let (depth, unit, least) = if metric { (mm, "mm", 0.2) } else { (mm / 25.4, "in", 0.01) };
    let places = match depth {
        // Not quite `least`, which the arithmetic can fall just short of.
        _ if depth < least * 0.99 => return format!("Less than {least} {unit}"),
        ..0.995 if !metric => 2,
        ..9.95 => 1,
        _ => 0,
    };
    format!("{depth:.places$} {unit}")
}

/// How long something lasts, from when it starts if that's still ahead, such as "Until 9:15 PM".
pub fn lasts(starts: Option<Timestamp>, ends: Timestamp, open_ended: bool, now: &Zoned) -> String {
    let until = if open_ended { "until further notice".to_owned() } else { format!("until {}", clock(ends, now)) };
    match starts {
        Some(starts) => format!("From {} {until}", clock(starts, now)),
        None => until.replacen('u', "U", 1),
    }
}

/// How far off a time to come is, in the unit that suits it. `None` when it's now.
pub fn time_until(ms: i64, now_ms: i64) -> Option<(i64, &'static str)> {
    let minutes = (ms - now_ms).max(0) / 60_000;
    let hours = (minutes + 30) / 60;
    Some(match minutes {
        0 => return None,
        ..60 => (minutes, "min"),
        60..90 => (1, "hour"),
        _ if hours < 72 => (hours, "hours"),
        _ => ((hours + 12) / 24, "days"),
    })
}

/// A time of day on the clock that `now` is from, with the day unless it's today.
pub fn clock(time: Timestamp, now: &Zoned) -> String {
    let time = time.to_zoned(now.time_zone().clone());
    // A day's name would be ambiguous a week away.
    time.strftime(match (time.duration_since(now).as_hours().abs(), time.date() == now.date()) {
        (_, true) => "%-I:%M %p",
        (..144, _) => "%a %-I:%M %p",
        _ => "%b %-d, %-I:%M %p",
    })
    .to_string()
}

/// To the nearest one, and never "-0".
fn whole(n: f64) -> i64 {
    n.round() as i64
}

pub fn thousands(n: i64) -> String {
    if n >= 1000 { format!("{},{:03}", thousands(n / 1000), n % 1000) } else { n.to_string() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rain_is_written_no_finer_than_it_is_known() {
        let inches = |inches: f64| Units::default().rain(inches * 25.4);
        let written: Vec<String> = [0.004, 0.01, 0.25, 0.996, 1.0, 2.44, 9.96, 33.0].map(inches).into();
        assert_eq!(written, ["Less than 0.01 in", "0.01 in", "0.25 in", "1.0 in", "1.0 in", "2.4 in", "10 in", "33 in"]);
        let millimetres: Vec<String> = [0.1, 0.2, 6.35, 25.4, 837.5].map(|mm| METRIC.rain(mm)).into();
        assert_eq!(millimetres, ["Less than 0.2 mm", "0.2 mm", "6.3 mm", "25 mm", "838 mm"]);
    }

    #[test]
    fn land_is_in_acres_or_hectares() {
        assert_eq!(
            [0.04, 0.5, 1.0, 9.96, 48_210.0, 1_058_482.0].map(|acres| Units::default().area(acres)),
            ["Less than 0.1 acres", "0.5 acres", "1 acre", "10 acres", "48,210 acres", "1,058,482 acres"]
        );
        assert_eq!([0.1, 2.471_054, 10.0, 48_210.0].map(|acres| METRIC.area(acres)), ["Less than 0.1 hectares", "1 hectare", "4 hectares", "19,510 hectares"]);
    }

    #[test]
    fn rates_are_in_inches_or_millimetres_an_hour() {
        assert_eq!([0.0, 0.1, 1.27, 25.4].map(|mm| Units::default().rate(mm)), ["Little or none", "Less than 0.01 in/h", "0.05 in/h", "1.00 in/h"]);
        assert_eq!([0.0, 0.1, 1.27].map(|mm| METRIC.rate(mm)), ["Little or none", "0.1 mm/h", "1.3 mm/h"]);
    }

    #[test]
    fn snow_is_in_inches_or_centimetres() {
        assert_eq!([1.0, 10.16, 254.0].map(|mm| Units::default().snow(mm)), ["Less than 0.1 in", "0.4 in", "10 in"]);
        assert_eq!([0.5, 10.16, 254.0].map(|mm| METRIC.snow(mm)), ["Less than 0.1 cm", "1.0 cm", "25 cm"]);
    }

    const METRIC: Units = Units { distance: Distance::Kilometres, height: Height::Metres, wind: Wind::KilometresPerHour, temperature: Temperature::Celsius };
    const WINDS: [Wind; 4] = [Wind::Knots, Wind::MilesPerHour, Wind::KilometresPerHour, Wind::MetresPerSecond];

    #[test]
    fn the_first_launch_suits_the_us_with_velocities_in_knots() {
        let us = Units::default();
        assert_eq!([us.distance(5000.0), us.distance(77_249.0), us.distance(2_000_000.0)], ["3.1 mi", "48 mi", "1,243 mi"]);
        assert_eq!([us.rough_distance(5000.0), us.height(3750.0), us.wind(10.0), us.temperature(20.0)], ["3 mi", "12,300 ft", "19 kt", "68\u{b0}"]);
    }

    #[test]
    fn every_unit_converts() {
        assert_eq!([METRIC.distance(5000.0), METRIC.distance(77_249.0), METRIC.distance(2_000_000.0)], ["5.0 km", "77 km", "2,000 km"]);
        assert_eq!([METRIC.rough_distance(5400.0), METRIC.height(3760.0), METRIC.temperature(20.4)], ["5 km", "3,750 m", "20\u{b0}"]);
        let winds = WINDS.map(|wind| Units { wind, ..METRIC }.wind(26.8224));
        assert_eq!(winds, ["52 kt", "60 mph", "97 km/h", "27 m/s"]);
    }

    #[test]
    fn an_everyday_wind_is_in_knots_for_nobody_and_in_any_other_unit_that_was_chosen() {
        let usual = Units::default();
        assert_eq!(usual.everyday().wind_range(2.24, 4.47), "5 to 10 mph");
        let celsius = Units { temperature: Temperature::Celsius, ..usual };
        assert_eq!(celsius.everyday().wind_range(2.24, 4.47), "8 to 16 km/h");
        let chosen = Units { wind: Wind::MetresPerSecond, ..celsius };
        assert_eq!((chosen.everyday(), usual.wind(5.0)), (chosen, "10 kt".into()), "the radar's stay as they are");
    }

    #[test]
    fn a_short_distance_is_no_finer_than_it_is_known() {
        let us = Units::default();
        assert_eq!([100.0, 1300.0, 2400.0, 3300.0].map(|m| us.half_mile_distance(m)), ["0.5 mi", "1 mi", "1.5 mi", "2 mi"]);
        assert_eq!([100.0, 1300.0, 2400.0].map(|m| METRIC.half_mile_distance(m)), ["1 km", "1 km", "2 km"]);
    }

    #[test]
    fn a_time_says_its_day_unless_that_is_today() {
        let now: Zoned = "2026-12-26T23:30[America/Chicago]".parse().unwrap();
        let after = |minutes: i64| clock(now.timestamp() + jiff::SignedDuration::from_mins(minutes), &now);
        assert_eq!([after(-600), after(29), after(30)], ["1:30 PM", "11:59 PM", "Sun 12:00 AM"]);
    }

    #[test]
    fn nothing_is_minus_zero() {
        assert_eq!([Units::default().wind(-0.2), METRIC.temperature(-0.3), Units::default().knots(-0.4)], ["0 kt", "0\u{b0}", "0 kt"]);
    }

    #[test]
    fn ticks_sit_at_the_speeds_they_name_with_room_between_them() {
        const LEGEND_W: f32 = 190.0;
        const FIGURE_W: f32 = 6.3;
        for wind in WINDS {
            let units = Units { wind, ..Units::default() };
            for product in [Product::Velocity, Product::StormRelative, Product::SpectrumWidth] {
                let (lo, hi) = product.range();
                let ticks = units.speed_ticks(product);
                for (at, label) in &ticks {
                    assert_eq!(units.knots(*at), format!("{label} {}", wind.name()));
                    assert!(lo < *at && *at < hi, "{label} {} is off the legend", wind.name());
                }
                for pair in ticks.windows(2) {
                    let apart = (pair[1].0 - pair[0].0) / (hi - lo) * LEGEND_W;
                    let widest = pair[0].1.len().max(pair[1].1.len()) as f32 * FIGURE_W;
                    assert!(apart > widest + 4.0, "{product:?} in {} is crowded at {}", wind.name(), pair[1].1);
                }
            }
        }
    }
}
