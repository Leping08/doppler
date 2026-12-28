//! A week to photograph: a real forecast, with made-up places around the city it's for.

use super::*;
use crate::week::example;

fn around(s: &mut State) {
    s.site = geo::site("KMTX").expect("KMTX is embedded");
    let at = |metres, bearing| geo::destination(example::city(), metres, bearing);
    let zones = || ["UTC035", "UTZ105", "fire/UTZ478"].map(str::to_owned).to_vec();
    s.places = [("Salt Lake City", example::city()), ("School", at(38_000.0, 170.0)), ("Lake house", at(62_000.0, 100.0))]
        .map(|(name, at)| Place { zones: zones(), ..Place::new(name, at) })
        .to_vec();
    s.location.at = Some(at(30_000.0, 15.0));
    s.warnings.stage(Vec::new());
    s.staged = true;
    (s.open, s.editing) = (None, None);
    if s.window[0] == 0.0 {
        s.window = [1280.0, 820.0];
        s.size = s.map_size();
    }
    s.camera = geo::Camera::around(example::city(), 90_000.0, s.size);
}

/// Where someone starts from to get to it.
pub fn way_in(s: &mut State) {
    around(s);
    s.open = Some(Open::GoTo);
}

pub fn week(s: &mut State) {
    around(s);
    example::show(s);
}

pub fn day(s: &mut State) {
    around(s);
    example::show_day(s, 3);
}

/// Half past seven in the evening there, when the day is over.
pub fn evening(s: &mut State) {
    week(s);
    s.week.staged = Some(example::now() + jiff::SignedDuration::from_mins(260));
    s.toggle_day(jiff::civil::date(2026, 12, 27));
}

pub fn old(s: &mut State) {
    week(s);
    s.week.staged = Some(example::now() + jiff::SignedDuration::from_hours(30));
}

pub fn cut_off(s: &mut State) {
    around(s);
    example::show_trouble(s, Trouble::Offline, true);
}

pub fn never_came(s: &mut State) {
    around(s);
    example::show_trouble(s, Trouble::Offline, false);
}

/// Over the border, where the Weather Service has none.
pub fn abroad(s: &mut State) {
    around(s);
    example::show_trouble(s, Trouble::Nowhere(Nowhere::Abroad), false);
    set_off(s, geo::Point::from_lat_lon(43.65, -79.38));
}

pub fn at_sea(s: &mut State) {
    around(s);
    example::show_trouble(s, Trouble::Nowhere(Nowhere::AtSea), false);
    set_off(s, geo::Point::from_lat_lon(27.5, -89.0));
}

/// Goes from the example's city to a spot picked on the map.
fn set_off(s: &mut State, to: geo::Point) {
    if let Some(on) = &mut s.week.on {
        (on.of, on.at) = (Of::Spot, Some(to));
    }
}

/// The user has yet to say whether Doppler may look for them.
pub fn lost(s: &mut State) {
    around(s);
    s.location.at = None;
    s.toggle_week();
}
