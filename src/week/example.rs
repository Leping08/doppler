//! A real forecast, for scenes and tests: Salt Lake City's on the afternoon of Sunday, December 27, 2026.

use std::sync::Arc;

use jiff::Timestamp;
use jiff::tz::TimeZone;

use super::read::{self, Forecast, Period};
use super::{Of, On, Trouble};
use crate::State;
use crate::geo::Point;
use crate::menus::Open;

/// Each day's chance of rain or snow, in percent.
#[cfg(test)]
pub const CHANCES: [u8; 7] = [0, 1, 31, 44, 43, 69, 82];

pub fn city() -> Point {
    Point::from_lat_lon(40.7608, -111.8910)
}

/// Ten past three there.
pub fn now() -> Timestamp {
    "2026-12-27T22:10:00Z".parse().expect("it's a time")
}

pub fn forecast() -> Forecast {
    read::forecast(include_bytes!("../../assets/example-week.json"), TimeZone::get("America/Denver").ok()).expect("it's sound")
}

pub fn hours() -> Vec<Period> {
    read::hours(include_bytes!("../../assets/example-week-hours.json")).expect("it's sound")
}

/// Opens it for a scene.
pub fn show(s: &mut State) {
    let on = On { halves: Some(Arc::new(forecast())), hours: Some(Arc::new(hours())), ..On::new(Of::Place("Salt Lake City".into()), Some(city())) };
    (s.open, s.week.on, s.week.staged) = (Some(Open::Week), Some(on), Some(now()));
}

/// The same with a day open, counting from today.
pub fn show_day(s: &mut State, index: usize) {
    show(s);
    let date = forecast().days(now()).get(index).map(|day| day.date);
    if let Some(on) = &mut s.week.on {
        on.day = date;
    }
}

/// How it looks when something is amiss, with nothing to show for it unless it had come before.
pub fn show_trouble(s: &mut State, trouble: Trouble, had_come: bool) {
    show(s);
    if let Some(on) = &mut s.week.on {
        on.trouble = Some(trouble);
        if !had_come {
            (on.halves, on.hours) = (None, None);
        }
    }
}
