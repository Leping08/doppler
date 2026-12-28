//! Reads the Weather Service's forecast for a place: its halves of days, its hours, and the days they make up.
//!
//! <https://www.weather.gov/documentation/services-web-api> has the format. Numbers may one day come with their unit beside them
//! rather than as bare figures and words, so both are read.

use jiff::civil::Date;
use jiff::fmt::temporal::Pieces;
use jiff::tz::TimeZone;
use jiff::{Timestamp, Zoned};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::net::Result;

const MPS_PER_MPH: f64 = 0.447_04;
const MPS_PER_KMH: f64 = 1.0 / 3.6;
/// Less likely than this, in percent, rain or snow is only spoken of beside the sky.
const LIKELY: u8 = 30;

/// What the weather will be, as far as a small picture can tell.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Clear,
    PartlyCloudy,
    MostlyCloudy,
    Cloudy,
    Fog,
    /// Smoke, dust or haze.
    Haze,
    Rain,
    Storms,
    Snow,
    /// Rain with snow, or sleet.
    Mixed,
    FreezingRain,
    /// A hurricane or a tropical storm.
    Hurricane,
    /// Nothing that's known here. The words still tell.
    Unknown,
}

impl Kind {
    /// From the service's own code, such as `tsra_sct`: <https://api.weather.gov/icons>.
    fn from_code(code: &str) -> Self {
        match code.strip_prefix("wind_").unwrap_or(code) {
            "skc" | "few" | "hot" => Kind::Clear,
            "sct" => Kind::PartlyCloudy,
            "bkn" => Kind::MostlyCloudy,
            "ovc" => Kind::Cloudy,
            "fog" => Kind::Fog,
            "dust" | "smoke" | "haze" => Kind::Haze,
            "rain" | "rain_showers" | "rain_showers_hi" => Kind::Rain,
            "tsra" | "tsra_sct" | "tsra_hi" | "tornado" => Kind::Storms,
            "snow" | "blizzard" => Kind::Snow,
            "rain_snow" | "rain_sleet" | "snow_sleet" | "sleet" => Kind::Mixed,
            "fzra" | "rain_fzra" | "snow_fzra" => Kind::FreezingRain,
            "hurricane" | "tropical_storm" => Kind::Hurricane,
            _ => Kind::Unknown,
        }
    }

    /// From the short words, where there's no code to go by.
    fn from_words(words: &str) -> Self {
        let words = words.to_lowercase();
        let says = |some: &[&str]| some.iter().any(|word| words.contains(word));
        match () {
            () if says(&["hurricane", "tropical"]) => Kind::Hurricane,
            () if says(&["thunder", "tornado"]) => Kind::Storms,
            () if says(&["freezing rain", "freezing drizzle"]) => Kind::FreezingRain,
            () if says(&["sleet", "wintry"]) || says(&["snow"]) && says(&["rain"]) => Kind::Mixed,
            () if says(&["snow", "flurries", "blizzard"]) => Kind::Snow,
            () if says(&["rain", "showers", "drizzle"]) => Kind::Rain,
            () if says(&["fog"]) => Kind::Fog,
            () if says(&["haze", "smoke", "dust"]) => Kind::Haze,
            () if says(&["mostly cloudy", "partly sunny"]) => Kind::MostlyCloudy,
            () if says(&["partly cloudy", "mostly sunny"]) => Kind::PartlyCloudy,
            () if says(&["cloudy", "overcast"]) => Kind::Cloudy,
            () if says(&["sunny", "clear"]) => Kind::Clear,
            () => Kind::Unknown,
        }
    }

    pub fn is_wet(self) -> bool {
        matches!(self, Kind::Rain | Kind::Storms | Kind::Snow | Kind::Mixed | Kind::FreezingRain | Kind::Hurricane)
    }

    /// In a word or two, by day or by night.
    pub fn words(self, by_day: bool) -> &'static str {
        match self {
            Kind::Clear if by_day => "Sunny",
            Kind::Clear => "Clear",
            Kind::PartlyCloudy => "Partly cloudy",
            Kind::MostlyCloudy => "Mostly cloudy",
            Kind::Cloudy => "Cloudy",
            Kind::Fog => "Fog",
            Kind::Haze => "Haze",
            Kind::Rain => "Rain",
            Kind::Storms => "Storms",
            Kind::Snow => "Snow",
            Kind::Mixed => "Rain and snow",
            Kind::FreezingRain => "Freezing rain",
            Kind::Hurricane => "Tropical storm",
            Kind::Unknown => "",
        }
    }
}

/// The kind a link such as `https://api.weather.gov/icons/land/day/sct/snow,20?size=medium` stands for. One with two halves goes by
/// the likelier rain or snow, or by its first half's sky when neither is likely.
fn kind(icon: &str, words: &str) -> Kind {
    let path = icon.split('?').next().unwrap_or_default();
    let codes = path.split_once("/day/").or(path.split_once("/night/")).map_or("", |(_, codes)| codes);
    let known = codes.split('/').map(|code| {
        let (code, chance) = code.split_once(',').unwrap_or((code, ""));
        (Kind::from_code(code), chance.parse::<u8>().ok())
    });
    let telling = |&(kind, chance): &(Kind, Option<u8>)| match (kind.is_wet(), chance) {
        (true, Some(..LIKELY)) => (0, 0),
        (true, chance) => (2, chance.unwrap_or(100)),
        _ => (1, 0),
    };
    // The last of equals is the one taken, and the first half should be.
    let known: Vec<_> = known.filter(|(kind, _)| *kind != Kind::Unknown).collect();
    match known.iter().rev().max_by_key(|known| telling(known)).map(|known| known.0) {
        // Its codes have only the one of them.
        Some(Kind::Rain | Kind::Snow) if words.contains("Rain And Snow") || words.contains("Snow And Rain") => Kind::Mixed,
        Some(kind) => kind,
        None => Kind::from_words(words),
    }
}

/// In metres per second.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Wind {
    pub least: f64,
    pub most: f64,
}

/// Half a day, or an hour of one.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Period {
    pub starts: Timestamp,
    pub ends: Timestamp,
    pub by_day: bool,
    /// In Celsius: the high of a day, the low of a night, or that of the hour.
    pub temperature: Option<f64>,
    /// The chance of rain or snow, in percent.
    pub chance: Option<u8>,
    pub wind: Option<Wind>,
    /// Where it blows from, such as "NNE".
    pub from: Option<String>,
    pub gusts: Option<f64>,
    pub kind: Kind,
    /// Such as "Light Rain Likely".
    pub short: String,
    /// In whole sentences, less those on the wind and the chance of rain when they've been read, which are told in the user's units.
    pub words: String,
}

/// The next week somewhere, as half days.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Forecast {
    /// When the Weather Service made it.
    pub made: Timestamp,
    #[serde(with = "jiff::fmt::serde::tz::required")]
    pub zone: TimeZone,
    pub halves: Vec<Period>,
}

/// One date there, and the night after it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Day<'a> {
    pub date: Date,
    /// `None` once the day is over, or when the forecast ends before it.
    pub day: Option<&'a Period>,
    pub night: Option<&'a Period>,
}

impl<'a> Day<'a> {
    pub fn high(&self) -> Option<f64> {
        self.day?.temperature
    }

    pub fn low(&self) -> Option<f64> {
        self.night?.temperature
    }

    /// What stands for the whole of it: the day, or the night when that's all that's left.
    pub fn main(&self) -> &'a Period {
        self.day.or(self.night).expect("a day is made from a half")
    }

    /// The likelier of its two halves.
    pub fn chance(&self) -> Option<u8> {
        [self.day, self.night].into_iter().flatten().filter_map(|half| half.chance).max()
    }

    pub fn starts(&self) -> Timestamp {
        self.main().starts
    }

    pub fn ends(&self) -> Timestamp {
        self.night.or(self.day).expect("a day is made from a half").ends
    }

    /// Its hours that aren't over, from the start of its day to the end of its night, as its high and low are.
    pub fn hours<'h>(&self, hours: &'h [Period], now: Timestamp) -> &'h [Period] {
        let from = hours.partition_point(|hour| hour.ends <= now || hour.starts < self.starts() && hour.ends <= self.starts());
        let to = hours.partition_point(|hour| hour.starts < self.ends());
        hours.get(from..to).unwrap_or_default()
    }
}

impl Forecast {
    /// The days that aren't over, each with the night after it. What's left of last night, before dawn, is the end of the day before.
    pub fn days(&self, now: Timestamp) -> Vec<Day<'_>> {
        let mut days: Vec<Day> = Vec::new();
        for half in self.halves.iter().filter(|half| half.ends > now) {
            let starts = half.starts.to_zoned(self.zone.clone());
            let before_dawn = !half.by_day && starts.hour() < 12;
            let date = if before_dawn { starts.date().yesterday().unwrap_or(starts.date()) } else { starts.date() };
            if days.last().is_none_or(|day| day.date != date) {
                days.push(Day { date, day: None, night: None });
            }
            let Some(day) = days.last_mut() else { continue };
            *(if half.by_day { &mut day.day } else { &mut day.night }) = Some(half);
        }
        days
    }

    /// The time there.
    pub fn there(&self, now: Timestamp) -> Zoned {
        now.to_zoned(self.zone.clone())
    }
}

/// What the service has for a spot.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Spot {
    Covered(Links),
    None(Nowhere),
}

/// Why there's no forecast somewhere.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Nowhere {
    /// Outside the United States and its territories.
    Abroad,
    /// It has forecasts for boats there, but none of this kind.
    AtSea,
    /// It's in the country, and yet the service has none for it.
    Missing,
}

/// Where a spot's forecasts are.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Links {
    pub halves: String,
    pub hours: Option<String>,
    #[serde(with = "jiff::fmt::serde::tz::optional")]
    pub zone: Option<TimeZone>,
}

/// The half days, on the clock of the place's own time zone if that's known.
pub fn forecast(json: &[u8], zone: Option<TimeZone>) -> Result<Forecast> {
    let given = serde_json::from_slice::<Answer>(json)?.properties;
    let made = given.update_time.or(given.generated_at).ok_or("a forecast that doesn't say when it was made")?;
    let zone = zone.or_else(|| given.periods.iter().find_map(|half| clock_of(half.start_time.as_deref()?))).ok_or("a forecast on no known clock")?;
    Ok(Forecast { made, zone, halves: periods(given.periods)? })
}

pub fn hours(json: &[u8]) -> Result<Vec<Period>> {
    periods(serde_json::from_slice::<Answer>(json)?.properties.periods)
}

pub fn spot(json: &[u8]) -> Result<Spot> {
    #[derive(Deserialize)]
    struct Answer {
        properties: Properties,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Properties {
        r#type: Option<String>,
        forecast: Option<String>,
        forecast_hourly: Option<String>,
        time_zone: Option<String>,
    }
    let given = serde_json::from_slice::<Answer>(json)?.properties;
    // Only ever the service's own, whatever an answer says.
    let own = |link: String| Some(link).filter(|link| link.starts_with(crate::zones::SERVICE));
    let Some(halves) = given.forecast.and_then(own) else {
        return Ok(Spot::None(if given.r#type.as_deref() == Some("marine") { Nowhere::AtSea } else { Nowhere::Missing }));
    };
    let zone = given.time_zone.and_then(|name| TimeZone::get(&name).ok());
    Ok(Spot::Covered(Links { halves, hours: given.forecast_hourly.and_then(own), zone }))
}

// ---- as it's given

#[derive(Deserialize)]
struct Answer {
    properties: Properties,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Properties {
    update_time: Option<Timestamp>,
    generated_at: Option<Timestamp>,
    periods: Vec<Given>,
}

/// A period as it's given. Anything that may be missing is let be missing, since the rest is still of use.
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Given {
    start_time: Option<String>,
    end_time: Option<String>,
    is_daytime: Option<bool>,
    temperature: Value,
    temperature_unit: Option<String>,
    probability_of_precipitation: Value,
    wind_speed: Value,
    wind_gust: Value,
    wind_direction: Option<String>,
    icon: Option<String>,
    short_forecast: Option<String>,
    detailed_forecast: Option<String>,
}

impl Given {
    /// `None` if it doesn't say when it is, or whether it's a day: a night taken for a day would make up a high.
    fn read(self) -> Option<Period> {
        let (starts, ends): (Timestamp, Timestamp) = (self.start_time?.parse().ok()?, self.end_time?.parse().ok()?);
        let by_day = self.is_daytime?;
        if ends <= starts {
            return None;
        }
        let (short, words) = (self.short_forecast.unwrap_or_default(), self.detailed_forecast.unwrap_or_default());
        let wind = speeds(&self.wind_speed);
        let chance = self.probability_of_precipitation.get("value").and_then(Value::as_f64).map(|chance| chance.clamp(0.0, 100.0).round() as u8);
        Some(Period {
            starts,
            ends,
            by_day,
            temperature: temperature(&self.temperature, self.temperature_unit.as_deref()),
            chance,
            wind,
            from: self.wind_direction.filter(|from| !from.is_empty()),
            gusts: speeds(&self.wind_gust).map(|gusts| gusts.most).or_else(|| gusts_in(&words)),
            kind: kind(self.icon.as_deref().unwrap_or_default(), &short),
            words: without(&words, wind.is_some(), chance.is_some()),
            short,
        })
    }
}

/// In Celsius, from a figure with its unit beside it or from the two together.
fn temperature(given: &Value, unit: Option<&str>) -> Option<f64> {
    let (degrees, unit) = match given.as_f64() {
        Some(degrees) => (degrees, unit?),
        None => (given.get("value")?.as_f64()?, given.get("unitCode")?.as_str()?.rsplit(':').next()?),
    };
    match unit {
        "F" | "degF" => Some((degrees - 32.0) / 1.8),
        "C" | "degC" => Some(degrees),
        _ => None,
    }
}

fn per_unit(unit: &str) -> Option<f64> {
    match unit.trim_end_matches('.') {
        "mph" => Some(MPS_PER_MPH),
        "km/h" | "kph" | "km_h-1" => Some(MPS_PER_KMH),
        "m/s" | "m_s-1" => Some(1.0),
        _ => None,
    }
}

/// From words such as "5 to 10 mph", or from figures with their unit.
fn speeds(given: &Value) -> Option<Wind> {
    if let Some(words) = given.as_str() {
        let unit = per_unit(words.split_whitespace().last()?)?;
        let mut speeds = words.split_whitespace().filter_map(|word| word.parse::<f64>().ok());
        let least = speeds.next()?;
        return Some(Wind { least: least * unit, most: speeds.next().unwrap_or(least) * unit });
    }
    let unit = per_unit(given.get("unitCode")?.as_str()?.rsplit(':').next()?)?;
    let figure = |name: &str| given.get(name).and_then(Value::as_f64).map(|speed| speed * unit);
    let one = figure("value");
    let (least, most) = (figure("minValue").or(one), figure("maxValue").or(one));
    Some(Wind { least: least.or(most)?, most: most.or(least)? })
}

/// Half days give their gusts only in words: "with gusts as high as 58 mph".
fn gusts_in(words: &str) -> Option<f64> {
    let mut after = words.split_once("gusts as high as ")?.1.split_whitespace();
    Some(after.next()?.parse::<f64>().ok()? * per_unit(after.next()?)?)
}

/// The words less the sentences on what's shown in figures beside them, in the user's own units.
fn without(words: &str, wind: bool, chance: bool) -> String {
    let told = |sentence: &str| {
        let speaks_of_wind = sentence.to_lowercase().contains("wind") && ["mph", "km/h"].iter().any(|unit| sentence.contains(unit));
        wind && speaks_of_wind || chance && sentence.starts_with("Chance of precipitation is")
    };
    words
        .trim()
        .trim_end_matches('.')
        .split(". ")
        .filter(|sentence| !sentence.is_empty() && !told(sentence))
        .map(|sentence| format!("{sentence}."))
        .collect::<Vec<_>>()
        .join(" ")
}

/// The periods that can be read, in order.
fn periods(given: Vec<Given>) -> Result<Vec<Period>> {
    let mut periods: Vec<_> = given.into_iter().filter_map(Given::read).collect();
    periods.sort_by_key(|period| period.starts);
    if periods.is_empty() { Err("a forecast with nothing in it".into()) } else { Ok(periods) }
}

/// The clock its times were written by, for a place whose time zone isn't known.
fn clock_of(time: &str) -> Option<TimeZone> {
    Some(TimeZone::fixed(Pieces::parse(time).ok()?.to_numeric_offset()?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::week::example;

    fn time(at: &str) -> Timestamp {
        at.parse().unwrap()
    }

    /// A forecast of the halves given by name of day or night, when each starts and its temperature, on Denver's clock.
    fn made_of(halves: &[(&str, bool, i64)]) -> Forecast {
        let periods: Vec<String> = halves
            .iter()
            .map(|(starts, by_day, degrees)| {
                let ends = time(starts) + jiff::SignedDuration::from_hours(12);
                format!(r#"{{"startTime":"{starts}","endTime":"{ends}","isDaytime":{by_day},"temperature":{degrees},"temperatureUnit":"F"}}"#)
            })
            .collect();
        let json = format!(r#"{{"properties":{{"updateTime":"2026-12-27T18:31:24+00:00","periods":[{}]}}}}"#, periods.join(","));
        forecast(json.as_bytes(), TimeZone::get("America/Denver").ok()).unwrap()
    }

    /// Each day's date with its high and low in Fahrenheit.
    fn told(days: &[Day]) -> Vec<(String, Option<i64>, Option<i64>)> {
        let degrees = |celsius: Option<f64>| celsius.map(|celsius| (celsius * 1.8 + 32.0).round() as i64);
        days.iter().map(|day| (day.date.strftime("%a %-d").to_string(), degrees(day.high()), degrees(day.low()))).collect()
    }

    #[test]
    fn a_real_forecast_becomes_seven_days_with_highs_and_lows() {
        let forecast = example::forecast();
        let days = forecast.days(example::now());
        let expected =
            [("Sun 27", 44, 28), ("Mon 28", 45, 31), ("Tue 29", 44, 34), ("Wed 30", 47, 39), ("Thu 31", 50, 39), ("Fri 1", 51, 36), ("Sat 2", 42, 29)];
        assert_eq!(told(&days), expected.map(|(date, high, low)| (date.to_owned(), Some(high), Some(low))));
        assert_eq!(
            days.iter().map(|day| day.main().kind).collect::<Vec<_>>(),
            [Kind::Clear, Kind::MostlyCloudy, Kind::MostlyCloudy, Kind::Snow, Kind::Rain, Kind::Rain, Kind::Mixed]
        );
        assert_eq!(days.iter().map(|day| day.chance().unwrap()).collect::<Vec<_>>(), example::CHANCES);
        assert_eq!(forecast.made, time("2026-12-27T18:31:24Z"));
    }

    #[test]
    fn a_day_that_is_over_has_no_high_and_none_is_made_up() {
        let forecast = example::forecast();
        let evening = forecast.days(time("2026-12-28T01:00:00Z"));
        assert_eq!(told(&evening)[0], ("Sun 27".into(), None, Some(28)));
        assert!(evening[0].day.is_none() && !evening[0].main().by_day);
        assert!(forecast.days(time("2027-02-01T00:00:00Z")).is_empty(), "an old forecast has nothing left to say");
    }

    #[test]
    fn what_is_left_of_the_night_before_dawn_belongs_to_the_day_before() {
        let forecast = made_of(&[
            ("2026-12-28T02:00:00-07:00", false, 20),
            ("2026-12-28T06:00:00-07:00", true, 45),
            ("2026-12-28T18:00:00-07:00", false, 31),
            ("2026-12-29T06:00:00-07:00", true, 44),
        ]);
        let days = forecast.days(time("2026-12-28T09:30:00Z"));
        assert_eq!(told(&days), [("Sun 27".into(), None, Some(20)), ("Mon 28".into(), Some(45), Some(31)), ("Tue 29".into(), Some(44), None)]);
    }

    #[test]
    fn a_day_is_the_places_own_and_not_the_viewers() {
        let guam = r#"{"properties":{"updateTime":"2026-12-27T18:31:24+00:00","periods":[{"startTime":"2026-12-28T06:00:00+10:00","endTime":"2026-12-28T18:00:00+10:00","isDaytime":true,"temperature":86,"temperatureUnit":"F"}]}}"#;
        for zone in [TimeZone::get("Pacific/Guam").ok(), None] {
            let forecast = forecast(guam.as_bytes(), zone).unwrap();
            let now = time("2026-12-27T21:00:00Z");
            assert_eq!(told(&forecast.days(now))[0].0, "Mon 28", "it's still Sunday in most of the country");
            assert_eq!(forecast.there(now).strftime("%a %-I %p").to_string(), "Mon 7 AM");
        }
    }

    #[test]
    fn a_days_hours_run_from_its_morning_to_the_end_of_its_night() {
        let (forecast, hours, now) = (example::forecast(), example::hours(), example::now());
        let days = forecast.days(now);
        let span = |day: &Day, now| {
            let hours = day.hours(&hours, now);
            let at = |hour: &Period| forecast.there(hour.starts).strftime("%a %-I %p").to_string();
            (hours.len(), hours.first().map(at), hours.last().map(at))
        };
        assert_eq!(span(&days[0], now), (15, Some("Sun 3 PM".into()), Some("Mon 5 AM".into())), "the ones that are over are gone");
        assert_eq!(span(&days[1], now), (24, Some("Mon 6 AM".into()), Some("Tue 5 AM".into())));
        assert_eq!(span(&days[6], now), (21, Some("Sat 6 AM".into()), Some("Sun 2 AM".into())), "they stop before the days do");
        assert_eq!(days[1].hours(&[], now), &[]);
        let warmest = days[1].hours(&hours, now).iter().filter_map(|hour| hour.temperature).fold(f64::MIN, f64::max);
        assert_eq!(told(&days)[1].1, Some((warmest * 1.8 + 32.0).round() as i64));
    }

    #[test]
    fn a_picture_stands_for_the_likelier_rain_but_not_for_a_slight_chance() {
        let of = |codes: &str, words: &str| kind(&format!("https://api.weather.gov/icons/land/day/{codes}?size=medium"), words);
        assert_eq!([of("rain,80/rain,100", ""), of("tsra_sct,40/rain,30", ""), of("rain,30/snow,60", "")], [Kind::Rain, Kind::Storms, Kind::Snow]);
        assert_eq!(of("sct/snow,20", "Mostly Sunny then Slight Chance Rain And Snow"), Kind::PartlyCloudy);
        assert_eq!(of("snow,20/sct", ""), Kind::PartlyCloudy);
        assert_eq!(of("rain,20", ""), Kind::Rain, "there's nothing else to show");
        assert_eq!(of("snow,80", "Rain And Snow"), Kind::Mixed);
        assert_eq!([of("few/ovc", ""), of("wind_bkn", ""), of("blizzard", "")], [Kind::Clear, Kind::MostlyCloudy, Kind::Snow]);
    }

    #[test]
    fn a_picture_comes_from_the_words_when_the_code_is_new_or_missing() {
        let of = |words: &str| [kind("", words), kind("https://api.weather.gov/icons/land/day/frogs,40?size=medium", words)];
        for (words, expected) in [
            ("Chance Showers And Thunderstorms", Kind::Storms),
            ("Slight Chance Freezing Rain", Kind::FreezingRain),
            ("Rain And Snow Likely", Kind::Mixed),
            ("Light Snow", Kind::Snow),
            ("Patchy Fog", Kind::Fog),
            ("Mostly Cloudy", Kind::MostlyCloudy),
            ("Cloudy", Kind::Cloudy),
            ("Mostly Clear", Kind::Clear),
            ("Frogs", Kind::Unknown),
        ] {
            assert_eq!(of(words), [expected; 2], "{words}");
        }
    }

    #[test]
    fn numbers_are_read_with_their_unit_beside_them_or_in_words() {
        let read = |json: &str| -> Value { serde_json::from_str(json).unwrap() };
        assert_eq!(temperature(&read("50"), Some("F")), Some(10.0));
        assert_eq!(temperature(&read("10"), Some("C")), Some(10.0));
        assert_eq!(temperature(&read(r#"{"unitCode":"wmoUnit:degC","value":10}"#), None), Some(10.0));
        assert!(
            [temperature(&read("50"), None), temperature(&read("null"), Some("F")), temperature(&read(r#"{"unitCode":"wmoUnit:degC","value":null}"#), None)]
                .iter()
                .all(Option::is_none)
        );

        let near = |wind: Option<Wind>, least: f64, most: f64| wind.is_some_and(|wind| (wind.least - least).abs() < 0.01 && (wind.most - most).abs() < 0.01);
        assert!(near(speeds(&read(r#""5 to 10 mph""#)), 2.235, 4.470));
        assert!(near(speeds(&read(r#""36 km/h""#)), 10.0, 10.0));
        assert!(near(speeds(&read(r#""0 mph""#)), 0.0, 0.0));
        assert!(near(speeds(&read(r#"{"unitCode":"wmoUnit:km_h-1","minValue":18,"maxValue":36}"#)), 5.0, 10.0));
        assert!(near(speeds(&read(r#"{"unitCode":"wmoUnit:km_h-1","value":36}"#)), 10.0, 10.0));
        assert!(["null", r#""calm""#, r#""""#, r#"{"value":5}"#].iter().all(|json| speeds(&read(json)).is_none()));
    }

    #[test]
    fn the_words_leave_out_what_is_shown_in_figures_beside_them() {
        let words = "Rain. Cloudy, with a high near 53. Northeast wind 14 to 31 mph, with gusts as high as 58 mph. Chance of precipitation is 100%. New rainfall amounts between 2 and 3 inches possible.";
        assert_eq!(without(words, true, true), "Rain. Cloudy, with a high near 53. New rainfall amounts between 2 and 3 inches possible.");
        assert_eq!(without(words, false, false), words, "they're all there is when the figures couldn't be read");
        assert_eq!(without("Sunny, with wind chill values as low as -5.", true, true), "Sunny, with wind chill values as low as -5.");
        assert_eq!(without("", true, true), "");
        assert!((gusts_in(words).unwrap() - 58.0 * MPS_PER_MPH).abs() < 1e-9 && gusts_in("Sunny.").is_none());
    }

    #[test]
    fn a_forecast_that_lacks_something_still_tells_the_rest() {
        let bare = r#"{"properties":{"generatedAt":"2026-12-27T18:31:24+00:00","periods":[{"startTime":"2026-12-28T06:00:00-07:00","endTime":"2026-12-28T18:00:00-07:00","isDaytime":true,"probabilityOfPrecipitation":{"value":null}}]}}"#;
        let half = forecast(bare.as_bytes(), None).unwrap().halves.remove(0);
        assert_eq!((half.temperature, half.chance, half.wind, half.kind), (None, None, None, Kind::Unknown));
        for json in [
            "",
            "{}",
            r#"{"properties":{"updateTime":"2026-12-27T18:31:24+00:00","periods":[]}}"#,
            &bare.replace("generatedAt", "at"),
            &bare.replace("2026-12-28T18", "2026-12-28T01"),
        ] {
            assert!(forecast(json.as_bytes(), None).is_err(), "{json}");
        }
        let period = bare.split_once("[").unwrap().1.trim_end_matches("]}}");
        for unread in ["{}".to_owned(), period.replace("true", "null"), period.replacen("\"2026-12-28T06:00:00-07:00\"", "null", 1)] {
            let both = bare.replace("[", &format!("[{unread},"));
            assert_eq!(forecast(both.as_bytes(), None).unwrap().halves.len(), 1, "{both}");
        }
    }

    #[test]
    fn a_spot_has_links_or_a_reason_for_none() {
        let land = r#"{"properties":{"type":"land","forecast":"https://api.weather.gov/gridpoints/SLC/100,175/forecast","forecastHourly":"https://api.weather.gov/gridpoints/SLC/100,175/forecast/hourly","timeZone":"America/Denver"}}"#;
        let Spot::Covered(links) = spot(land.as_bytes()).unwrap() else { panic!("it's on land") };
        assert!(links.halves.ends_with("/forecast") && links.hours.unwrap().ends_with("/hourly") && links.zone == TimeZone::get("America/Denver").ok());
        let sea = r#"{"properties":{"type":"marine","forecast":null,"forecastHourly":null,"timeZone":"America/Chicago"}}"#;
        assert_eq!(spot(sea.as_bytes()).unwrap(), Spot::None(Nowhere::AtSea));
        assert_eq!(spot(sea.replace("marine", "land").as_bytes()).unwrap(), Spot::None(Nowhere::Missing));
        assert_eq!(spot(land.replace("https://api.weather.gov/", "https://elsewhere.example/").as_bytes()).unwrap(), Spot::None(Nowhere::Missing));
        assert!(spot(b"<html>").is_err());
    }
}
