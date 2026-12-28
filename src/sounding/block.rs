//! What a model says about the air over a small patch of ground, read from its file: a profile for each of its cells there.

use std::collections::BTreeMap;

use super::profile::{Level, Profile, dew_from_humidity, dew_from_moisture};
use crate::forecast::grib::{self, Label, Made, Message};
use crate::forecast::grid::Grid;
use crate::geo::{Point, distance_bearing};
use crate::net::Result;

/// More than any model's file has of what's asked for.
const MOST_FIELDS: usize = 600;

/// What's measured, among what a profile needs, by GRIB2's numbers for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum What {
    Temperature,
    DewPoint,
    Humidity,
    Moisture,
    East,
    North,
    Pressure,
    Height,
}

impl What {
    fn of(what: [u8; 3]) -> Option<Self> {
        Some(match what {
            [0, 0, 0] => What::Temperature,
            [0, 0, 6] => What::DewPoint,
            [0, 1, 0] => What::Moisture,
            [0, 1, 1] => What::Humidity,
            [0, 2, 2] => What::East,
            [0, 2, 3] => What::North,
            [0, 3, 0] => What::Pressure,
            [0, 3, 5] => What::Height,
            _ => return None,
        })
    }
}

/// Where it's measured. Levels are in pascals, which are whole.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Place {
    Ground,
    /// So many metres above it.
    Up(u32),
    Level(u32),
}

impl Place {
    fn of(label: &Label) -> Option<Self> {
        match label.level {
            _ if label.is_layer => None,
            (1, _) => Some(Place::Ground),
            (103, up_m) => Some(Place::Up(up_m as u32)),
            (100, pascals) => Some(Place::Level(pascals.round() as u32)),
            _ => None,
        }
    }
}

/// A patch of a model's cells, for one hour.
#[derive(Debug)]
pub struct Block {
    grid: Grid,
    winds_follow_grid: bool,
    fields: BTreeMap<(What, Place), Vec<f32>>,
}

/// The profile of one cell, and where that is.
#[derive(Clone, Debug, PartialEq)]
pub struct Column {
    pub profile: Profile,
    pub cell: Point,
    pub away_m: f64,
}

impl Block {
    /// Reads a file, which must be a run's for the time asked for.
    pub fn read(bytes: &[u8], run_ms: i64, valid_ms: i64) -> Result<Self> {
        let mut block: Option<Self> = None;
        for message in grib::split(bytes).take(MOST_FIELDS) {
            for (label, message) in grib::read_labelled(message?)? {
                let Some(name) = What::of(label.what).zip(Place::of(&label)) else { continue };
                let Message { grid, reference_ms, from_ms, to_ms, made, winds_follow_grid, values } = message;
                if made != Made::Alone {
                    return Err("a sounding's file isn't one forecast's".into());
                }
                if [reference_ms, from_ms, to_ms] != [run_ms, valid_ms, valid_ms] {
                    return Err("a sounding's file is for another time".into());
                }
                let block = block.get_or_insert_with(|| Self { grid, winds_follow_grid, fields: BTreeMap::new() });
                if (grid, winds_follow_grid) != (block.grid, block.winds_follow_grid) {
                    return Err("a sounding's fields are on different grids".into());
                }
                block.fields.insert(name, values);
            }
        }
        block.ok_or_else(|| "a sounding's file with nothing in it".into())
    }

    /// The air over the cell nearest to a place, if the block reaches it and the model has values there.
    pub fn column(&self, at: Point) -> Option<Column> {
        let cell = self.grid.cell(at)?;
        let (col, row) = (cell % self.grid.cols, cell / self.grid.cols);
        let center = self.grid.at(col as f64, row as f64);
        Some(Column { profile: self.profile(cell, col, row)?, cell: center, away_m: distance_bearing(at, center).0 })
    }

    fn profile(&self, cell: usize, col: usize, row: usize) -> Option<Profile> {
        let value = |what, place| self.fields.get(&(what, place))?.get(cell).map(|v| *v as f64).filter(|v| v.is_finite());
        let lean = if self.winds_follow_grid { self.grid.lean(col, row).to_radians() } else { 0.0 };
        let wind = |place| {
            let (east, north) = (value(What::East, place)?, value(What::North, place)?);
            Some([east * lean.cos() + north * lean.sin(), north * lean.cos() - east * lean.sin()])
        };
        let celsius = |what, place| Some(value(what, place)? - 273.15);
        let near = Place::Up(2);
        let ground_c = celsius(What::Temperature, near)?;
        let ground = Level {
            hpa: value(What::Pressure, Place::Ground)? / 100.0,
            height_m: value(What::Height, Place::Ground)?,
            temp_c: ground_c,
            dew_c: celsius(What::DewPoint, near).map(|dew_c| dew_c.min(ground_c)),
            wind: wind(Place::Up(10)),
        };
        let pressures = self.fields.keys().filter_map(|(what, place)| match (what, place) {
            (What::Temperature, Place::Level(pascals)) => Some(*pascals),
            _ => None,
        });
        let level = |pascals: u32| {
            let (place, hpa) = (Place::Level(pascals), pascals as f64 / 100.0);
            let temp_c = celsius(What::Temperature, place)?;
            let dew_c = match value(What::Moisture, place) {
                // Humidity can be over ice where it's cold, and this never is.
                Some(share) => dew_from_moisture(temp_c, share, hpa),
                None => value(What::Humidity, place).and_then(|percent| dew_from_humidity(temp_c, percent)),
            };
            Some(Level { hpa, height_m: value(What::Height, place)?, temp_c, dew_c, wind: wind(place) })
        };
        Profile::new(ground, pressures.filter_map(level).collect())
    }
}

#[cfg(test)]
impl Block {
    /// The same air over every cell of a patch.
    pub fn made_up(corner: [i32; 2], profile: &Profile) -> Self {
        let [south, west] = corner.map(f64::from);
        let grid = Grid::lat_lon(11, 11, [south - 0.25, west - 0.25], [south + 2.25, west + 2.25], false).unwrap();
        let mut fields = BTreeMap::new();
        for (i, level) in profile.levels().iter().enumerate() {
            let place = |up| if i == 0 { up } else { Place::Level((level.hpa * 100.0) as u32) };
            let [east, north] = level.wind.unwrap();
            let height = if i == 0 { Place::Ground } else { place(Place::Ground) };
            let values = [
                (What::Temperature, place(Place::Up(2)), level.temp_c + 273.15),
                (if i == 0 { What::DewPoint } else { What::Humidity }, place(Place::Up(2)), if i == 0 { level.dew_c.unwrap() + 273.15 } else { 40.0 }),
                (What::East, place(Place::Up(10)), east),
                (What::North, place(Place::Up(10)), north),
                (What::Height, height, level.height_m),
            ];
            fields.extend(values.map(|(what, place, value)| ((what, place), vec![value as f32; grid.len()])));
        }
        fields.insert((What::Pressure, Place::Ground), vec![profile.ground().hpa as f32 * 100.0; grid.len()]);
        Self { grid, winds_follow_grid: false, fields }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sounding::example::Example;

    #[test]
    fn a_spot_gets_its_nearest_cell_and_one_off_the_patch_gets_none() {
        let block = Block::made_up([34, -98], &Example::Stormy.profile());
        let column = block.column(Point::from_lat_lon(35.18, -97.44)).unwrap();
        assert!((column.cell.lat() - 35.25).abs() < 1e-6 && (column.cell.lon() + 97.5).abs() < 1e-6, "{:?}", column.cell);
        assert!((9_000.0..10_000.0).contains(&column.away_m), "{}", column.away_m);
        assert_eq!(column.profile.levels().len(), Example::Stormy.profile().levels().len());
        assert_eq!(block.column(Point::from_lat_lon(35.0, -90.0)), None);
    }

    #[test]
    fn a_cell_the_model_has_no_values_for_has_no_sounding() {
        let mut block = Block::made_up([34, -98], &Example::Stormy.profile());
        block.fields.get_mut(&(What::Temperature, Place::Up(2))).unwrap().fill(f32::NAN);
        assert_eq!(block.column(Point::from_lat_lon(35.18, -97.44)), None);
    }

    #[test]
    fn winds_along_a_leaning_grid_are_turned_to_true_north() {
        let mut block = Block::made_up([34, -98], &Example::Stormy.profile());
        let straight = block.profile(0, 0, 0).unwrap().ground().wind_from().unwrap();
        // Near the west coast, where the RAP's columns lean some 12 degrees to the left of true north.
        (block.grid, block.winds_follow_grid) = (Grid::lambert(11, 11, [47.0, -124.0], [13_545.0; 2], 265.0, [25.0; 2], 6_371_229.0).unwrap(), true);
        let turned = block.profile(0, 0, 0).unwrap().ground().wind_from().unwrap();
        let lean = 25f64.to_radians().sin() * (-124.0 + 95.0);
        assert!((turned[1] - straight[1] - lean).abs() < 1e-3 && (turned[0] - straight[0]).abs() < 1e-3, "{straight:?} {turned:?} {lean}");
    }

    #[test]
    fn a_page_or_half_a_file_is_not_a_sounding() {
        for bytes in [&b""[..], b"<html>Data file is not present</html>", b"GRIB\0\0\0\x02\0\0\0\0\0\0\x01\0"] {
            assert!(Block::read(bytes, 0, 0).is_err());
        }
    }

    /// Writes what Doppler makes of the air over every cell in each file in `$SOUNDINGS`, for comparing with another decoder and
    /// another's sums: tab-separated, to `$SOUNDINGS_OUT`.
    #[test]
    #[ignore = "needs files"]
    fn sounding_dump() {
        use std::fmt::Write;
        let folder = std::env::var("SOUNDINGS").expect("SOUNDINGS names a folder of NOMADS' files");
        let mut out = String::new();
        for file in std::fs::read_dir(folder).unwrap().map(|entry| entry.unwrap().path()) {
            let bytes = std::fs::read(&file).unwrap();
            let Some(Ok(first)) = grib::split(&bytes).next().map(|m| m.and_then(grib::read)) else { continue };
            let block = Block::read(&bytes, first[0].reference_ms, first[0].to_ms).unwrap();
            let name = file.file_stem().unwrap().to_string_lossy();
            for cell in 0..block.grid.len() {
                let (col, row) = (cell % block.grid.cols, cell / block.grid.cols);
                let at = block.grid.at(col as f64, row as f64);
                let Column { profile, .. } = block.column(at).unwrap();
                for level in profile.levels() {
                    let [speed, from] = level.wind_from().unwrap();
                    writeln!(
                        out,
                        "L\t{name}\t{cell}\t{}\t{}\t{}\t{}\t{speed}\t{from}",
                        level.hpa,
                        level.height_m,
                        level.temp_c,
                        level.dew_c.unwrap_or(f64::NAN)
                    )
                    .unwrap();
                }
                let lift = profile.most_unstable().unwrap();
                let [free, stop] = lift.free.map_or([f64::NAN; 2], |ends| ends.map(|mark| mark.hpa));
                let shear = profile.shear().unwrap();
                writeln!(
                    out,
                    "D\t{name}\t{cell}\t{}\t{}\t{}\t{free}\t{stop}\t{}\t{}\t{}\t{}\t{:?}",
                    lift.energy,
                    lift.cap,
                    lift.cloud.hpa,
                    lift.from.hpa,
                    shear[0].hypot(shear[1]),
                    profile.water_mm(),
                    at.lat(),
                    profile.freezing()
                )
                .unwrap();
            }
        }
        std::fs::write(std::env::var("SOUNDINGS_OUT").expect("SOUNDINGS_OUT names a file"), out).unwrap();
    }
}
