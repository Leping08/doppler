//! One field at one time, ready for the map: its pieces put together, in the units and codes every model shares.

mod example;
mod rate;

use super::field::{Field, Kind};
use super::grib::Message;
use super::grid::{Grid, Shape};
use super::isobars::{self, Isobars, MISSING};
use super::{Lead, Part, Run, spin};
use crate::geo::Point;
use crate::net::Result;

#[derive(Debug)]
pub struct Picture {
    pub field: Field,
    pub run: Run,
    pub lead: Lead,
    pub grid: Grid,
    /// One for each cell, in the grid's own order. See [`Field::code`].
    pub codes: Vec<u16>,
    /// Where the wind blows from, clockwise from true north in 256ths of a turn. Empty for other fields.
    pub bearings: Vec<u8>,
    /// How many forecasts it's from, at least, if it's from more than one.
    pub members: Option<u8>,
    /// The lines over pressure, or of how high the level is over spin. Nothing else has any.
    pub isobars: Option<Isobars>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reading {
    pub value: f32,
    pub kind: Option<Kind>,
    /// Where the wind blows from, in degrees clockwise from true north.
    pub bearing: Option<f64>,
}

/// Puts a field together. For a total that means every part of it, from the start of the run to the time. Pieces for
/// another run, time or grid are refused: a picture must be what its label says.
#[cfg(test)]
pub fn assemble(field: Field, run: Run, lead: Lead, pieces: Vec<(Part, Message)>) -> Result<Picture> {
    assemble_each(field, run, lead, pieces.into_iter().map(Ok))
}

/// The same, from pieces read one at a time. Only a total's sum so far and the next piece are held at once, so that one in
/// dozens of parts takes no more memory than any other field.
pub fn assemble_each(field: Field, run: Run, lead: Lead, pieces: impl IntoIterator<Item = Result<(Part, Message)>>) -> Result<Picture> {
    let valid = run.at(lead);
    let pieces = fitting(run, pieces);
    if field == Field::Rate {
        return rate::assemble(run, lead, pieces);
    }
    if field.is_total() {
        let (grid, values) = total([run.ms, valid], pieces)?;
        return Ok(Picture::of_total(field, run, lead, grid, values));
    }
    let mut grid = None;
    let mut parts = Parts::default();
    for piece in pieces {
        let (part, message) = piece?;
        grid.get_or_insert(message.grid);
        if message.to_ms != valid {
            return Err("a field for another time".into());
        }
        parts.add(field, part, message)?;
    }
    parts.into_picture(field, run, lead, grid.ok_or("a field with nothing in it")?)
}

/// What a field at one moment is made of, as far as its pieces are in.
#[derive(Default)]
struct Parts {
    values: Option<Vec<f32>>,
    /// The values go with no arrows, though the field has them.
    is_bare: bool,
    east: Option<Message>,
    north: Option<Message>,
    bearings: Vec<u8>,
    humidity: Option<Message>,
    pressure: Option<Message>,
    /// How high the field's level is, in decametres.
    heights: Option<Vec<f32>>,
    /// Where the field's level is under the ground, and a model makes something up.
    buried: Vec<bool>,
    /// What falls in each cell, as one more than its [`Kind`].
    kinds: Vec<u8>,
}

impl Parts {
    fn add(&mut self, field: Field, part: Part, message: Message) -> Result<()> {
        match part {
            Part::Value(convert) => add_up(&mut self.values, converted(message.values, convert)),
            Part::Share(_) => return Err("a share without its total".into()),
            Part::Bare(convert) if field.has_arrows() && self.values.is_none() => {
                self.values = Some(converted(message.values, convert));
                self.is_bare = true;
            }
            Part::Bare(_) => return Err("a value without arrows in a field that has none".into()),
            Part::East => self.east = Some(message),
            Part::North => self.north = Some(message),
            Part::Humidity if field == Field::DewPoint => self.humidity = Some(message),
            Part::GroundPressure if field == Field::DewPoint => self.pressure = Some(message),
            Part::GroundPressure if let Some(level) = field.level_mb() => {
                self.buried = message.values.iter().map(|pascals| *pascals < level * 100.0).collect();
            }
            Part::Humidity | Part::GroundPressure => return Err("a dew point's piece in another field".into()),
            Part::Height if field == Field::Spin => self.heights = Some(converted(message.values, |metres| metres / 10.0)),
            Part::AbsoluteSpin if field == Field::Spin => self.values = Some(spin::without_the_earths(&message.grid, message.values)),
            Part::Height | Part::AbsoluteSpin => return Err("spin's piece in another field".into()),
            Part::Bearing => {
                let lean = leans(&message);
                self.bearings = message.values.iter().enumerate().map(|(i, from)| bearing(*from as f64 + lean(i))).collect();
            }
            Part::Snow(_) => return Err("snow in a field that isn't a rate".into()),
            Part::Falling(what) => self.add_falling(what, message.values),
        }
        Ok(())
    }

    /// Where more than one kind falls it's a mix.
    fn add_falling(&mut self, what: fn(f32) -> Option<Kind>, values: Vec<f32>) {
        self.kinds.resize(values.len(), 0);
        for (held, value) in self.kinds.iter_mut().zip(values) {
            let Some(kind) = what(value) else { continue };
            let code = kind as u8 + 1;
            *held = if *held == 0 || *held == code { code } else { Kind::Mix as u8 + 1 };
        }
    }

    fn into_picture(mut self, field: Field, run: Run, lead: Lead, grid: Grid) -> Result<Picture> {
        self.work_out_dew_point()?;
        let mut values = self.take_values(field, &grid)?;
        if self.heights.is_some() != (field == Field::Spin) {
            return Err("spin without its level's height".into());
        }
        if field == Field::Spin {
            values = spin::averaged(&grid, values);
        }
        values.iter_mut().zip(&self.buried).filter(|(_, buried)| **buried).for_each(|(value, _)| *value = f32::NAN);
        let codes = values.into_iter().enumerate().map(|(i, value)| field.code(value, self.kind(i))).collect();
        let picture = Picture::new(field, run, lead, grid, codes, self.bearings);
        Ok(match self.heights {
            Some(heights) => picture.with_heights(&heights),
            None => picture,
        })
    }

    fn work_out_dew_point(&mut self) -> Result<()> {
        match (&self.humidity, &self.pressure, &self.values) {
            (None, None, _) => Ok(()),
            (Some(humidity), Some(pressure), None) => {
                self.values = Some(humidity.values.iter().zip(&pressure.values).map(|(share, pascals)| dew_point(*share, *pascals)).collect());
                Ok(())
            }
            _ => Err("a dew point with a piece missing".into()),
        }
    }

    /// The field's values, whichever way they came, once all that goes with them is there too.
    fn take_values(&mut self, field: Field, grid: &Grid) -> Result<Vec<f32>> {
        match (self.values.take(), self.east.take(), self.north.take()) {
            (Some(values), None, None) if self.bearings.is_empty() != (field.has_arrows() && !self.is_bare) => Ok(values),
            (Some(values), Some(east), Some(north)) if field.has_arrows() && !field.is_wind() && self.bearings.is_empty() => {
                self.bearings = wind_bearings(&east, &north);
                Ok(values)
            }
            (None, Some(east), Some(north)) if field.is_wind() && self.bearings.is_empty() => {
                self.bearings = wind_bearings(&east, &north);
                Ok(east.values.into_iter().zip(north.values).map(|(u, v)| u.hypot(v)).collect())
            }
            // Only the grid's own rows and columns will do on a cone.
            (None, Some(east), Some(north)) if field == Field::Spin && (east.winds_follow_grid || matches!(grid.shape, Shape::LatLon { .. })) => {
                Ok(spin::of(grid, &east.values, &north.values))
            }
            _ => Err("a field with a piece missing".into()),
        }
    }

    fn kind(&self, cell: usize) -> Option<Kind> {
        let code = self.kinds.get(cell)?.checked_sub(1)?;
        Kind::ALL.get(code as usize).copied()
    }
}

/// Puts together a total that may begin after its run did. If its pieces go back to the start all the same, `before` has what fell
/// until then, to take away.
pub fn assemble_since<P: IntoIterator<Item = Result<(Part, Message)>>>(
    field: Field,
    run: Run,
    [since, lead]: [Lead; 2],
    pieces: P,
    before: Option<P>,
) -> Result<Picture> {
    if since == Lead::START {
        return assemble_each(field, run, lead, pieces);
    }
    if !field.is_total() {
        return Err("only a total begins at a time of its own".into());
    }
    let from = run.at(since);
    let starts = if before.is_some() { run.ms } else { from };
    let (grid, mut values) = total([starts, run.at(lead)], fitting(run, pieces))?;
    if let Some(before) = before {
        let (same, fell) = total([run.ms, from], fitting(run, before))?;
        if same != grid {
            return Err("a total on two grids".into());
        }
        // Each is rounded on its own, so what's left of nothing may come out just below it. No data stays no data.
        values.iter_mut().zip(fell).for_each(|(value, fell)| *value = if *value < fell { 0.0 } else { *value - fell });
    }
    Ok(Picture::of_total(field, run, lead, grid, values))
}

/// Pieces as they're read, as long as they're from one run and on one grid.
fn fitting(run: Run, pieces: impl IntoIterator<Item = Result<(Part, Message)>>) -> impl Iterator<Item = Result<(Part, Message)>> {
    let mut grid = None;
    pieces.into_iter().map(move |piece| {
        let (part, message) = piece?;
        if message.reference_ms != run.ms {
            return Err("a field from another run".into());
        }
        if *grid.get_or_insert(message.grid) != message.grid {
            return Err("a field in pieces that don't fit together".into());
        }
        Ok((part, message))
    })
}

/// What adds up from one moment to another, from its parts or the share of each that counts.
fn total([from, to]: [i64; 2], pieces: impl Iterator<Item = Result<(Part, Message)>>) -> Result<(Grid, Vec<f32>)> {
    let mut periods = Vec::new();
    let mut share: Option<([i64; 2], Vec<f32>)> = None;
    let (mut grid, mut sum) = (None, None);
    for piece in pieces {
        let (part, message) = piece?;
        let period = [message.from_ms, message.to_ms];
        match part {
            Part::Value(convert) => {
                let mut values = converted(message.values, convert);
                if let Some((of, shares)) = share.take() {
                    if of != period {
                        return Err("a share of another total".into());
                    }
                    values.iter_mut().zip(shares).for_each(|(value, share)| *value *= share);
                }
                grid.get_or_insert(message.grid);
                add_up(&mut sum, values);
                periods.push(period);
            }
            Part::Share(convert) if share.is_none() => share = Some((period, converted(message.values, convert))),
            Part::Share(_) => return Err("a share without its total".into()),
            _ => return Err("something else in a total".into()),
        }
    }
    periods.sort();
    // Each part must take up where the last left off.
    let end = periods.iter().try_fold(from, |at, [from, to]| (*from == at).then_some(*to));
    if end != Some(to) || share.is_some() {
        return Err("a total with a gap in it, or for another time".into());
    }
    grid.zip(sum).ok_or_else(|| "a field with nothing in it".into())
}

/// Turned into another unit where they are, since a fine grid has millions.
fn converted(mut values: Vec<f32>, convert: impl Fn(f32) -> f32) -> Vec<f32> {
    values.iter_mut().for_each(|value| *value = convert(*value));
    values
}

fn add_up(sum: &mut Option<Vec<f32>>, more: Vec<f32>) {
    match sum {
        Some(sum) => sum.iter_mut().zip(more).for_each(|(total, more)| *total += more),
        None => *sum = Some(more),
    }
}

/// The temperature in degrees Celsius that air would have to cool to for dew, from the share of its weight that is water and its
/// pressure in pascals.
fn dew_point(humidity: f32, pressure: f32) -> f32 {
    /// What water vapour weighs beside dry air.
    const LIGHTER: f32 = 0.622;
    // The vapour's own pressure in hPa, then Bolton's formula for it turned about.
    let vapor = pressure / 100.0 * humidity.max(1e-9) / (LIGHTER + (1.0 - LIGHTER) * humidity);
    let log = (vapor / 6.112).ln();
    243.5 * log / (17.67 - log)
}

/// Where the wind blows from in every cell, turned to true north if it follows the grid.
fn wind_bearings(east: &Message, north: &Message) -> Vec<u8> {
    let lean = leans(east);
    let from = |(i, (u, v)): (usize, (&f32, &f32))| bearing((-u).atan2(-v).to_degrees() as f64 + lean(i));
    east.values.iter().zip(&north.values).enumerate().map(from).collect()
}

/// What to add to a wind's bearing in each cell to have it from true north.
fn leans(wind: &Message) -> impl Fn(usize) -> f64 {
    let (grid, follows) = (wind.grid, wind.winds_follow_grid);
    move |i| if follows { grid.lean(i % grid.cols, i / grid.cols) } else { 0.0 }
}

/// Degrees as 256ths of a turn.
fn bearing(degrees: f64) -> u8 {
    (degrees.rem_euclid(360.0) / 360.0 * 256.0).round() as u16 as u8
}

impl Picture {
    /// Works out everything that's drawn from it, so call this off the main thread.
    pub(super) fn new(field: Field, run: Run, lead: Lead, grid: Grid, codes: Vec<u16>, bearings: Vec<u8>) -> Self {
        let isobars = (field == Field::Pressure).then(|| {
            let raw: Vec<f32> = codes.iter().map(|code| field.read(*code).map_or(MISSING, |v| v.0)).collect();
            Isobars::find(&grid, &raw, isobars::PRESSURE)
        });
        Self { field, run, lead, grid, codes, bearings, members: None, isobars }
    }

    fn of_total(field: Field, run: Run, lead: Lead, grid: Grid, values: Vec<f32>) -> Self {
        let codes = values.into_iter().map(|value| field.code(value, None)).collect();
        Self::new(field, run, lead, grid, codes, Vec::new())
    }

    /// Lines over it for how high its level is, in decametres.
    fn with_heights(mut self, heights: &[f32]) -> Self {
        let raw: Vec<f32> = heights.iter().map(|height| if height.is_nan() { MISSING } else { *height }).collect();
        self.isobars = Some(Isobars::find(&self.grid, &raw, isobars::HEIGHT));
        self
    }

    /// When it's for, in Unix milliseconds.
    pub fn valid_ms(&self) -> i64 {
        self.run.at(self.lead)
    }

    /// What the model says for the cell a place is in. None off its grid, or where it has no value.
    pub fn at(&self, place: Point) -> Option<Reading> {
        let cell = self.grid.cell(place)?;
        let (value, kind) = self.field.read(self.codes[cell])?;
        Some(Reading { value, kind, bearing: self.bearings.get(cell).map(|b| *b as f64 / 256.0 * 360.0) })
    }

    /// The memory it takes.
    pub fn bytes(&self) -> usize {
        self.codes.len() * 2 + self.bearings.len() + self.isobars.as_ref().map_or(0, Isobars::bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::forecast::HOUR_MS;
    use crate::forecast::grib::Made;

    const RUN: Run = Run::new(1_798_297_200_000);

    fn hrrr() -> Grid {
        Grid::lambert(1799, 1059, [21.138123, 237.280472], [3000.0; 2], 262.5, [38.5; 2], 6_371_229.0).unwrap()
    }

    fn small() -> Grid {
        Grid::lat_lon(2, 2, [40.0, 260.0], [39.0, 261.0], false).unwrap()
    }

    /// Values from one hour of the run to another.
    fn message(grid: Grid, from: i64, to: i64, values: &[f32]) -> Message {
        let values = if values.len() == 1 { vec![values[0]; grid.len()] } else { values.to_vec() };
        Message {
            grid,
            reference_ms: RUN.ms,
            from_ms: RUN.ms + from * HOUR_MS,
            to_ms: RUN.ms + to * HOUR_MS,
            made: Made::Alone,
            winds_follow_grid: true,
            values,
        }
    }

    fn values(picture: &Picture) -> Vec<Option<i32>> {
        picture.codes.iter().map(|c| picture.field.read(*c).map(|v| v.0.round() as i32)).collect()
    }

    #[test]
    fn a_total_is_added_up_from_its_parts_and_never_with_one_missing() {
        let part = |from, to, values: &[f32]| (Part::AS_IS, message(small(), from, to, values));
        let total = |parts| assemble(Field::Precipitation, RUN, Lead::hours(9), parts);
        let whole = total(vec![part(6, 9, &[1.0, 2.0, f32::NAN, 0.0]), part(0, 3, &[10.0]), part(3, 6, &[100.0])]).unwrap();
        assert_eq!(values(&whole), [Some(111), Some(112), None, Some(110)]);
        assert!(total(vec![part(0, 9, &[5.0])]).is_ok());
        assert!(total(vec![part(6, 9, &[5.0]), part(0, 3, &[5.0])]).is_err(), "a gap");
        assert!(total(vec![part(6, 9, &[5.0]), part(0, 7, &[5.0])]).is_err(), "an overlap");
        assert!(total(vec![part(0, 6, &[5.0])]).is_err(), "an earlier hour's");
        assert!(total(vec![]).is_err());
    }

    #[test]
    fn a_total_that_begins_later_leaves_out_what_fell_before() {
        let part = |from, to, values: &[f32]| Ok((Part::AS_IS, message(small(), from, to, values)));
        let since = |parts: Vec<Result<(Part, Message)>>, before: Option<Vec<Result<(Part, Message)>>>| {
            assemble_since(Field::Precipitation, RUN, [6, 12].map(Lead::hours), parts, before)
        };
        let whole = || vec![part(0, 12, &[30.0, 20.0, f32::NAN, 9.98])];
        let left = since(whole(), Some(vec![part(0, 6, &[10.0, 0.0, 5.0, 10.0])])).unwrap();
        assert_eq!(values(&left), [Some(20), Some(20), None, Some(0)], "rounding never leaves less than nothing");
        assert_eq!(values(&since(vec![part(9, 12, &[1.0]), part(6, 9, &[2.0])], None).unwrap()), [Some(3); 4], "or its parts begin just then");
        assert!(since(whole(), None).is_err(), "never the whole run's in its place");
        assert!(since(vec![part(6, 12, &[1.0])], Some(vec![part(0, 6, &[1.0])])).is_err() && since(whole(), Some(vec![part(0, 3, &[1.0])])).is_err());
        assert!(assemble_since(Field::Temperature, RUN, [6, 12].map(Lead::hours), vec![part(12, 12, &[1.0])], None).is_err());
    }

    #[test]
    fn a_picture_of_another_time_or_grid_is_refused() {
        let good = || message(small(), 6, 6, &[20.0]);
        assert!(assemble(Field::Temperature, RUN, Lead::hours(6), vec![(Part::AS_IS, good())]).is_ok());
        assert!(assemble(Field::Temperature, RUN, Lead::hours(7), vec![(Part::AS_IS, good())]).is_err());
        assert!(assemble(Field::Temperature, Run::new(RUN.ms - HOUR_MS), Lead::hours(7), vec![(Part::AS_IS, good())]).is_err());
        assert!(assemble(Field::Wind, RUN, Lead::hours(6), vec![(Part::East, good())]).is_err(), "half a wind");
        let other = Message { grid: hrrr(), ..message(hrrr(), 6, 6, &[1.0]) };
        assert!(assemble(Field::Radar, RUN, Lead::hours(6), vec![(Part::AS_IS, good()), (Part::Falling(|_| Some(Kind::Rain)), other)]).is_err());
    }

    #[test]
    fn a_rate_is_what_fell_since_the_step_before() {
        let water = |to, values: &[f32]| (Part::AS_IS, message(small(), 0, to, values));
        let snow = |to, values: &[f32]| (Part::Snow(|v| v), message(small(), 0, to, values));
        let rate = |parts| assemble(Field::Rate, RUN, Lead::hours(12), parts);
        let known =
            |picture: &Picture| -> Vec<_> { picture.codes.iter().map(|c| Field::Rate.read(*c).map(|(v, kind)| ((v * 10.0).round() as i32, kind))).collect() };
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
    fn a_share_counts_only_part_of_its_own_total() {
        let share = |from, to, values: &[f32]| (Part::Share(|v| v), message(small(), from, to, values));
        let part = |from, to, values: &[f32]| (Part::AS_IS, message(small(), from, to, values));
        let total = |parts| assemble(Field::Snowfall, RUN, Lead::hours(12), parts);
        let snow = total(vec![share(6, 12, &[1.0, 0.0, 0.5, 1.0]), part(6, 12, &[20.0]), share(0, 6, &[0.0, 0.0, 1.0, 1.0]), part(0, 6, &[100.0])]).unwrap();
        assert_eq!(values(&snow), [Some(20), Some(0), Some(110), Some(120)]);
        assert!(total(vec![share(0, 6, &[1.0]), part(0, 12, &[20.0])]).is_err(), "for another period");
        assert!(total(vec![part(0, 12, &[20.0]), share(0, 12, &[1.0])]).is_err(), "nothing left to share");
        assert!(total(vec![share(0, 12, &[1.0]), share(0, 12, &[1.0]), part(0, 12, &[20.0])]).is_err());
        assert!(assemble(Field::Temperature, RUN, Lead::hours(12), vec![share(12, 12, &[1.0]), part(12, 12, &[20.0])]).is_err());
    }

    #[test]
    fn a_wind_may_come_as_a_speed_and_a_bearing() {
        let still = |values: &[f32]| Message { winds_follow_grid: false, ..message(small(), 6, 6, values) };
        let wind = assemble(Field::Wind, RUN, Lead::hours(6), vec![(Part::AS_IS, still(&[10.0])), (Part::Bearing, still(&[0.0, 90.0, 270.0, 360.0]))]).unwrap();
        assert_eq!((wind.bearings.as_slice(), values(&wind)), (&[0, 64, 192, 0][..], vec![Some(10); 4]));
        assert!(assemble(Field::Wind, RUN, Lead::hours(6), vec![(Part::AS_IS, still(&[10.0]))]).is_err(), "no bearing");
        assert!(assemble(Field::Wind, RUN, Lead::hours(6), vec![(Part::Bearing, still(&[10.0]))]).is_err(), "no speed");
        assert!(assemble(Field::Gusts, RUN, Lead::hours(6), vec![(Part::AS_IS, still(&[10.0])), (Part::Bearing, still(&[10.0]))]).is_err());
    }

    #[test]
    fn a_temperature_on_a_level_comes_with_its_wind_and_is_blank_under_the_ground() {
        let level = |values: &[f32]| Message { winds_follow_grid: false, ..message(small(), 6, 6, values) };
        let wind = || [(Part::East, level(&[10.0])), (Part::North, level(&[0.0]))];
        let picture = |parts: Vec<_>| assemble(Field::TemperatureAloft, RUN, Lead::hours(6), parts);
        let warm = || (Part::AS_IS, level(&[5.0, 6.0, 7.0, 8.0]));
        // The ground is higher than 850 mb where less than that presses on it.
        let ground = (Part::GroundPressure, level(&[101_300.0, 85_100.0, 84_900.0, 70_000.0]));
        let made = picture([ground, warm()].into_iter().chain(wind()).collect()).unwrap();
        assert_eq!((values(&made), made.bearings.as_slice()), (vec![Some(5), Some(6), None, None], &[192; 4][..]));
        assert_eq!(values(&picture([warm()].into_iter().chain(wind()).collect()).unwrap()), [Some(5), Some(6), Some(7), Some(8)]);
        assert!(picture(vec![warm()]).is_err(), "no wind");
        assert!(picture(wind().into()).is_err(), "a wind is no temperature");
        assert!(assemble(Field::Temperature, RUN, Lead::hours(6), [warm()].into_iter().chain(wind()).collect()).is_err(), "nothing to do with a wind there");
        assert!(assemble(Field::JetStream, RUN, Lead::hours(6), wind().into()).is_ok_and(|jet| values(&jet) == [Some(10); 4] && jet.bearings == [192; 4]));
    }

    #[test]
    fn spin_is_the_same_whichever_way_a_model_gives_it() {
        let grid = Grid::lat_lon(60, 40, [50.0, 240.0], [30.5, 269.5], false).unwrap();
        let of = |values: Vec<f32>| Message { winds_follow_grid: false, ..message(grid, 6, 6, &values) };
        let each = |value: &dyn Fn(f64) -> f64| (0..grid.len()).map(|i| value(grid.latitude(i % 60, i / 60)) as f32).collect::<Vec<_>>();
        // Air that goes round the earth's axis with a tenth of its rate.
        let (rate, earth) = (7.292e-6, 7.292_115e-5);
        let height = || (Part::Height, of(vec![5520.0; 2400]));
        let picture = |parts: Vec<_>| assemble(Field::Spin, RUN, Lead::hours(6), parts);
        let ways = [
            vec![(Part::Value(|spin| spin * 1e5), of(each(&|lat| 2.0 * rate * lat.sin())))],
            vec![(Part::AbsoluteSpin, of(each(&|lat| 2.0 * (rate + earth) * lat.sin())))],
            vec![(Part::East, of(each(&|lat| rate * 6_371_229.0 * lat.cos()))), (Part::North, of(vec![0.0; 2400]))],
        ];
        for way in ways {
            let made = picture([height()].into_iter().chain(way.clone()).collect()).unwrap();
            for cell in [0, 1230, 2399] {
                let (value, wanted) = (Field::Spin.read(made.codes[cell]).unwrap().0 as f64, 2e5 * rate * grid.latitude(cell % 60, cell / 60).sin());
                assert!((value - wanted).abs() < 0.03, "{:?}: {value} rather than {wanted}", way[0].0);
            }
            let lines = made.isobars.unwrap();
            assert!(lines.steps == isobars::HEIGHT && lines.smooth.iter().all(|height| (height - 552.0).abs() < 0.01), "in decametres");
            assert!(picture(way.clone()).is_err(), "without its height");
        }
        assert!(picture(vec![height()]).is_err(), "nothing but its height");
        assert!(assemble(Field::Temperature, RUN, Lead::hours(6), vec![height(), (Part::AS_IS, of(vec![1.0; 2400]))]).is_err());
        // Toward true north the sums would need another grid's sides.
        let cone = |part| (part, Message { winds_follow_grid: false, ..message(hrrr(), 6, 6, &[1.0]) });
        assert!(picture(vec![cone(Part::Height), cone(Part::East), cone(Part::North)]).is_err());
    }

    /// Set against NOAA's own dew points for the same places, from `gfs.t06z.pgrb2.0p25.f006` of 26 December 2026.
    #[test]
    fn a_dew_point_comes_from_humidity_and_pressure() {
        // Miami, Denver, Quito, which is high up, and Yakutsk, which is cold and dry.
        let humidity = [0.009872394, 0.0026012468, 0.010419979, 0.00012094981];
        let pressure = [102468.47, 83650.87, 71441.27, 99526.07];
        let wanted = [14.13, -7.47, 9.53, -39.87];
        let picture = |parts| assemble(Field::DewPoint, RUN, Lead::hours(6), parts);
        let (humid, press) = ((Part::Humidity, message(small(), 6, 6, &humidity)), (Part::GroundPressure, message(small(), 6, 6, &pressure)));
        let dew = picture(vec![humid.clone(), press.clone()]).unwrap();
        for (code, wanted) in dew.codes.iter().zip(wanted) {
            let value = Field::DewPoint.read(*code).unwrap().0;
            assert!((value - wanted).abs() < 0.12, "{value} rather than {wanted}");
        }
        assert!(picture(vec![humid.clone()]).is_err() && picture(vec![press.clone()]).is_err(), "half of it");
        assert!(picture(vec![humid.clone(), press.clone(), (Part::AS_IS, message(small(), 6, 6, &[1.0]))]).is_err());
        assert!(assemble(Field::Temperature, RUN, Lead::hours(6), vec![humid, press]).is_err());
        assert!(dew_point(f32::NAN, 1e5).is_nan() && dew_point(0.0, 1e5) < -90.0);
    }

    #[test]
    fn a_piece_that_cannot_be_read_spoils_the_picture() {
        let part = |from, to| Ok((Part::AS_IS, message(small(), from, to, &[5.0])));
        let total = |parts: Vec<Result<(Part, Message)>>| assemble_each(Field::Precipitation, RUN, Lead::hours(12), parts);
        assert!(total(vec![part(6, 12), part(0, 6)]).is_ok());
        assert!(total(vec![part(6, 12), part(0, 6), Err("damaged".into())]).is_err());
    }

    #[test]
    fn two_kinds_at_once_are_a_mix() {
        let falls = |kind, on: &[f32]| (kind, message(small(), 6, 6, on));
        let rain = Part::Falling(|on| (on > 0.5).then_some(Kind::Rain));
        let snow = Part::Falling(|on| (on > 0.5).then_some(Kind::Snow));
        let picture = assemble(
            Field::Radar,
            RUN,
            Lead::hours(6),
            vec![(Part::AS_IS, message(small(), 6, 6, &[30.0])), falls(rain, &[1.0, 0.0, 1.0, 0.0]), falls(snow, &[0.0, 1.0, 1.0, 0.0])],
        )
        .unwrap();
        let kinds: Vec<_> = picture.codes.iter().map(|c| Field::Radar.read(*c).unwrap().1).collect();
        assert_eq!(kinds, [Some(Kind::Rain), Some(Kind::Snow), Some(Kind::Mix), None]);
    }

    /// Checked against the angle HRRR's makers give: wind along the grid turns by `sin(38.5) * (lon + 97.5)` degrees.
    #[test]
    fn winds_that_follow_the_grid_are_turned_to_true_north() {
        // Blowing up the grid's columns at 10 m/s, so from its south.
        let wind = assemble(Field::Wind, RUN, Lead::hours(6), vec![(Part::East, message(hrrr(), 6, 6, &[0.0])), (Part::North, message(hrrr(), 6, 6, &[10.0]))])
            .unwrap();
        for (lat, lon) in [(40.7, -74.0), (47.6, -122.3), (35.4, -97.5), (25.8, -80.2)] {
            let reading = wind.at(Point::from_lat_lon(lat, lon)).unwrap();
            let wanted = 180.0 + 38.5f64.to_radians().sin() * (lon + 97.5);
            let bearing = reading.bearing.unwrap();
            assert!((bearing - wanted).abs() < 0.8 && (reading.value - 10.0).abs() < 0.01, "{lat},{lon}: from {bearing} rather than {wanted}");
        }
    }
}
