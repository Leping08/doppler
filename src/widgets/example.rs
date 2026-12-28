//! Widgets to photograph and to test: Salt Lake City's real forecast from December 27, 2026, and Seattle's radar from that afternoon.

use std::sync::Arc;

use super::layout::Look;
use super::radar::Held;
use super::{Drawn, HOUR_MS, Kept, Kind, draw_forecast, radar, spot};
use crate::geo::{Point, site};
use crate::places::Place;
use crate::theme::Theme;
use crate::units::Units;
use crate::week::example;
use crate::week::feed::{Kept as Fetched, Shelf};
use crate::week::read::{Links, Spot};

const MINUTE_MS: i64 = 60_000;

/// One widget, where it is in the picture, and how long after its last update it's looked at.
pub struct Example {
    pub at: [f32; 2],
    pub size: [f32; 2],
    kind: Kind,
    words: f32,
    after_ms: i64,
}

impl Example {
    pub fn drawn(&self, theme: Theme) -> Drawn {
        let look = Look { size: self.size, words: self.words, theme, density: 2.0 };
        if self.kind == Kind::Radar { seattle(&look, self.after_ms) } else { salt_lake(self.kind, &look, self.after_ms) }
    }
}

/// The same forecast as if it had been made this many days later, when more of it is wet.
pub fn forecast(days_on: i64) -> Kept {
    let later_ms = days_on * 24 * HOUR_MS;
    let asked_ms = example::now().as_millisecond() + later_ms - 5 * MINUTE_MS;
    let mut halves = example::forecast();
    halves.made += jiff::SignedDuration::from_millis(later_ms);
    let links = Links { halves: "https://api.weather.gov/a".into(), hours: Some("https://api.weather.gov/b".into()), zone: None };
    let shelf = Shelf {
        spot: Some(Fetched::new(Spot::Covered(links), asked_ms, None)),
        halves: Some(Fetched::new(Arc::new(halves), asked_ms, None)),
        hours: Some(Fetched::new(Arc::new(example::hours()), asked_ms, None)),
        ..Shelf::new(spot(&city()))
    };
    Kept { shelf, checked_ms: Some(asked_ms) }
}

pub fn city() -> Place {
    Place::new("Salt Lake City", example::city())
}

pub fn salt_lake(kind: Kind, look: &Look, after_ms: i64) -> Drawn {
    let days_on = if kind == Kind::Chart { 5 } else { 0 };
    let now_ms = example::now().as_millisecond() + days_on * 24 * HOUR_MS + after_ms;
    draw_forecast(kind, look, &city(), Some(&forecast(days_on)), Units::default(), now_ms)
}

pub fn seattle(look: &Look, after_ms: i64) -> Drawn {
    let site = site("KATX").expect("it's embedded");
    let sweep = radar::sweep(include_bytes!("../../assets/example-radar.bin"), site).expect("it's sound");
    let (from_ms, place) = (sweep.newest_ms, Place::new("Seattle", Point::from_lat_lon(47.6062, -122.3321)));
    let held = Held { sweep: Arc::new(sweep), checked_ms: from_ms + 4 * MINUTE_MS };
    radar::draw_held(look, &place, site, Some(&held), None, from_ms + 6 * MINUTE_MS + after_ms)
}

/// Some widgets as they'd be on a phone 411 points wide.
fn four(words: f32, after: impl Fn(Kind) -> i64) -> Vec<Example> {
    let one = |kind, x, y, w, h| Example { at: [x, y], size: [w, h], kind, words, after_ms: after(kind) };
    vec![
        one(Kind::Today, 20.0, 20.0, 168.0, 228.0),
        one(Kind::Days, 208.0, 20.0, 348.0, 228.0),
        one(Kind::Chart, 20.0, 268.0, 348.0, 228.0),
        one(Kind::Radar, 20.0, 516.0, 348.0, 350.0),
        one(Kind::Days, 388.0, 268.0, 348.0, 350.0),
        one(Kind::Chart, 388.0, 638.0, 348.0, 350.0),
    ]
}

pub fn usual() -> Vec<Example> {
    four(1.0, |_| 0)
}

pub fn large_words() -> Vec<Example> {
    four(1.5, |_| 0)
}

/// Late ones, and at the bottom some too old to show.
pub fn old() -> Vec<Example> {
    let mut all = four(1.0, |kind| if kind == Kind::Radar { 19 * MINUTE_MS } else { 4 * HOUR_MS });
    all[4].after_ms = 30 * HOUR_MS;
    (all[5].kind, all[5].after_ms) = (Kind::Radar, HOUR_MS);
    all
}

/// Made small or wide, and in the evening once the day is over.
pub fn other_sizes() -> Vec<Example> {
    let one = |kind, x, y, w, h, after_ms| Example { at: [x, y], size: [w, h], kind, words: 1.0, after_ms };
    vec![
        one(Kind::Today, 20.0, 20.0, 168.0, 104.0, 0),
        one(Kind::Today, 208.0, 20.0, 130.0, 104.0, 0),
        one(Kind::Today, 358.0, 20.0, 348.0, 104.0, 0),
        one(Kind::Today, 20.0, 144.0, 168.0, 228.0, 170 * MINUTE_MS),
        one(Kind::Days, 208.0, 144.0, 230.0, 228.0, 0),
        one(Kind::Days, 458.0, 144.0, 280.0, 130.0, 0),
        one(Kind::Chart, 20.0, 392.0, 560.0, 150.0, 0),
        one(Kind::Chart, 20.0, 562.0, 230.0, 228.0, 0),
        one(Kind::Radar, 270.0, 562.0, 260.0, 190.0, 0),
        one(Kind::Today, 550.0, 562.0, 190.0, 180.0, 0),
    ]
}
