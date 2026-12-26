//! Looks up which National Weather Service zones a place lies in, for alerts that name zones rather
//! than draw a shape.

use std::collections::HashMap;
use std::sync::mpsc::{Sender, channel};
use std::time::{Duration, Instant};

use serde::Deserialize;

use crate::geo::Point;
use crate::net::{Client, Result};

const RETRY: Duration = Duration::from_secs(60);
/// The service has said it doesn't cover a place. It's sometimes wrong, so it's asked again.
const RECHECK: Duration = Duration::from_secs(3600);

/// A place as the service is asked about it. It takes at most four decimals, about 11 metres.
pub fn coordinates(at: Point) -> String {
    format!("{:.4},{:.4}", at.lat(), at.lon())
}

/// Asks about each place once at a time, and again a while after a failure.
pub struct Finder {
    ask: Sender<String>,
    /// Places being asked about, and those that failed with when to try again.
    asked: HashMap<String, Option<Instant>>,
}

impl Finder {
    /// `publish` hears the coordinates asked about and their zones: none for a place the service
    /// doesn't cover, and `None` when it can't be asked.
    pub fn start(publish: impl Fn(String, Option<Vec<String>>) + Send + 'static) -> Self {
        let (ask, asked) = channel::<String>();
        let answer = move || {
            let client = Client::new();
            for at in asked {
                let found = client.text(&format!("https://api.weather.gov/points/{at}")).and_then(|json| parse(&json));
                let found = found.or_else(|error| if is_outside(&*error) { Ok(Vec::new()) } else { Err(error) });
                if let Err(error) = &found {
                    eprintln!("zones: {error}");
                }
                publish(at, found.ok());
            }
        };
        std::thread::Builder::new().name("zone-finder".into()).spawn(answer).expect("spawn the zone thread");
        Self { ask, asked: HashMap::new() }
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
            Some(_) => {
                self.asked.remove(at);
                return;
            }
        };
        self.asked.insert(at.to_owned(), Some(now + again));
    }
}

/// The service answers "not found" for a place it doesn't cover, such as one in Canada.
fn is_outside(error: &(dyn std::error::Error + Send + Sync + 'static)) -> bool {
    matches!(error.downcast_ref(), Some(ureq::Error::StatusCode(404)))
}

/// The county and the forecast zone: watches name counties on land and forecast zones over water.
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
    }
    let p = serde_json::from_str::<Answer>(json)?.properties;
    // Without its county, a place on land would seem clear of every watch.
    if p.county.is_none() && p.r#type.as_deref() != Some("marine") {
        return Err("no county given".into());
    }
    let code = |link: String| link.rsplit('/').next().filter(|c| !c.is_empty()).map(str::to_owned);
    let zones: Vec<String> = [p.county, p.forecast_zone].into_iter().flatten().filter_map(code).collect();
    if zones.is_empty() { Err("no zones given".into()) } else { Ok(zones) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_has_a_county_on_land_and_a_forecast_zone_at_sea() {
        let land = r#"{"properties":{"type":"land","county":"https://api.weather.gov/zones/county/OKC109","forecastZone":"https://api.weather.gov/zones/forecast/OKZ025","fireWeatherZone":"https://api.weather.gov/zones/fire/OKZ025"}}"#;
        assert_eq!(parse(land).unwrap(), ["OKC109", "OKZ025"]);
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
    fn coordinates_have_no_more_than_four_decimals() {
        assert_eq!(coordinates(Point::from_lat_lon(35.467_612_3, -97.516_428_9)), "35.4676,-97.5164");
    }

    #[test]
    fn a_place_is_asked_about_once_until_that_fails() {
        let (ask, asked) = channel();
        let mut finder = Finder { ask, asked: HashMap::new() };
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
    fn only_not_found_means_a_place_is_not_covered() {
        assert!(is_outside(&ureq::Error::StatusCode(404)));
        assert!(!is_outside(&ureq::Error::StatusCode(500)));
        assert!(!is_outside(&*Box::<dyn std::error::Error + Send + Sync>::from("no county given")));
    }
}
