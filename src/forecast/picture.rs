//! One field at one hour, ready for the map: its pieces put together, in the units and codes every model shares.

use super::field::{DRY_RATE, Field, Kind};
use super::grib::Message;
use super::grid::Grid;
use super::{HOUR_MS, Part, Run};
use crate::geo::Point;
use crate::net::Result;

#[derive(Debug)]
pub struct Picture {
    pub field: Field,
    pub run: Run,
    pub hour: u16,
    pub grid: Grid,
    /// One for each cell, in the grid's own order. See [`Field::code`].
    pub codes: Vec<u16>,
    /// Where the wind blows from, clockwise from true north in 256ths of a turn. Empty for other fields.
    pub bearings: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reading {
    pub value: f32,
    pub kind: Option<Kind>,
    /// Where the wind blows from, in degrees clockwise from true north.
    pub bearing: Option<f64>,
}

/// Puts a field together. For a total that means every part of it, from the start of the run to the hour. Pieces for
/// another run, hour or grid are refused: a picture must be what its label says.
pub fn assemble(field: Field, run: Run, hour: u16, pieces: Vec<(Part, Message)>) -> Result<Picture> {
    let grid = pieces.first().ok_or("a field with nothing in it")?.1.grid;
    if pieces.iter().any(|(_, m)| m.reference_ms != run.ms) {
        return Err("a field from another run".into());
    }
    if pieces.iter().any(|(_, m)| m.grid != grid) {
        return Err("a field in pieces that don't fit together".into());
    }
    let valid = run.at(hour);
    if field == Field::Rate {
        return rate(run, hour, grid, pieces);
    }
    if field.is_total() {
        let mut periods: Vec<[i64; 2]> = pieces.iter().map(|(_, m)| [m.from_ms, m.to_ms]).collect();
        periods.sort();
        // Each part must take up where the last left off.
        let end = periods.iter().try_fold(run.ms, |at, [from, to]| (*from == at).then_some(*to));
        if end != Some(valid) {
            return Err("a total with a gap in it, or for another hour".into());
        }
    } else if pieces.iter().any(|(_, m)| m.to_ms != valid) {
        return Err("a field for another hour".into());
    }

    let mut values: Option<Vec<f32>> = None;
    let (mut east, mut north) = (None, None);
    let mut kinds: Vec<u8> = Vec::new();
    for (part, message) in pieces {
        match part {
            Part::Value(sum) => {
                let mut message = message.values;
                message.iter_mut().for_each(|v| *v = sum(*v));
                match &mut values {
                    Some(values) => values.iter_mut().zip(message).for_each(|(total, more)| *total += more),
                    None => values = Some(message),
                }
            }
            Part::East => east = Some(message),
            Part::North => north = Some(message),
            Part::Snow(_) => return Err("snow in a field that isn't a rate".into()),
            Part::Falling(what) => {
                kinds.resize(grid.len(), 0);
                for (held, value) in kinds.iter_mut().zip(message.values) {
                    let Some(kind) = what(value) else { continue };
                    let code = kind as u8 + 1;
                    *held = if *held == 0 || *held == code { code } else { Kind::Mix as u8 + 1 };
                }
            }
        }
    }
    let mut bearings = Vec::new();
    let values = match (values, east, north) {
        (Some(values), None, None) => values,
        (None, Some(east), Some(north)) => {
            bearings = wind_bearings(&east, &north);
            east.values.into_iter().zip(north.values).map(|(u, v)| u.hypot(v)).collect()
        }
        _ => return Err("a field with a piece missing".into()),
    };
    let kind = |i: usize| kinds.get(i).and_then(|code| Kind::ALL.get(code.checked_sub(1)? as usize)).copied();
    let codes = values.into_iter().enumerate().map(|(i, value)| field.code(value, kind(i))).collect();
    Ok(Picture { field, run, hour, grid, codes, bearings })
}

/// How much water falls each hour and how much of it is snow, from totals up to the hour. If they started before the step
/// did, the same totals up to its start are taken away.
fn rate(run: Run, hour: u16, grid: Grid, pieces: Vec<(Part, Message)>) -> Result<Picture> {
    /// A cell with more than this much of one kind is that kind.
    const MOSTLY: f32 = 0.8;
    let valid = run.at(hour);
    let (mut water, mut snow) = ([None, None], [None, None]);
    let mut falling = None;
    let mut period = [None, None];
    for (part, message) in pieces {
        let is_earlier = message.to_ms != valid;
        let (slot, sum) = match part {
            Part::Value(sum) => (&mut water, sum),
            Part::Snow(sum) => (&mut snow, sum),
            // What falls at the end of the step before says nothing of this one.
            Part::Falling(what) => {
                if !is_earlier {
                    falling = Some((what, message.values));
                }
                continue;
            }
            Part::East | Part::North => return Err("wind in a rate".into()),
        };
        // The water and the snow must be for the same time.
        let held = period[is_earlier as usize].get_or_insert([message.from_ms, message.to_ms]);
        if *held != [message.from_ms, message.to_ms] {
            return Err("a rate in pieces that don't fit together".into());
        }
        let mut values = message.values;
        values.iter_mut().for_each(|v| *v = sum(*v));
        if slot[is_earlier as usize].replace(values).is_some() {
            return Err("a rate with a piece twice".into());
        }
    }
    let since = match period {
        [Some([from, _]), None] => from,
        [Some([from, _]), Some([same, to])] if from == same && to > from && to < valid => to,
        _ => return Err("a rate without the time it covers".into()),
    };
    let hours = (valid - since) as f32 / HOUR_MS as f32;
    let has_earlier = period[1].is_some();
    if hours <= 0.0 || [&water, &snow].iter().any(|totals| totals[0].is_none() || totals[1].is_some() != has_earlier) {
        return Err("a rate with a piece missing".into());
    }
    let fell = |totals: &[Option<Vec<f32>>; 2], i: usize| {
        let [now, before] = [0, 1].map(|t| totals[t].as_ref().map_or(0.0, |values| values[i]));
        now - before
    };
    let code = |i| {
        let (all, frozen) = (fell(&water, i), fell(&snow, i));
        let rate = all / hours;
        if rate < DRY_RATE {
            return Field::Rate.code(0.0, None);
        }
        let ice = falling.as_ref().and_then(|(what, values)| what(values[i]));
        let kind = ice.unwrap_or(match frozen / all {
            share if share >= MOSTLY => Kind::Snow,
            share if share > 1.0 - MOSTLY => Kind::Mix,
            _ => Kind::Rain,
        });
        Field::Rate.code(rate, Some(kind))
    };
    Ok(Picture { field: Field::Rate, run, hour, grid, codes: (0..grid.len()).map(code).collect(), bearings: Vec::new() })
}

/// Where the wind blows from in every cell, turned to true north if it follows the grid.
fn wind_bearings(east: &Message, north: &Message) -> Vec<u8> {
    let grid = east.grid;
    let bearing = |(i, (u, v)): (usize, (&f32, &f32))| {
        let from = (-u).atan2(-v).to_degrees() as f64;
        let lean = if east.winds_follow_grid { grid.lean(i % grid.cols, i / grid.cols) } else { 0.0 };
        ((from + lean).rem_euclid(360.0) / 360.0 * 256.0).round() as u16 as u8
    };
    east.values.iter().zip(&north.values).enumerate().map(bearing).collect()
}

impl Picture {
    /// When it's for, in Unix milliseconds.
    pub fn valid_ms(&self) -> i64 {
        self.run.at(self.hour)
    }

    /// What the model says for the cell a place is in. None off its grid, or where it has no value.
    pub fn at(&self, place: Point) -> Option<Reading> {
        let cell = self.grid.cell(place)?;
        let (value, kind) = self.field.read(self.codes[cell])?;
        Some(Reading { value, kind, bearing: self.bearings.get(cell).map(|b| *b as f64 / 256.0 * 360.0) })
    }

    /// The memory it takes.
    pub fn bytes(&self) -> usize {
        self.codes.len() * 2 + self.bearings.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::forecast::HOUR_MS;

    const RUN: Run = Run { ms: 1_798_297_200_000 };

    fn hrrr() -> Grid {
        Grid::lambert(1799, 1059, [21.138123, 237.280472], [3000.0; 2], 262.5, [38.5; 2], 6_371_229.0).unwrap()
    }

    fn small() -> Grid {
        Grid::lat_lon(2, 2, [40.0, 260.0], [39.0, 261.0], false).unwrap()
    }

    /// Values from one hour of the run to another.
    fn message(grid: Grid, from: i64, to: i64, values: &[f32]) -> Message {
        let values = if values.len() == 1 { vec![values[0]; grid.len()] } else { values.to_vec() };
        Message { grid, reference_ms: RUN.ms, from_ms: RUN.ms + from * HOUR_MS, to_ms: RUN.ms + to * HOUR_MS, winds_follow_grid: true, values }
    }

    const AS_IS: Part = Part::Value(|v| v);

    fn values(picture: &Picture) -> Vec<Option<i32>> {
        picture.codes.iter().map(|c| picture.field.read(*c).map(|v| v.0.round() as i32)).collect()
    }

    #[test]
    fn a_total_is_added_up_from_its_parts_and_never_with_one_missing() {
        let part = |from, to, values: &[f32]| (AS_IS, message(small(), from, to, values));
        let total = |parts| assemble(Field::Precipitation, RUN, 9, parts);
        let whole = total(vec![part(6, 9, &[1.0, 2.0, f32::NAN, 0.0]), part(0, 3, &[10.0]), part(3, 6, &[100.0])]).unwrap();
        assert_eq!(values(&whole), [Some(111), Some(112), None, Some(110)]);
        assert!(total(vec![part(0, 9, &[5.0])]).is_ok());
        assert!(total(vec![part(6, 9, &[5.0]), part(0, 3, &[5.0])]).is_err(), "a gap");
        assert!(total(vec![part(6, 9, &[5.0]), part(0, 7, &[5.0])]).is_err(), "an overlap");
        assert!(total(vec![part(0, 6, &[5.0])]).is_err(), "an earlier hour's");
        assert!(total(vec![]).is_err());
    }

    #[test]
    fn a_picture_of_another_time_or_grid_is_refused() {
        let good = || message(small(), 6, 6, &[20.0]);
        assert!(assemble(Field::Temperature, RUN, 6, vec![(AS_IS, good())]).is_ok());
        assert!(assemble(Field::Temperature, RUN, 7, vec![(AS_IS, good())]).is_err());
        assert!(assemble(Field::Temperature, Run { ms: RUN.ms - HOUR_MS }, 7, vec![(AS_IS, good())]).is_err());
        assert!(assemble(Field::Wind, RUN, 6, vec![(Part::East, good())]).is_err(), "half a wind");
        let other = Message { grid: hrrr(), ..message(hrrr(), 6, 6, &[1.0]) };
        assert!(assemble(Field::Radar, RUN, 6, vec![(AS_IS, good()), (Part::Falling(|_| Some(Kind::Rain)), other)]).is_err());
    }

    #[test]
    fn a_rate_is_what_fell_since_the_step_before() {
        let water = |to, values: &[f32]| (AS_IS, message(small(), 0, to, values));
        let snow = |to, values: &[f32]| (Part::Snow(|v| v), message(small(), 0, to, values));
        let rate = |parts| assemble(Field::Rate, RUN, 12, parts);
        let known = |picture: &Picture| -> Vec<_> { picture.codes.iter().map(|c| Field::Rate.read(*c).map(|(v, kind)| ((v * 10.0).round() as i32, kind))).collect() };
        // Rain, snow, half of each, and less than rounding can tell.
        let now = || [water(12, &[16.0, 8.0, 9.0, 5.4]), snow(12, &[1.0, 7.0, 4.0, 0.0])];
        let before = || [water(6, &[10.0, 2.0, 3.0, 5.0]), snow(6, &[1.0, 1.0, 1.0, 0.0])];
        let picture = rate(now().into_iter().chain(before()).collect()).unwrap();
        assert_eq!(known(&picture), [Some((10, Some(Kind::Rain))), Some((10, Some(Kind::Snow))), Some((10, Some(Kind::Mix))), Some((0, None))]);
        // Ice counts only at this hour, and only where something falls.
        let ice = |to| (Part::Falling(|on| (on > 0.5).then_some(Kind::Mix)), message(small(), to, to, &[1.0]));
        let icy = rate(now().into_iter().chain(before()).chain([ice(12)]).collect()).unwrap();
        assert_eq!(known(&icy)[0], Some((10, Some(Kind::Mix))));
        assert_eq!(known(&icy)[3], Some((0, None)));
        let past = rate(now().into_iter().chain(before()).chain([ice(6)]).collect()).unwrap();
        assert_eq!(known(&past), known(&picture));
        // The first step has none before it.
        assert_eq!(known(&rate(now().into()).unwrap())[0], Some((13, Some(Kind::Rain))));
        // A piece missing, or for another time.
        for drop in 0..4 {
            let mut parts: Vec<_> = now().into_iter().chain(before()).collect();
            parts.remove(drop);
            assert!(rate(parts).is_err(), "without piece {drop}");
        }
        assert!(rate(now().into_iter().chain([water(6, &[1.0]), snow(9, &[1.0])]).collect()).is_err());
        assert!(rate(before().into()).is_err(), "an earlier hour's");
        // No data stays no data.
        let gap = rate(vec![water(12, &[f32::NAN]), snow(12, &[f32::NAN])]).unwrap();
        assert_eq!(known(&gap), [None; 4]);
    }

    #[test]
    fn two_kinds_at_once_are_a_mix() {
        let falls = |kind, on: &[f32]| (kind, message(small(), 6, 6, on));
        let rain = Part::Falling(|on| (on > 0.5).then_some(Kind::Rain));
        let snow = Part::Falling(|on| (on > 0.5).then_some(Kind::Snow));
        let picture = assemble(Field::Radar, RUN, 6, vec![(AS_IS, message(small(), 6, 6, &[30.0])), falls(rain, &[1.0, 0.0, 1.0, 0.0]), falls(snow, &[0.0, 1.0, 1.0, 0.0])]).unwrap();
        let kinds: Vec<_> = picture.codes.iter().map(|c| Field::Radar.read(*c).unwrap().1).collect();
        assert_eq!(kinds, [Some(Kind::Rain), Some(Kind::Snow), Some(Kind::Mix), None]);
    }

    /// Checked against the angle HRRR's makers give: wind along the grid turns by `sin(38.5) * (lon + 97.5)` degrees.
    #[test]
    fn winds_that_follow_the_grid_are_turned_to_true_north() {
        // Blowing up the grid's columns at 10 m/s, so from its south.
        let wind = assemble(Field::Wind, RUN, 6, vec![(Part::East, message(hrrr(), 6, 6, &[0.0])), (Part::North, message(hrrr(), 6, 6, &[10.0]))]).unwrap();
        for (lat, lon) in [(40.7, -74.0), (47.6, -122.3), (35.4, -97.5), (25.8, -80.2)] {
            let reading = wind.at(Point::from_lat_lon(lat, lon)).unwrap();
            let wanted = 180.0 + 38.5f64.to_radians().sin() * (lon + 97.5);
            let bearing = reading.bearing.unwrap();
            assert!((bearing - wanted).abs() < 0.8 && (reading.value - 10.0).abs() < 0.01, "{lat},{lon}: from {bearing} rather than {wanted}");
        }
    }
}
