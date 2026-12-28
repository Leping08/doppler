//! Looks up which National Weather Service zones a place lies in, for alerts that name zones rather
//! than draw a shape, and which time zone.
//!
//! On land a place has three: its county, which watches, floods and civil emergencies name, a forecast zone for winter,
//! wind, heat and coasts, and a fire weather zone for red flag warnings. At sea it has only a forecast zone.

use std::collections::HashMap;
use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant};

use serde::Deserialize;

use crate::geo::Point;
use crate::net::{Client, Result};
use crate::threads;

/// The Weather Service.
pub const SERVICE: &str = "https://api.weather.gov/";
const RETRY: Duration = Duration::from_secs(60);
/// The service has said it doesn't cover a place. It's sometimes wrong, so it's asked again.
const RECHECK: Duration = Duration::from_secs(3600);
/// Zones are redrawn about twice a year, and a place left with an old one would miss its warnings.
const REFRESH: Duration = Duration::from_secs(24 * 3600);
/// Before the code of a fire weather zone, such as `fire/OKZ025`: `OKZ025` alone is a forecast zone, and may be other ground.
pub const FIRE: &str = "fire/";

/// Whether these are all the zones that a warning for a place could name. Versions up to 0.2 kept no fire weather zone.
pub fn is_complete(zones: &[String]) -> bool {
    let on_land = zones.iter().any(|z| is_county(z));
    if on_land {
        zones.iter().any(|z| z.starts_with(FIRE)) && zones.iter().any(|z| !z.starts_with(FIRE) && !is_county(z))
    } else {
        zones.iter().any(|z| !z.starts_with(FIRE))
    }
}

/// Replaces a place's zones with those just found, unless it had more: the service sometimes leaves one out, or wrongly
/// says it doesn't cover a place. Says whether anything changed.
pub fn take(zones: &mut Vec<String>, outside: &mut bool, found: &[String]) -> bool {
    let poorer = !is_complete(found) && found.len() < zones.len();
    if poorer || zones == found && *outside == found.is_empty() {
        return false;
    }
    (*zones, *outside) = (found.to_vec(), found.is_empty());
    true
}

/// Whether an alert for `zone` is for a place in `own`. A code that ends in 000 is a whole state's.
pub fn is_in(zone: &str, own: &[String]) -> bool {
    match zone.strip_suffix("000") {
        Some(state) => own.iter().any(|z| z.len() == zone.len() && z.starts_with(state)),
        None => own.iter().any(|z| z == zone),
    }
}

/// The zone a link such as `https://api.weather.gov/zones/fire/OKZ025` is to.
pub fn linked(link: &str) -> Option<String> {
    let mut parts = link.rsplit('/');
    let code = parts.next().filter(|code| !code.is_empty())?;
    Some(if parts.next() == Some("fire") { format!("{FIRE}{code}") } else { code.to_owned() })
}

/// Where the service tells about some coordinates: their zones, their time zone and where their forecasts are.
pub fn about(at: &str) -> String {
    format!("{SERVICE}points/{at}")
}

/// A place as the service is asked about it. It takes at most four decimals, about 11 metres.
pub fn coordinates(at: Point) -> String {
    format!("{:.4},{:.4}", at.lat(), at.lon())
}

/// Asks about each place once at a time, and again a while after a failure.
pub struct Finder {
    ask: Sender<String>,
    /// Places being asked about, and those that failed with when to try again.
    asked: HashMap<String, Option<Instant>>,
    /// When each place's zones were last found.
    found: HashMap<String, Instant>,
}

impl Finder {
    /// `publish` hears the coordinates asked about and their zones: none for a place the service
    /// doesn't cover, and `None` when it can't be asked. Then their time zone, such as `America/Chicago`.
    pub fn start(publish: impl Fn(String, Option<Vec<String>>, Option<String>) + Send + 'static) -> Self {
        let answer = move |asked: Receiver<String>| {
            let client = Client::new();
            for at in asked {
                let (found, time_zone) = look_up(&client, &at);
                publish(at, found, time_zone);
            }
        };
        Self { ask: threads::listen("zone-finder", answer), asked: HashMap::new(), found: HashMap::new() }
    }

    /// An answer is on its way.
    pub fn is_asking(&self) -> bool {
        self.asked.values().any(Option::is_none)
    }

    /// Looks a place up again, whether or not its zones are known, unless that was done lately.
    pub fn refresh(&mut self, at: String, now: Instant) {
        if self.found.get(&at).is_none_or(|found| now >= *found + REFRESH) {
            self.find(at, now);
        }
    }

    pub fn find(&mut self, at: String, now: Instant) {
        let waiting = self.asked.get(&at).is_some_and(|again| again.is_none_or(|again| now < again));
        if !waiting && self.ask.send(at.clone()).is_ok() {
            self.asked.insert(at, None);
        }
    }

    pub fn heard(&mut self, at: &str, found: Option<&[String]>, now: Instant) {
        let again = match found {
            None => RETRY,
            Some([]) => RECHECK,
            Some(zones) if !is_complete(zones) => RETRY,
            Some(_) => {
                self.asked.remove(at);
                self.found.insert(at.to_owned(), now);
                return;
            }
        };
        self.asked.insert(at.to_owned(), Some(now + again));
    }
}

/// The zones and the time zone at some coordinates, as [`Finder::start`] publishes them.
fn look_up(client: &Client, at: &str) -> (Option<Vec<String>>, Option<String>) {
    let answer = client.text(&about(at));
    let time_zone = answer.as_ref().ok().and_then(|json| time_zone(json));
    let found = match answer.and_then(|json| parse(&json)) {
        Err(error) if is_outside(&*error) => Some(Vec::new()),
        Err(error) => {
            eprintln!("zones: {error}");
            None
        }
        Ok(zones) => Some(zones),
    };
    (found, time_zone)
}

fn is_county(zone: &str) -> bool {
    zone.get(2..3) == Some("C")
}

/// The service answers "not found" for a place it doesn't cover, such as one in Canada.
fn is_outside(error: &(dyn std::error::Error + Send + Sync + 'static)) -> bool {
    matches!(error.downcast_ref(), Some(ureq::Error::StatusCode(404)))
}

/// The county, the forecast zone and the fire weather zone, as many as are given.
fn parse(json: &str) -> Result<Vec<String>> {
    #[derive(Deserialize)]
    struct Answer {
        properties: Properties,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Properties {
        r#type: Option<String>,
        county: Option<String>,
        forecast_zone: Option<String>,
        fire_weather_zone: Option<String>,
    }
    let p = serde_json::from_str::<Answer>(json)?.properties;
    // Without its county, a place on land would seem clear of every watch.
    if p.county.is_none() && p.r#type.as_deref() != Some("marine") {
        return Err("no county given".into());
    }
    let zones: Vec<String> = [p.county, p.forecast_zone, p.fire_weather_zone].into_iter().flatten().filter_map(|link| linked(&link)).collect();
    if zones.is_empty() { Err("no zones given".into()) } else { Ok(zones) }
}

/// Apart from the zones, since alerts mustn't depend on it.
fn time_zone(json: &str) -> Option<String> {
    let answer: serde_json::Value = serde_json::from_str(json).ok()?;
    Some(answer.pointer("/properties/timeZone")?.as_str()?.to_owned())
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;

    #[test]
    fn a_place_has_three_zones_on_land_and_one_at_sea() {
        let land = r#"{"properties":{"type":"land","county":"https://api.weather.gov/zones/county/OKC109","forecastZone":"https://api.weather.gov/zones/forecast/OKZ025","fireWeatherZone":"https://api.weather.gov/zones/fire/OKZ025"}}"#;
        assert_eq!(parse(land).unwrap(), ["OKC109", "OKZ025", "fire/OKZ025"]);
        let sea = r#"{"properties":{"type":"marine","forecastZone":"https://api.weather.gov/zones/forecast/GMZ046"}}"#;
        assert_eq!(parse(sea).unwrap(), ["GMZ046"]);
    }

    #[test]
    fn an_answer_without_a_county_is_not_taken_as_complete() {
        for json in [
            r#"{"properties":{"type":"land","county":null,"forecastZone":"https://api.weather.gov/zones/forecast/OKZ025"}}"#,
            r#"{"properties":{"type":"marine","forecastZone":null}}"#,
            r#"{"title":"Data Unavailable For Requested Point","status":404}"#,
            "",
        ] {
            assert!(parse(json).is_err(), "{json}");
        }
    }

    #[test]
    fn a_place_on_land_is_not_checked_until_it_has_all_three() {
        let complete = |zones: &[&str]| is_complete(&zones.iter().map(|z| z.to_string()).collect::<Vec<_>>());
        assert!(complete(&["OKC109", "OKZ025", "fire/OKZ025"]) && complete(&["GMZ056"]));
        for lacking in [&[][..], &["OKC109"], &["OKC109", "OKZ025"], &["OKC109", "fire/OKZ025"], &["fire/OKZ025"]] {
            assert!(!complete(lacking), "{lacking:?}");
        }
        let partial = r#"{"properties":{"type":"land","county":"https://api.weather.gov/zones/county/OKC109","forecastZone":"https://api.weather.gov/zones/forecast/OKZ025","fireWeatherZone":null}}"#;
        assert_eq!(parse(partial).unwrap(), ["OKC109", "OKZ025"], "what is given can be used meanwhile");
    }

    #[test]
    fn an_answer_that_lacks_a_zone_never_replaces_one_that_has_it() {
        let own = |zones: &[&str]| zones.iter().map(|z| z.to_string()).collect::<Vec<_>>();
        let (all, some) = (own(&["OKC109", "OKZ025", "fire/OKZ025"]), own(&["OKC109", "OKZ025"]));
        let after = |had: &[String], found: &[String]| {
            let (mut zones, mut outside) = (had.to_vec(), false);
            take(&mut zones, &mut outside, found);
            (zones, outside)
        };
        assert_eq!(after(&some, &all), (all.clone(), false));
        assert_eq!(after(&all, &some), (all.clone(), false));
        assert_eq!([after(&all, &[]), after(&some, &[])], [(all.clone(), false), (some.clone(), false)], "it can't have left the country");
        assert_eq!(after(&[], &some), (some, false), "part is better than none");
        let redrawn = own(&["OKC109", "OKZ125", "fire/OKZ125"]);
        assert_eq!(after(&all, &redrawn), (redrawn, false));
        assert_eq!(after(&[], &[]), (Vec::new(), true));
    }

    #[test]
    fn a_code_that_ends_in_noughts_is_a_whole_states() {
        let own = ["OKC109", "OKZ025", "fire/OKZ025"].map(str::to_owned);
        assert!(["OKC109", "OKC000", "OKZ000", "fire/OKZ025", "fire/OKZ000"].iter().all(|zone| is_in(zone, &own)));
        assert!(["OKC108", "TXC000", "OKZ026", "fire/OKZ026", ""].iter().all(|zone| !is_in(zone, &own)));
    }

    #[test]
    fn a_time_zone_is_read_even_where_the_zones_are_not() {
        assert_eq!(time_zone(r#"{"properties":{"type":"land","county":null,"timeZone":"America/Anchorage"}}"#).unwrap(), "America/Anchorage");
        assert!([r#"{"properties":{"timeZone":null}}"#, r#"{"status":404}"#, ""].iter().all(|json| time_zone(json).is_none()));
    }

    #[test]
    #[ignore = "asks the Weather Service"]
    fn the_service_gives_time_zones() {
        let (tell, told) = mpsc::channel();
        let mut finder = Finder::start(move |at, zones, time_zone| tell.send((at, zones.is_some(), time_zone)).unwrap());
        // Anchorage, to two decimals as for the middle of the view, then the Gulf and Toronto.
        for (at, zones, time_zone) in
            [("61.20,-149.90", true, Some("America/Anchorage")), ("27.0000,-90.0000", true, Some("America/Chicago")), ("43.6500,-79.3800", true, None)]
        {
            finder.find(at.into(), Instant::now());
            assert_eq!(told.recv_timeout(Duration::from_secs(40)).unwrap(), (at.to_owned(), zones, time_zone.map(str::to_owned)));
        }
    }

    #[test]
    fn coordinates_have_no_more_than_four_decimals() {
        assert_eq!(coordinates(Point::from_lat_lon(35.467_612_3, -97.516_428_9)), "35.4676,-97.5164");
    }

    #[test]
    fn a_place_is_asked_about_once_until_that_fails() {
        let (ask, asked) = mpsc::channel();
        let mut finder = Finder { ask, asked: HashMap::new(), found: HashMap::new() };
        let (at, start) = ("35.4676,-97.5164", Instant::now());
        finder.find(at.into(), start);
        finder.find(at.into(), start + RETRY * 9);
        assert_eq!(asked.try_iter().count(), 1, "the answer is still to come");
        finder.heard(at, None, start);
        finder.find(at.into(), start + RETRY / 2);
        assert_eq!(asked.try_iter().count(), 0);
        finder.find(at.into(), start + RETRY);
        assert_eq!(asked.try_iter().count(), 1);
        finder.heard(at, Some(&[]), start);
        finder.find(at.into(), start + RETRY * 2);
        assert_eq!(asked.try_iter().count(), 0, "it isn't covered, which seldom changes");
        finder.find(at.into(), start + RECHECK);
        assert_eq!(asked.try_iter().count(), 1);
    }

    #[test]
    fn zones_are_looked_up_again_each_day_and_sooner_when_one_is_lacking() {
        let (ask, asked) = mpsc::channel();
        let mut finder = Finder { ask, asked: HashMap::new(), found: HashMap::new() };
        let (at, start) = ("35.4676,-97.5164", Instant::now());
        let zones = ["OKC109", "OKZ025", "fire/OKZ025"].map(str::to_owned);
        finder.refresh(at.into(), start);
        assert!(asked.try_iter().count() == 1 && finder.is_asking());
        finder.heard(at, Some(&zones), start);
        finder.refresh(at.into(), start + REFRESH / 2);
        assert!(asked.try_iter().count() == 0 && !finder.is_asking());
        finder.refresh(at.into(), start + REFRESH);
        assert_eq!(asked.try_iter().count(), 1, "they may have been redrawn");
        finder.heard(at, Some(&zones[..2]), start + REFRESH);
        finder.refresh(at.into(), start + REFRESH + RETRY);
        assert_eq!(asked.try_iter().count(), 1, "one was lacking");
    }

    #[test]
    fn only_not_found_means_a_place_is_not_covered() {
        assert!(is_outside(&ureq::Error::StatusCode(404)));
        assert!(!is_outside(&ureq::Error::StatusCode(500)));
        assert!(!is_outside(&*Box::<dyn std::error::Error + Send + Sync>::from("no county given")));
    }
}
