//! Many forecasts made side by side, each from a slightly different start. What they have in common says how sure any one of them
//! can be: their average, how far they disagree, and how many of them have something people care about.
//!
//! An average is an ordinary field from a model that has [`Model::members`]. The other two are fields of their own, so that nothing
//! kept, fetched or drawn can take one for another. [`Counted`] holds every message to that.

use std::cell::Cell;

use serde::{Deserialize, Serialize};

use super::field::{Field, Group};
use super::grib::{Limit, Made, Message};
use super::picture::Picture;
use super::view::Forecast;
use super::{HOUR_MS, Model, Part};
use crate::State;
use crate::net::Result;
use crate::rainfall::MM_PER_INCH;
use crate::units::Units;

/// The three ways to look at many forecasts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    Average,
    Disagreement,
    Chance,
}

impl View {
    pub const ALL: [View; 3] = [View::Average, View::Disagreement, View::Chance];

    pub fn name(self) -> &'static str {
        match self {
            View::Average => "Average",
            View::Disagreement => "Disagreement",
            View::Chance => "Chance",
        }
    }

    pub fn about(self) -> &'static str {
        match self {
            View::Average => "The average of all the forecasts. It smooths out the worst weather",
            View::Disagreement => "How far the forecasts are from their average. The less, the surer it is",
            View::Chance => "How many of the forecasts have rain, snow, frost or wind past a limit",
        }
    }
}

/// What a spread is of: the standard deviation of many forecasts, in the field's own units. Totals aren't here. How far
/// forecasts disagree over a day can't be added up from how far they do over each part of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Spread {
    Temperature,
    DewPoint,
    Wind,
    Gusts,
    Pressure,
    Cape,
    JetStream,
    TemperatureAloft,
    Moisture,
}

const DEGREES: [f32; 8] = in_celsius([1.0, 2.0, 3.0, 4.0, 5.0, 7.0, 10.0, 15.0]);
const KNOTS: [f32; 8] = times([2.0, 3.0, 4.0, 5.0, 7.0, 10.0, 15.0, 20.0], 0.514_444);
const KNOTS_ALOFT: [f32; 8] = times([5.0, 10.0, 15.0, 20.0, 25.0, 30.0, 40.0, 50.0], 0.514_444);
const HUNDREDTHS: [f32; 8] = times([0.05, 0.1, 0.15, 0.2, 0.3, 0.4, 0.5, 0.75], MM_PER_INCH as f32);

const fn times(steps: [f32; 8], by: f32) -> [f32; 8] {
    let (mut out, mut i) = (steps, 0);
    while i < out.len() {
        out[i] *= by;
        i += 1;
    }
    out
}

const fn in_celsius(fahrenheit: [f32; 8]) -> [f32; 8] {
    times(fahrenheit, 1.0 / 1.8)
}

impl Spread {
    pub fn of(self) -> Field {
        match self {
            Spread::Temperature => Field::Temperature,
            Spread::DewPoint => Field::DewPoint,
            Spread::Wind => Field::Wind,
            Spread::Gusts => Field::Gusts,
            Spread::Pressure => Field::Pressure,
            Spread::Cape => Field::Cape,
            Spread::JetStream => Field::JetStream,
            Spread::TemperatureAloft => Field::TemperatureAloft,
            Spread::Moisture => Field::Moisture,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Spread::Temperature => "Temperature spread",
            Spread::DewPoint => "Dew point spread",
            Spread::Wind => "Wind speed spread",
            Spread::Gusts => "Gusts spread",
            Spread::Pressure => "Pressure spread",
            Spread::Cape => "Storm energy spread",
            Spread::JetStream => "Jet stream spread",
            Spread::TemperatureAloft => "Temperature aloft spread",
            Spread::Moisture => "Moisture spread",
        }
    }

    /// Where each of [`APART`]'s colours begins. Less than the first is too little to matter.
    pub fn steps(self) -> &'static [f32; 8] {
        match self {
            Spread::Temperature | Spread::DewPoint | Spread::TemperatureAloft => &DEGREES,
            Spread::Wind | Spread::Gusts => &KNOTS,
            Spread::JetStream => &KNOTS_ALOFT,
            Spread::Pressure => &[0.5, 1.0, 1.5, 2.0, 3.0, 5.0, 7.0, 10.0],
            Spread::Cape => &[50.0, 100.0, 150.0, 200.0, 300.0, 500.0, 750.0, 1000.0],
            Spread::Moisture => &HUNDREDTHS,
        }
    }

    /// In the user's units. A difference between temperatures has no freezing point to count from.
    fn shown(self, value: f32, units: Units) -> f64 {
        match self {
            Spread::Temperature | Spread::DewPoint | Spread::TemperatureAloft => units.degrees_apart(value as f64),
            Spread::Wind | Spread::Gusts | Spread::JetStream => units.wind_number(value as f64),
            Spread::Moisture if !units.is_metric() => value as f64 / MM_PER_INCH,
            _ => value as f64,
        }
    }

    /// Round numbers in the user's units, not too close together.
    pub fn ticks(self, units: Units) -> Vec<(f32, String)> {
        let per_unit = self.shown(1.0, units);
        let round = (-2..=3).flat_map(|power| [1.0, 2.0, 5.0].map(|n| n * 10f64.powi(power)));
        let on = |mark: &f64| (self.steps()[0] as f64 * per_unit * 0.99..=self.steps()[7] as f64 * per_unit * 1.01).contains(mark);
        round.filter(on).map(|mark| ((mark / per_unit) as f32, mark.to_string())).collect()
    }

    /// Such as "±1.4°". To a tenth while that says something.
    pub fn format(self, value: f32, units: Units) -> String {
        let shown = self.shown(value, units);
        let number = if shown < 9.95 { format!("{shown:.1}") } else { format!("{shown:.0}") };
        format!(
            "\u{b1}{}",
            match self {
                Spread::Temperature | Spread::DewPoint | Spread::TemperatureAloft => format!("{number}\u{b0}"),
                Spread::Wind | Spread::Gusts | Spread::JetStream => format!("{number} {}", units.wind_name()),
                Spread::Pressure => format!("{number} mb"),
                Spread::Cape => format!("{} J/kg", crate::units::thousands((value as f64 / 10.0).round() as i64 * 10)),
                Spread::Moisture if units.is_metric() => format!("{number} mm"),
                Spread::Moisture => format!("{shown:.2} in"),
            }
        )
    }
}

/// Something that enough of the forecasts have to matter, up to the time it's for. Each is a limit that a source works out
/// itself. Where two sources' limits are a hair apart, as an inch and 25 mm are, they're one chance and a note says so.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Chance {
    Rain10Mm,
    RainHalfInch,
    RainInch,
    RainTwoInches,
    SnowInch,
    SnowThreeInches,
    Freezing,
    Gusts15,
    Gusts25,
}

impl Chance {
    pub fn name(self) -> &'static str {
        match self {
            Chance::Rain10Mm => "Rain over 0.4 inch",
            Chance::RainHalfInch => "Rain over \u{bd} inch",
            Chance::RainInch => "Rain over 1 inch",
            Chance::RainTwoInches => "Rain over 2 inches",
            Chance::SnowInch => "Snow over 1 inch",
            Chance::SnowThreeInches => "Snow over 3 inches",
            Chance::Freezing => "Below freezing",
            Chance::Gusts15 => "Gusts over 34 mph",
            Chance::Gusts25 => "Gusts over 56 mph",
        }
    }

    /// The same limit the other way, and over how long.
    pub fn about(self) -> &'static str {
        match self {
            Chance::Rain10Mm => "10 mm in 24 hours",
            Chance::RainHalfInch => "13 mm in 24 hours",
            Chance::RainInch => "25 mm in 24 hours",
            Chance::RainTwoInches => "50 mm in 24 hours",
            Chance::SnowInch => "2.5 cm in 6 hours",
            Chance::SnowThreeInches => "7.6 cm in 6 hours",
            Chance::Freezing => "At this time, 2 m up",
            Chance::Gusts15 => "15 m/s, in 24 hours",
            Chance::Gusts25 => "25 m/s, in 24 hours",
        }
    }

    pub fn group(self) -> Group {
        match self {
            Chance::Rain10Mm | Chance::RainHalfInch | Chance::RainInch | Chance::RainTwoInches | Chance::SnowInch | Chance::SnowThreeInches => Group::Falling,
            Chance::Freezing => Group::Temperature,
            Chance::Gusts15 | Chance::Gusts25 => Group::Wind,
        }
    }

    /// How many hours before the time on show it covers. None is for that moment alone.
    pub fn hours(self) -> u16 {
        match self {
            Chance::SnowInch | Chance::SnowThreeInches => 6,
            Chance::Freezing => 0,
            _ => 24,
        }
    }

    /// Whether a file's limit is the one meant, in the file's own units, and in the right direction.
    fn is(self, limit: Limit) -> bool {
        let over: &[f64] = match self {
            Chance::Freezing => return limit == Limit::Under(273.15),
            Chance::Rain10Mm => &[10.0],
            Chance::RainHalfInch => &[12.7],
            Chance::RainInch => &[25.4, 25.0],
            Chance::RainTwoInches => &[50.8, 50.0],
            // In metres of new snow.
            Chance::SnowInch => &[0.025],
            Chance::SnowThreeInches => &[0.076],
            Chance::Gusts15 => &[15.0],
            Chance::Gusts25 => &[25.0],
        };
        over.iter().any(|over| limit == Limit::Over(*over))
    }
}

/// A chance as it's read out. A trace of one isn't none.
pub fn percent(value: f32) -> String {
    match value {
        ..0.05 => "0%".to_owned(),
        ..1.0 => "Under 1%".to_owned(),
        _ => format!("{value:.0}%"),
    }
}

/// Where each of [`LIKELY`]'s colours begins, in percent. Less than the first isn't drawn, but it's still read out.
pub const CHANCES: [f32; 10] = [5.0, 10.0, 20.0, 30.0, 40.0, 50.0, 60.0, 70.0, 80.0, 90.0];

// Both sets are the same on every map. What's low is see-through, to sit quietly on any of them, and what's high is vivid and
// of a middling lightness, as neither a pale colour nor a deep one stands out on dark and white alike.

/// From agreement to its lack: a dusty rose that grows to a vivid magenta. No field has these, so that a spread of temperature
/// never looks like a temperature.
pub const APART: [[u8; 4]; 8] = [
    [158, 98, 138, 102],
    [160, 101, 133, 131],
    [162, 103, 128, 160],
    [169, 103, 126, 190],
    [176, 98, 140, 218],
    [185, 88, 157, 243],
    [193, 68, 201, 255],
    [206, 36, 228, 255],
];

/// Unlikely is a slate blue, and it grows to a vivid one as it nears certain.
pub const LIKELY: [[u8; 4]; 10] = [
    [110, 114, 155, 102],
    [109, 116, 155, 128],
    [108, 118, 155, 153],
    [106, 120, 155, 178],
    [102, 121, 166, 201],
    [98, 122, 176, 224],
    [93, 123, 186, 247],
    [88, 120, 207, 255],
    [80, 115, 229, 255],
    [70, 110, 255, 255],
];

/// The colour of the step a value is in, and none below the first.
pub fn stepped(steps: &[f32], colors: &[[u8; 4]], value: f32) -> [u8; 4] {
    steps.partition_point(|step| *step <= value).checked_sub(1).map_or([0; 4], |step| colors[step])
}

impl Forecast {
    /// The ways to look at what's on show. Beside a single forecast there's only the average to set against it.
    pub fn views(&self) -> Vec<View> {
        let fields = self.fields();
        View::ALL.into_iter().filter(|view| fields.iter().any(|field| field.view() == *view)).collect()
    }

    /// What to show in one of them: the field on show looked at that way, or else the first there is.
    fn seen_in(&self, view: View) -> Option<Field> {
        let (now, fields) = (self.field(), self.fields());
        let mut there = fields.into_iter().filter(|field| field.view() == view);
        let first = there.clone().next();
        there.find(|field| field.plain() == now.plain()).or(first)
    }
}

impl State {
    pub fn choose_view(&mut self, view: View) {
        if let Some(field) = self.forecast.seen_in(view).filter(|field| *field != self.forecast.field()) {
            self.choose_field(field);
        }
    }
}

/// Holds every piece of a picture to what its model and field say it is, and counts the forecasts it's from.
pub struct Counted {
    model: &'static dyn Model,
    field: Field,
    members: Cell<Option<u8>>,
}

impl Counted {
    pub fn new(model: &'static dyn Model, field: Field) -> Self {
        Self { model, field, members: Cell::new(None) }
    }

    /// Lets a piece through if an average is an average and a forecast a forecast.
    pub fn check(&self, (part, message): (Part, Message)) -> Result<(Part, Message)> {
        let of = match (self.field, self.model.members(), message.made) {
            // How high the ground is comes from a single forecast, and only says what to leave out.
            (_, _, Made::Alone) if part == Part::GroundPressure => return Ok((part, message)),
            (Field::Spread(_), Some(_), Made::Spread(of)) => of,
            (Field::Chance(chance), Some(_), Made::Chance(of, limit))
                if chance.is(limit) && message.to_ms - message.from_ms == chance.hours() as i64 * HOUR_MS =>
            {
                of
            }
            (Field::Spread(_) | Field::Chance(_), ..) => return Err(format!("{} came as {:?}", self.field.name(), message.made).into()),
            (_, None, Made::Alone) => return Ok((part, message)),
            (_, Some(_), Made::Average(of)) => of,
            (_, _, made) => return Err(format!("{}\u{2019}s {} came as {made:?}", self.model.name(), self.field.name()).into()),
        };
        // ECMWF's chances leave it out.
        let of = if of == 0 { self.model.members().unwrap_or_default() } else { of };
        self.members.set(Some(self.members.get().map_or(of, |others| others.min(of))));
        Ok((part, message))
    }

    /// Writes on a picture how many forecasts it's from.
    pub fn sign(self, picture: Picture) -> Picture {
        Picture { members: self.members.get(), ..picture }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::forecast::grid::Grid;
    use crate::forecast::picture::assemble_each;
    use crate::forecast::{Lead, MODELS, Run};
    use crate::units::{Distance, Temperature, Wind};

    const RUN: Run = Run::new(1_798_286_400_000);

    fn model(id: &str) -> usize {
        MODELS.iter().position(|model| model.id() == id).unwrap()
    }

    fn message(made: Made, hours: [i64; 2], value: f32) -> Message {
        let grid = Grid::lat_lon(2, 2, [40.0, 260.0], [39.0, 261.0], false).unwrap();
        let [from_ms, to_ms] = hours.map(|hour| RUN.ms + hour * HOUR_MS);
        Message { grid, reference_ms: RUN.ms, from_ms, to_ms, made, winds_follow_grid: false, values: vec![value; 4] }
    }

    const AS_IS: Part = Part::Value(|value| value);

    /// As the feed makes one, 24 hours after the run's start.
    fn picture(id: &str, field: Field, pieces: Vec<(Part, Message)>) -> Result<Picture> {
        let forecasts = Counted::new(MODELS[model(id)], field);
        let picture = assemble_each(field, RUN, Lead::hours(24), pieces.into_iter().map(|piece| forecasts.check(piece)))?;
        Ok(forecasts.sign(picture))
    }

    #[test]
    fn an_average_is_never_taken_for_a_forecast_or_a_forecast_for_an_average() {
        let of = |id, made| picture(id, Field::Temperature, vec![(AS_IS, message(made, [24, 24], 20.0))]);
        assert_eq!(of("gfs", Made::Alone).unwrap().members, None);
        assert_eq!(of("gefs", Made::Average(30)).unwrap().members, Some(30));
        assert_eq!(of("refs", Made::Average(6)).unwrap().members, Some(6), "as the file says, not as many as there are at first");
        assert!(of("gfs", Made::Average(30)).is_err() && of("gefs", Made::Alone).is_err());
        for made in [Made::Spread(30), Made::Chance(30, Limit::Over(20.0))] {
            assert!(["gfs", "gefs"].iter().all(|id| of(id, made).is_err()), "{made:?}");
        }
    }

    #[test]
    fn a_spread_is_never_taken_for_an_average() {
        let of = |made| picture("gefs", Field::Spread(Spread::Temperature), vec![(AS_IS, message(made, [24, 24], 2.0))]);
        assert_eq!(of(Made::Spread(30)).unwrap().members, Some(30));
        assert!(of(Made::Average(30)).is_err() && of(Made::Alone).is_err());
    }

    #[test]
    fn a_chance_has_the_right_limit_direction_and_hours() {
        let of = |chance, made, hours| picture("refs", Field::Chance(chance), vec![(AS_IS, message(made, hours, 40.0))]).is_ok();
        let half = |limit, hours| of(Chance::RainHalfInch, Made::Chance(14, limit), hours);
        assert!(half(Limit::Over(12.7), [0, 24]));
        assert!(!half(Limit::Under(12.7), [0, 24]) && !half(Limit::Over(25.4), [0, 24]) && !half(Limit::Over(12.7), [18, 24]));
        let cold = |limit, hours| of(Chance::Freezing, Made::Chance(14, limit), hours);
        assert!(cold(Limit::Under(273.15), [24, 24]) && !cold(Limit::Over(273.15), [24, 24]) && !cold(Limit::Under(273.15), [23, 24]));
        assert!(!of(Chance::RainHalfInch, Made::Average(14), [0, 24]));
    }

    #[test]
    fn chances_that_dont_count_their_forecasts_are_of_all_the_model_has() {
        let made = picture("ifs_ens", Field::Chance(Chance::RainInch), vec![(AS_IS, message(Made::Chance(0, Limit::Over(25.0)), [0, 24], 10.0))]);
        assert_eq!(made.unwrap().members, Some(51));
    }

    #[test]
    fn a_total_counts_the_fewest_forecasts_any_part_of_it_has() {
        let part = |of, hours| (AS_IS, message(Made::Average(of), hours, 5.0));
        let total = picture("refs", Field::Precipitation, vec![part(6, [18, 24]), part(14, [0, 6]), part(12, [6, 12]), part(12, [12, 18])]).unwrap();
        assert_eq!((total.members, total.at(crate::geo::Point::from_lat_lon(39.5, -99.5)).unwrap().value.round()), (Some(6), 20.0));
    }

    #[test]
    fn an_average_speed_goes_with_no_arrows() {
        let bare = || (Part::Bare(|speed| speed), message(Made::Average(14), [24, 24], 12.0));
        assert!(picture("refs", Field::Wind, vec![bare()]).unwrap().bearings.is_empty());
        assert!(picture("refs", Field::Wind, vec![(AS_IS, bare().1)]).is_err(), "it has to be meant");
        assert!(picture("refs", Field::Temperature, vec![bare()]).is_err());
        // What masks a level comes from a single forecast.
        let ground = |pascals| (Part::GroundPressure, message(Made::Alone, [24, 24], pascals));
        let aloft = |pascals| {
            picture(
                "ifs_ens",
                Field::TemperatureAloft,
                vec![ground(pascals), (Part::Bare(|kelvin| kelvin - 273.15), message(Made::Average(51), [24, 24], 283.15))],
            )
        };
        let codes = [100_000.0, 80_000.0].map(|pascals| aloft(pascals).unwrap().codes[0] > 0);
        assert_eq!(codes, [true, false]);
    }

    #[test]
    fn a_spread_is_marked_in_round_numbers_in_everyones_units() {
        let ours = Units::default();
        let theirs = Units { distance: Distance::Kilometres, temperature: Temperature::Celsius, wind: Wind::KilometresPerHour, ..ours };
        let marks = |spread: Spread, units| spread.ticks(units).into_iter().map(|mark| mark.1).collect::<Vec<_>>().join(" ");
        assert_eq!([marks(Spread::Temperature, ours), marks(Spread::Temperature, theirs)], ["1 2 5 10", "1 2 5"]);
        assert_eq!([marks(Spread::Gusts, ours), marks(Spread::Gusts, theirs)], ["2 5 10 20", "5 10 20"]);
        assert_eq!([marks(Spread::Moisture, ours), marks(Spread::Moisture, theirs)], ["0.05 0.1 0.2 0.5", "2 5 10"]);
        assert_eq!(
            [marks(Spread::Pressure, ours), marks(Spread::Cape, ours), marks(Spread::JetStream, ours)],
            ["0.5 1 2 5 10", "50 100 200 500 1000", "5 10 20 50"]
        );
        for units in [ours, theirs] {
            for field in Field::ALL.into_iter().filter(|field| field.view() == View::Disagreement) {
                let along: Vec<f32> = field.ticks(units).iter().map(|mark| field.along_legend(mark.0)).collect();
                assert!(along.len() >= 3 && along.windows(2).all(|pair| pair[1] - pair[0] > 0.1) && *along.last().unwrap() < 1.0, "{field:?}: {along:?}");
            }
        }
    }

    #[test]
    fn a_spread_has_no_freezing_point_and_a_chance_is_never_quite_none() {
        let ours = Units::default();
        let theirs = Units { distance: Distance::Kilometres, temperature: Temperature::Celsius, ..ours };
        assert_eq!([ours, theirs].map(|units| Spread::Temperature.format(2.0, units)), ["\u{b1}3.6\u{b0}", "\u{b1}2.0\u{b0}"]);
        assert_eq!(
            [Spread::Gusts.format(6.0, ours), Spread::Pressure.format(1.24, ours), Spread::Cape.format(1240.0, ours), Spread::Moisture.format(2.54, ours)],
            ["\u{b1}12 kt", "\u{b1}1.2 mb", "\u{b1}1,240 J/kg", "\u{b1}0.10 in"]
        );
        assert_eq!([0.0, 0.4, 7.1, 99.6, 100.0].map(percent), ["0%", "Under 1%", "7%", "100%", "100%"]);
    }

    #[test]
    fn a_view_shows_the_same_thing_looked_at_another_way() {
        let mut s = State::new();
        s.show_forecast();
        s.choose_model(model("refs"));
        s.choose_field(Field::Pressure);
        let mut turn = |view| {
            s.choose_view(view);
            s.forecast.field()
        };
        assert_eq!(turn(View::Disagreement), Field::Spread(Spread::Pressure));
        assert_eq!(turn(View::Average), Field::Pressure);
        assert_eq!(turn(View::Chance), Field::Chance(Chance::RainHalfInch), "there's no chance of pressure");
        assert_eq!(turn(View::Average), Field::Precipitation);
        s.choose_field(Field::Temperature);
        s.choose_view(View::Chance);
        assert_eq!(s.forecast.field(), Field::Chance(Chance::Freezing));
        s.choose_view(View::Disagreement);
        assert_eq!(s.forecast.field(), Field::Spread(Spread::Temperature));
    }

    #[test]
    fn only_views_that_what_is_on_show_has_are_offered() {
        let mut s = State::new();
        s.show_forecast();
        let mut views = |id| {
            s.choose_model(model(id));
            s.forecast.views()
        };
        assert_eq!(views("gfs"), [View::Average]);
        assert_eq!(views("gefs"), [View::Average, View::Disagreement], "NOAA works out no chances from it");
        assert_eq!([views("ifs_ens"), views("refs")], [View::ALL; 2]);
        // Chosen all the same, it does nothing.
        s.choose_model(model("gfs"));
        s.choose_field(Field::Temperature);
        s.choose_view(View::Chance);
        assert_eq!(s.forecast.field(), Field::Temperature);
    }

    #[test]
    fn a_single_forecast_shows_the_thing_itself_and_the_view_comes_back_with_the_ensemble() {
        let mut s = State::new();
        s.show_forecast();
        s.choose_model(model("gefs"));
        s.choose_field(Field::Spread(Spread::Temperature));
        s.choose_model(model("hrrr"));
        assert_eq!(s.forecast.field(), Field::Temperature);
        s.choose_model(model("ifs_ens"));
        assert_eq!(s.forecast.field(), Field::Spread(Spread::Pressure), "it has no temperature, but it's still how far they disagree");
        s.choose_model(model("refs"));
        assert_eq!(s.forecast.field(), Field::Spread(Spread::Temperature));
    }

    #[test]
    fn beside_a_single_forecast_there_is_only_the_average() {
        let mut s = State::new();
        s.show_forecast();
        s.choose_model(model("refs"));
        s.choose_field(Field::Spread(Spread::Temperature));
        s.toggle_beside();
        let beside = s.forecast.models().nth(1).unwrap();
        assert_eq!((MODELS[beside].id(), s.forecast.field()), ("gefs", Field::Spread(Spread::Temperature)));
        s.focus_half(crate::compare::Side::Right);
        s.choose_model(model("hrrr"));
        assert_eq!((s.forecast.field(), s.forecast.views()), (Field::Temperature, vec![View::Average]));
    }

    #[test]
    fn models_with_nothing_in_common_never_go_side_by_side() {
        let mut s = State::new();
        s.show_forecast();
        s.choose_model(model("nbm"));
        s.toggle_beside();
        s.focus_half(crate::compare::Side::Right);
        assert!(!s.forecast.can_choose(model("ifs_ens")) && s.forecast.can_choose(model("gefs")));
        let before: Vec<usize> = s.forecast.models().collect();
        s.choose_model(model("ifs_ens"));
        assert_eq!(s.forecast.models().collect::<Vec<_>>(), before);
        // Going through them all skips it.
        for _ in 0..2 * MODELS.len() {
            s.next_model();
            assert!(s.forecast.models().all(|id| id != model("ifs_ens")));
        }
    }

    #[test]
    fn what_was_chosen_is_remembered() {
        let kept = crate::forecast::view::Kept { model: "refs".into(), field: Field::Chance(Chance::RainHalfInch) };
        let text = serde_json::to_string(&kept).unwrap();
        assert_eq!(text, r#"{"model":"refs","field":{"chance":"rain_half_inch"}}"#);
        assert_eq!(serde_json::from_str::<crate::forecast::view::Kept>(&text).unwrap(), kept);
    }
}
