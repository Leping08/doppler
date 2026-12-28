//! What a forecast says where the pointer is.

use super::*;

/// The value under the pointer, what's falling there, and the nearest city. Side by side, both models' values, each with its
/// name.
pub fn readout(s: &State) -> El {
    let t = s.theme;
    let (width, value, detail) = if s.forecast.is_split() { both_readings(s) } else { one_reading(s) };
    col()
        .key("readout")
        .w(width)
        .shrink()
        .gap(1.0)
        .child(text(value).font(VALUE).color(t.ink()).w_full().truncate())
        .child(text(detail).font(SMALL).color(t.soft()).w_full().truncate())
}

/// How wide the readout is, and its two lines.
fn one_reading(s: &State) -> (f32, String, String) {
    const WIDTH: f32 = 142.0;
    let field = s.forecast.field();
    let reading = match pointed(s, Side::Left) {
        Some(Some(reading)) => reading,
        Some(None) if is_underground(s, Side::Left) => return (WIDTH, "Underground here".to_owned(), "The land is higher".to_owned()),
        Some(None) => return (WIDTH, "No forecast here".to_owned(), format!("Outside {}\u{2019}s area", s.forecast.model().name())),
        None => return (WIDTH, field.short_name().to_owned(), field.about().to_owned()),
    };
    let value = value_words(field, &reading, s.units);
    match together::short(s, Side::Left) {
        // Beside a total's long legend there's no room for the place too.
        Some(of) if field.is_total() => (WIDTH, value, of),
        Some(of) => (178.0, value, format!("{of} \u{b7} {}", place_read(s))),
        None => {
            let kind = reading.kind.filter(|_| says(field, &reading).is_some()).map(|kind| format!("{} \u{b7} ", kind.name()));
            let wind = reading.bearing.filter(|_| !field.is_wind()).map(|from| format!("{} wind \u{b7} ", geo::compass(from)));
            (WIDTH, value, format!("{}{}", kind.or(wind).unwrap_or_default(), place_read(s)))
        }
    }
}

/// The same, side by side.
fn both_readings(s: &State) -> (f32, String, String) {
    let field = s.forecast.field();
    let width = if field.has_kinds() { 240.0 } else { 262.0 };
    let readings = Side::BOTH.map(|side| pointed(s, side));
    if readings.iter().all(Option::is_none) {
        return (width, field.short_name().to_owned(), field.about().to_owned());
    }
    let value = |side: Side| {
        let value = match &readings[side as usize] {
            Some(Some(reading)) => value_words(field, reading, s.units),
            Some(None) if is_underground(s, side) => "underground".to_owned(),
            Some(None) => "outside".to_owned(),
            None => "\u{2013}".to_owned(),
        };
        let is_average = model_in(s, side).members().is_some() && field.view() == View::Average;
        let whose = if is_average { together::title(s, side) } else { model_in(s, side).name().to_owned() };
        format!("{whose} {value}")
    };
    (width, Side::BOTH.map(value).join(" \u{b7} "), place_read(s))
}

/// Where the value is from: under the pointer, or the middle of the map.
fn place_read(s: &State) -> String {
    whereabouts(s.pointer.map(|at| s.camera.unproject(at, s.size)).unwrap_or(s.camera.center))
}

/// What a half's model says where the pointer is. `None` with no pointer or picture, and `Some(None)` off the model's map.
pub fn pointed(s: &State, side: Side) -> Option<Option<Reading>> {
    Some(s.forecast_picture(side)?.at(s.camera.unproject(s.pointer?, s.size)))
}

/// Where the pointer is, the field's level is under the ground, rather than off the model's map.
fn is_underground(s: &State, side: Side) -> bool {
    let place = s.pointer.map(|at| s.camera.unproject(at, s.size));
    s.forecast_picture(side).zip(place).is_some_and(|(picture, place)| is_buried(picture, place))
}

/// Models leave nothing else out of a field on a level.
pub fn is_buried(picture: &Picture, place: geo::Point) -> bool {
    picture.field.level_mb().is_some() && picture.grid.cell(place).is_some() && picture.at(place).is_none()
}

/// A value in words. `None` where there's nothing to speak of.
pub fn says(field: Field, reading: &Reading) -> Option<f32> {
    let seen = match field {
        Field::Radar => reading.value >= 5.0,
        Field::Rate => reading.value >= crate::forecast::field::DRY_RATE,
        Field::Precipitation => band(reading.value).is_some(),
        Field::Snowfall => snow_band(reading.value).is_some(),
        Field::Smoke => reading.value >= LITTLE_SMOKE,
        Field::SmokeOverhead => reading.value >= LITTLE_OVERHEAD,
        Field::Spin => reading.value.abs() >= LITTLE_SPIN,
        _ => true,
    };
    seen.then_some(reading.value)
}

pub fn value_words(field: Field, reading: &Reading, units: Units) -> String {
    match (says(field, reading), reading.bearing) {
        (Some(value), Some(from)) if field.is_wind() => format!("{} {}", geo::compass(from), field.format(value, units)),
        (Some(value), _) => field.format(value, units),
        (None, _) => match field {
            Field::Radar => "No echo",
            Field::Snowfall => "No new snow",
            Field::Smoke | Field::SmokeOverhead => "Little or no smoke",
            Field::Spin => "Little or no spin",
            _ => "Dry",
        }
        .to_owned(),
    }
}

/// The nearest city, or far from any, the coordinates.
pub fn whereabouts(at: geo::Point) -> String {
    const NEAR_M: f64 = 160_000.0;
    let city = dock::nearest_city(at);
    if geo::distance_bearing(city.at, at).0 < NEAR_M {
        return format!("Near {}", city.name);
    }
    let (lat, lon) = (at.lat(), at.lon());
    format!("{:.1}\u{b0} {}, {:.1}\u{b0} {}", lat.abs(), if lat < 0.0 { "S" } else { "N" }, lon.abs(), if lon < 0.0 { "W" } else { "E" })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::forecast::notes::purpose;

    #[test]
    fn a_reading_says_what_there_is_or_that_there_is_nothing() {
        let units = Units::default();
        let read = |value, kind, bearing| Reading { value, kind, bearing };
        assert_eq!(value_words(Field::Radar, &read(-10.0, None, None), units), "No echo");
        assert_eq!(value_words(Field::Radar, &read(42.0, Some(Falls::Snow), None), units), "42 dBZ");
        assert_eq!(value_words(Field::Precipitation, &read(0.0, None, None), units), "Dry");
        assert_eq!(value_words(Field::Snowfall, &read(1.0, None, None), units), "No new snow");
        assert_eq!(value_words(Field::Smoke, &read(0.4, None, None), units), "Little or no smoke");
        assert_eq!(value_words(Field::SmokeOverhead, &read(120.0, None, None), units), "120 mg/m\u{b2}");
        assert!(value_words(Field::Wind, &read(10.0, None, Some(315.0)), units).starts_with("NW "));
        assert_eq!(whereabouts(geo::Point::from_lat_lon(-10.0, 100.0)), "10.0\u{b0} S, 100.0\u{b0} E");
        assert!(whereabouts(geo::Point::from_lat_lon(27.95, -82.46)).starts_with("Near "));
    }

    #[test]
    fn what_is_higher_up_says_what_it_is_for_and_which_way_the_wind_blows() {
        let units = Units::default();
        let read = |value, bearing| Reading { value, kind: None, bearing };
        assert_eq!(value_words(Field::JetStream, &read(60.0, Some(270.0)), units), format!("W {}", units.wind(60.0)));
        assert_eq!(value_words(Field::TemperatureAloft, &read(-10.0, Some(315.0)), units), "14\u{b0}", "the wind isn't this many degrees");
        assert_eq!(value_words(Field::Spin, &read(-2.0, None), units), "Little or no spin");
        assert_eq!(value_words(Field::Spin, &read(24.3, None), units), "24 \u{d7} 10\u{207b}\u{2075}/s");
        assert_eq!(value_words(Field::Moisture, &read(25.4, None), units), "1.0 in");
        let mut s = State::new();
        for field in [Field::JetStream, Field::Spin, Field::TemperatureAloft, Field::Moisture] {
            scene_run(&mut s, field, model("gfs"), 2);
            // Side by side, the bar says it once and not each half.
            assert!(purpose(field).is_some() && particulars(&s, Side::Left, &Zoned::now()).is_empty(), "{field:?}");
        }
    }

    #[test]
    fn land_higher_than_the_level_is_not_said_to_be_off_the_map() {
        let mut s = State::new();
        let run = Run::new(now_ms() / HOUR_MS * HOUR_MS);
        scene_aloft(&mut s, Field::TemperatureAloft);
        assert!(!map_notes(&s).iter().any(|note| note.contains("higher")));
        let denver = geo::Point::from_lat_lon(39.7, -105.0);
        let mut picture = Picture::example(Field::TemperatureAloft, run, Lead::hours(7));
        let cell = picture.grid.cell(denver).unwrap();
        for row in 0..40 {
            picture.codes[cell + row * 640 - 20 * 640 - 20..][..40].fill(0);
        }
        assert!(
            is_buried(&picture, denver)
                && !is_buried(&picture, geo::Point::from_lat_lon(35.0, -90.0))
                && !is_buried(&picture, geo::Point::from_lat_lon(60.0, -90.0))
        );
        s.show_example_forecast(model("gfs"), run, vec![Lead::hours(7)], vec![picture]);
        s.pointer = Some(s.camera.project(denver, s.size));
        assert!(is_underground(&s, Side::Left));
        assert_eq!(map_notes(&s), ["Stripes are where the land is higher than this"]);
    }
}
