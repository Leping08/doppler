//! Fetches the next week's forecast for one place at a time, and only while someone is looking at it.
//!
//! What it fetched is kept for as long as the Weather Service says, so going back to a place asks for nothing.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::read::{self, Forecast, Links, Nowhere, Period, Spot};
use crate::net::{self, Client, Result};
use crate::recovery::{Connection, Woke, now_ms};
use crate::{limits, zones};

/// The hours take about 100 kB, and the rest less.
const MOST_BYTES: u64 = 4 << 20;
/// How long to keep an answer that doesn't say, and the least and the most whatever it says.
const USUAL_MS: i64 = 30 * 60_000;
const LEAST_MS: i64 = 5 * 60_000;
const MOST_MS: i64 = 24 * 3600 * 1000;
/// The service sometimes says wrongly that it doesn't cover a place, so that's asked again before long.
const RECHECK_MS: i64 = 3600 * 1000;

/// A spot, and the units its words should be in.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Ask {
    /// As [`zones::coordinates`] writes it.
    pub at: String,
    pub celsius: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Tell {
    /// Whose week to fetch and keep up to date. `None` when no one is looking.
    Want(Option<Ask>),
    /// The network is back.
    Again,
}

#[derive(Debug)]
pub enum Update {
    Halves(Ask, Arc<Forecast>),
    Hours(Ask, Arc<Vec<Period>>),
    Nowhere(Ask, Nowhere),
    /// Everything about it is as new as it can be.
    Current(Ask),
    /// The last try failed, and there'll be another.
    Offline(Ask),
}

pub fn start(publish: impl Fn(Update) + Send + 'static) -> Sender<Tell> {
    let (tx, tells) = channel();
    std::thread::Builder::new().name("week".into()).spawn(move || run(&tells, publish)).expect("spawn the week's thread");
    tx
}

/// Something fetched, and the time it was asked for and is good until.
#[derive(Serialize, Deserialize)]
pub struct Kept<T> {
    pub is: T,
    asked_ms: i64,
    until_ms: i64,
}

impl<T> Kept<T> {
    pub fn new(is: T, asked_ms: i64, fresh_seconds: Option<u64>) -> Self {
        let fresh_ms = fresh_seconds.map_or(USUAL_MS, |seconds| seconds.min(MOST_MS as u64 / 1000) as i64 * 1000);
        Self { is, asked_ms, until_ms: asked_ms + fresh_ms.clamp(LEAST_MS, MOST_MS) }
    }

    /// A clock that has been set back would make it good for too long.
    fn is_fresh(&self, now_ms: i64) -> bool {
        (self.asked_ms..self.until_ms).contains(&now_ms)
    }
}

/// All that's been fetched for one ask.
#[derive(Serialize, Deserialize)]
pub struct Shelf {
    pub ask: Ask,
    pub spot: Option<Kept<Spot>>,
    pub halves: Option<Kept<Arc<Forecast>>>,
    pub hours: Option<Kept<Arc<Vec<Period>>>>,
}

/// What to fetch next.
#[derive(Clone, Debug, PartialEq)]
enum Step {
    Spot,
    Halves(Links),
    Hours(String),
}

impl Shelf {
    pub fn new(ask: Ask) -> Self {
        Self { ask, spot: None, halves: None, hours: None }
    }

    /// The first thing that's missing or too old. The days come before the hours, since they're what shows first.
    fn next(&self, now_ms: i64) -> Option<Step> {
        fn lacks<T>(kept: &Option<Kept<T>>, now_ms: i64) -> bool {
            kept.as_ref().is_none_or(|kept| !kept.is_fresh(now_ms))
        }
        let Some(spot) = self.spot.as_ref().filter(|spot| spot.is_fresh(now_ms)) else { return Some(Step::Spot) };
        let Spot::Covered(links) = &spot.is else { return None };
        if lacks(&self.halves, now_ms) {
            return Some(Step::Halves(links.clone()));
        }
        links.hours.clone().filter(|_| lacks(&self.hours, now_ms)).map(Step::Hours)
    }

    /// When the first of it gets too old, in milliseconds from now.
    fn left_ms(&self, now_ms: i64) -> i64 {
        let ends = [self.spot.as_ref().map(|kept| kept.until_ms), self.halves.as_ref().map(|kept| kept.until_ms), self.hours.as_ref().map(|kept| kept.until_ms)];
        ends.into_iter().flatten().min().map_or(0, |until| (until - now_ms).max(0))
    }

    /// Tells all that's here, as when a place is looked at again.
    fn tell(&self, publish: &impl Fn(Update)) {
        if let Some(Kept { is: Spot::None(why), .. }) = &self.spot {
            return publish(Update::Nowhere(self.ask.clone(), *why));
        }
        if let Some(halves) = &self.halves {
            publish(Update::Halves(self.ask.clone(), halves.is.clone()));
        }
        if let Some(hours) = &self.hours {
            publish(Update::Hours(self.ask.clone(), hours.is.clone()));
        }
    }

    /// Fetches all that's missing or too old, once: for someone who'll look later, and may not have a network now.
    pub fn renew(&mut self, client: &Client) -> Result<()> {
        while let Some(step) = self.next(now_ms()) {
            self.take(step, client)?;
        }
        Ok(())
    }

    fn take(&mut self, step: Step, client: &Client) -> Result<()> {
        let asked_ms = now_ms();
        match step {
            Step::Spot => {
                let answer = client.fetch_at_most(&zones::about(&self.ask.at), None, MOST_BYTES);
                let (spot, fresh) = hear_spot(answer)?;
                match &spot {
                    Spot::None(_) => (self.halves, self.hours) = (None, None),
                    // They could never be renewed.
                    Spot::Covered(links) if links.hours.is_none() => self.hours = None,
                    Spot::Covered(_) => {}
                }
                self.spot = Some(Kept::new(spot, asked_ms, fresh));
            }
            Step::Halves(links) => match client.fetch_at_most(&in_units(&links.halves, self.ask.celsius), None, MOST_BYTES) {
                Ok(answer) => {
                    let forecast = read::forecast(&answer.bytes.unwrap_or_default(), links.zone)?;
                    self.halves = Some(Kept::new(Arc::new(forecast), asked_ms, answer.fresh_seconds));
                }
                // It gives a link for some of the Great Lakes that leads nowhere.
                Err(error) if net::is_missing(&*error) => {
                    self.spot = Some(Kept::new(Spot::None(Nowhere::Missing), asked_ms, Some(RECHECK_MS as u64 / 1000)));
                    (self.halves, self.hours) = (None, None);
                }
                Err(error) => return Err(error),
            },
            Step::Hours(link) => {
                let answer = client.fetch_at_most(&in_units(&link, self.ask.celsius), None, MOST_BYTES)?;
                self.hours = Some(Kept::new(Arc::new(read::hours(&answer.bytes.unwrap_or_default())?), asked_ms, answer.fresh_seconds));
            }
        }
        Ok(())
    }
}

/// What the service said of a spot, and for how many seconds that's good.
fn hear_spot(answer: Result<net::Answer>) -> Result<(Spot, Option<u64>)> {
    match answer {
        Ok(answer) => Ok(match read::spot(&answer.bytes.unwrap_or_default())? {
            spot @ Spot::Covered(_) => (spot, answer.fresh_seconds),
            spot => (spot, Some(RECHECK_MS as u64 / 1000)),
        }),
        Err(error) if net::is_missing(&*error) => Ok((Spot::None(Nowhere::Abroad), Some(RECHECK_MS as u64 / 1000))),
        Err(error) => Err(error),
    }
}

fn in_units(link: &str, celsius: bool) -> String {
    format!("{link}?units={}", if celsius { "si" } else { "us" })
}

/// The shelf for an ask, made if there's none, as the last of them. The one unused for longest makes room for it.
fn shelf(shelves: &mut Vec<Shelf>, ask: &Ask) -> usize {
    let shelf = match shelves.iter().position(|shelf| shelf.ask == *ask) {
        Some(at) => shelves.remove(at),
        None => Shelf::new(ask.clone()),
    };
    shelves.push(shelf);
    shelves.drain(..shelves.len().saturating_sub(limits::HERE.weeks));
    shelves.len() - 1
}

fn run(tells: &Receiver<Tell>, publish: impl Fn(Update)) {
    let mut connection = Connection::new();
    let mut shelves: Vec<Shelf> = Vec::new();
    let mut wanted: Option<Ask> = None;
    loop {
        let mut wait = None;
        if let Some(ask) = &wanted {
            let at = shelf(&mut shelves, ask);
            let shelf = &mut shelves[at];
            wait = Some(match shelf.next(now_ms()) {
                None => {
                    publish(Update::Current(ask.clone()));
                    Duration::from_millis(shelf.left_ms(now_ms()).max(1000) as u64)
                }
                Some(step) => match shelf.take(step, &connection.client) {
                    Ok(()) => {
                        connection.worked();
                        shelf.tell(&publish);
                        Duration::ZERO
                    }
                    Err(error) => {
                        eprintln!("week: {error}");
                        publish(Update::Offline(ask.clone()));
                        connection.failed()
                    }
                },
            });
        }
        match connection.wait(tells, wait) {
            Woke::Asked(asked) => {
                for tell in asked {
                    match tell {
                        Tell::Want(ask) => {
                            if let Some(ask) = &ask {
                                let at = shelf(&mut shelves, ask);
                                shelves[at].tell(&publish);
                            }
                            wanted = ask;
                        }
                        Tell::Again => connection.reconnect(),
                    }
                }
            }
            Woke::Slept | Woke::Due => {}
            Woke::Quit => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR_MS: i64 = 3600 * 1000;

    fn norman() -> Ask {
        Ask { at: "35.1800,-97.4400".into(), celsius: false }
    }

    fn links() -> Links {
        Links { halves: "https://api.weather.gov/a".into(), hours: Some("https://api.weather.gov/b".into()), zone: None }
    }

    fn forecast() -> Arc<Forecast> {
        Arc::new(Forecast { made: jiff::Timestamp::UNIX_EPOCH, zone: jiff::tz::TimeZone::UTC, halves: Vec::new() })
    }

    #[test]
    fn an_answer_is_kept_for_as_long_as_its_headers_say_within_reason() {
        let until = |fresh| Kept::new((), 0, fresh).until_ms;
        assert_eq!([until(Some(2800)), until(None)], [2_800_000, USUAL_MS]);
        assert_eq!([until(Some(0)), until(Some(u64::MAX))], [LEAST_MS, MOST_MS], "neither hammered nor kept for ever");
        let kept = Kept::new((), HOUR_MS, Some(3600));
        assert_eq!([HOUR_MS - 1, HOUR_MS, 2 * HOUR_MS - 1, 2 * HOUR_MS].map(|now| kept.is_fresh(now)), [false, true, true, false]);
    }

    #[test]
    fn only_what_is_missing_or_too_old_is_asked_for_and_the_days_before_the_hours() {
        let mut shelf = Shelf::new(norman());
        assert_eq!(shelf.next(0), Some(Step::Spot));
        shelf.spot = Some(Kept::new(Spot::Covered(links()), 0, Some(86_400)));
        assert_eq!(shelf.next(0), Some(Step::Halves(links())));
        shelf.halves = Some(Kept::new(forecast(), 0, Some(3600)));
        assert_eq!(shelf.next(0), Some(Step::Hours("https://api.weather.gov/b".into())));
        shelf.hours = Some(Kept::new(Arc::new(Vec::new()), 0, Some(1800)));
        assert_eq!((shelf.next(0), shelf.left_ms(0)), (None, HOUR_MS / 2));
        assert_eq!(shelf.next(HOUR_MS / 2), Some(Step::Hours("https://api.weather.gov/b".into())), "only they have run out");
        assert_eq!(shelf.next(HOUR_MS), Some(Step::Halves(links())));
        assert_eq!(shelf.next(24 * HOUR_MS), Some(Step::Spot));
    }

    #[test]
    fn nothing_more_is_asked_for_where_there_is_no_forecast_until_that_is_worth_checking() {
        let shelf = Shelf { spot: Some(Kept::new(Spot::None(Nowhere::Abroad), 0, Some(RECHECK_MS as u64 / 1000))), ..Shelf::new(norman()) };
        assert_eq!((shelf.next(RECHECK_MS - 1), shelf.next(RECHECK_MS)), (None, Some(Step::Spot)));
    }

    #[test]
    fn only_not_found_means_a_place_is_abroad() {
        let heard = |status| hear_spot(Err(ureq::Error::StatusCode(status).into()));
        assert_eq!(heard(404).unwrap().0, Spot::None(Nowhere::Abroad));
        assert!([403, 429, 500, 503].into_iter().all(|status| heard(status).is_err()), "these are worth another try");
    }

    #[test]
    fn a_place_looked_at_again_keeps_its_answers_and_the_oldest_makes_room() {
        let mut shelves = Vec::new();
        let ask = |n: usize| Ask { at: n.to_string(), celsius: false };
        for n in 0..limits::HERE.weeks {
            shelf(&mut shelves, &ask(n));
        }
        shelves[0].halves = Some(Kept::new(forecast(), 0, None));
        let at = shelf(&mut shelves, &ask(0));
        assert!(shelves[at].halves.is_some());
        shelf(&mut shelves, &ask(99));
        assert!(shelves.len() == limits::HERE.weeks && shelves.iter().any(|shelf| shelf.ask == ask(0)) && !shelves.iter().any(|shelf| shelf.ask == ask(1)));
        let at = shelf(&mut shelves, &Ask { celsius: true, ..ask(0) });
        assert!(shelves[at].halves.is_none(), "its words are in other units");
    }

    #[test]
    #[ignore = "asks the Weather Service"]
    fn the_service_gives_a_week_for_a_city_and_says_where_it_has_none() {
        let (tx, updates) = channel();
        let feed = start(move |update| tx.send(update).unwrap());
        let heard = |at: &str| {
            let ask = Ask { at: at.into(), celsius: true };
            feed.send(Tell::Want(Some(ask.clone()))).unwrap();
            let (mut halves, mut hours) = (0, 0);
            loop {
                match updates.recv_timeout(Duration::from_secs(60)).unwrap() {
                    Update::Halves(of, forecast) if of == ask => halves = forecast.halves.len(),
                    Update::Hours(of, all) if of == ask => hours = all.len(),
                    Update::Nowhere(of, why) if of == ask => return Err(why),
                    Update::Current(of) if of == ask => return Ok((halves, hours)),
                    _ => {}
                }
            }
        };
        let (halves, hours) = heard("40.7608,-111.8910").unwrap();
        assert!(halves >= 13 && hours > 100, "{halves} halves, {hours} hours");
        assert_eq!(heard("43.6500,-79.3800"), Err(Nowhere::Abroad));
        assert_eq!(heard("27.0000,-90.0000"), Err(Nowhere::AtSea));
        // The middle of Lake Michigan, which has links that may lead nowhere.
        println!("on the lake: {:?}", heard("43.0000,-87.0000"));
    }
}
