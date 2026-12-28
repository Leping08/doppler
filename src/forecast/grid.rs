//! Where a model's cells lie on the earth. The shader does the same sums.

use crate::geo::Point;
use crate::net::Result;

/// As the models have it.
pub const EARTH_M: f64 = 6_371_229.0;

/// Cells in rows. Row and column nought is the first in the file, wherever that is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grid {
    pub cols: usize,
    pub rows: usize,
    pub shape: Shape,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    /// Even steps of latitude and longitude.
    LatLon {
        /// The first cell's centre, in degrees.
        lat: f64,
        lon: f64,
        /// From one row or column to the next, in degrees. Less than nought where they run south or west.
        lat_step: f64,
        lon_step: f64,
        /// The last column meets the first, all the way round the world.
        wraps: bool,
    },
    /// Even steps on a cone over the northern hemisphere, with the pole at its tip.
    Lambert {
        /// How much of a turn the cone opens to.
        cone: f64,
        /// The longitude that runs straight up the grid, in degrees.
        up_lon: f64,
        /// Columns, and rows, from the pole to the equator.
        reach: [f64; 2],
        /// The pole's column and row, which are off the grid.
        pole: [f64; 2],
    },
}

impl Grid {
    pub fn len(&self) -> usize {
        self.cols * self.rows
    }

    /// From the first and last cells' latitude and longitude. `west` says columns run westward.
    pub fn lat_lon(cols: usize, rows: usize, from: [f64; 2], to: [f64; 2], west: bool) -> Result<Self> {
        let across = if west { -(from[1] - to[1]).rem_euclid(360.0) } else { (to[1] - from[1]).rem_euclid(360.0) };
        let (lat_step, lon_step) = ((to[0] - from[0]) / (rows - 1) as f64, across / (cols - 1) as f64);
        let is_sound = [from[0], to[0]].iter().all(|lat| lat.abs() <= 90.0) && lat_step.abs() > 1e-4 && lon_step.abs() > 1e-4;
        if !is_sound {
            return Err(format!("a grid from {from:?} to {to:?}").into());
        }
        let wraps = (lon_step.abs() * cols as f64 - 360.0).abs() < lon_step.abs() * 0.1;
        Ok(Self { cols, rows, shape: Shape::LatLon { lat: from[0], lon: from[1], lat_step, lon_step, wraps } })
    }

    /// From the first cell's latitude and longitude, and how far apart columns and rows are in metres, which is less than
    /// nought where they run west or south.
    pub fn lambert(cols: usize, rows: usize, from: [f64; 2], cell_m: [f64; 2], up_lon: f64, true_lats: [f64; 2], earth_m: f64) -> Result<Self> {
        let [first, second] = true_lats.map(f64::to_radians);
        let is_sound =
            [from[0], true_lats[0], true_lats[1]].iter().all(|lat| (1.0..89.0).contains(lat)) && cell_m.iter().all(|m| (100.0..1e6).contains(&m.abs()));
        if !is_sound {
            return Err(format!("a cone at {true_lats:?} from {from:?} with cells of {cell_m:?} m").into());
        }
        let cone =
            if (first - second).abs() < 1e-9 { first.sin() } else { (first.cos() / second.cos()).ln() / (shrink(true_lats[0]) / shrink(true_lats[1])).ln() };
        let reach_m = earth_m * first.cos() / cone / shrink(true_lats[0]).powf(cone);
        let (out_m, around) = (reach_m * shrink(from[0]).powf(cone), (cone * turn(from[1] - up_lon)).to_radians());
        let reach = cell_m.map(|m| reach_m / m);
        let pole = [-out_m * around.sin() / cell_m[0], out_m * around.cos() / cell_m[1]];
        Ok(Self { cols, rows, shape: Shape::Lambert { cone, up_lon, reach, pole } })
    }

    /// The column and row at a place, counted from the first cell's centre, if the grid covers it. On a grid
    /// that goes round the world the column may be up to one past the last, on the way back to the first.
    pub fn place(&self, at: Point) -> Option<[f64; 2]> {
        let (lat, lon) = (at.lat(), at.lon());
        let (cols, rows) = (self.cols as f64, self.rows as f64);
        let ([col, row], wraps) = match self.shape {
            Shape::LatLon { lat: first_lat, lon: first_lon, lat_step, lon_step, wraps } => {
                let way = lon_step.signum();
                // Half a cell's leeway, so that the first column reaches as far to its outer side as to its inner.
                let along = ((lon - first_lon) * way + lon_step.abs() / 2.0).rem_euclid(360.0) / lon_step.abs() - 0.5;
                ([if wraps { along.rem_euclid(cols) } else { along }, (lat - first_lat) / lat_step], wraps)
            }
            Shape::Lambert { cone, up_lon, reach, pole } => {
                let (out, around) = (shrink(lat).powf(cone), (cone * turn(lon - up_lon)).to_radians());
                ([pole[0] + reach[0] * out * around.sin(), pole[1] - reach[1] * out * around.cos()], false)
            }
        };
        let is_inside = (wraps || (-0.5..cols - 0.5).contains(&col)) && (-0.5..rows - 0.5).contains(&row);
        is_inside.then_some([col, row])
    }

    /// The place at a column and row, which needn't be whole.
    pub fn at(&self, col: f64, row: f64) -> Point {
        match self.shape {
            Shape::LatLon { lat, lon, lat_step, lon_step, .. } => Point::from_lat_lon(lat + row * lat_step, turn(lon + col * lon_step)),
            Shape::Lambert { cone, up_lon, reach, pole } => {
                let (across, down) = ((col - pole[0]) / reach[0], (pole[1] - row) / reach[1]);
                let lat = 90.0 - 2.0 * across.hypot(down).powf(1.0 / cone).atan().to_degrees();
                Point::from_lat_lon(lat, turn(up_lon + across.atan2(down).to_degrees() / cone))
            }
        }
    }

    /// A cell's latitude, in radians.
    pub fn latitude(&self, col: usize, row: usize) -> f64 {
        match self.shape {
            Shape::LatLon { lat, lat_step, .. } => (lat + row as f64 * lat_step).to_radians(),
            Shape::Lambert { cone, .. } => std::f64::consts::FRAC_PI_2 - 2.0 * self.out(col, row).powf(1.0 / cone).atan(),
        }
    }

    /// How far a cell on a cone is from the pole, where the equator is at 1.
    fn out(&self, col: usize, row: usize) -> f64 {
        let Shape::Lambert { reach, pole, .. } = self.shape else { return 0.0 };
        ((col as f64 - pole[0]) / reach[0]).hypot((pole[1] - row as f64) / reach[1])
    }

    /// How far it is on the ground from a cell to the next along its row, and to the next along its column, in metres. Less than
    /// nought where columns run west, or rows south.
    pub fn cell_m(&self, col: usize, row: usize) -> [f64; 2] {
        // Of one radian of longitude.
        let across = EARTH_M * self.latitude(col, row).cos();
        match self.shape {
            Shape::LatLon { lat_step, lon_step, .. } => [across * lon_step.to_radians(), EARTH_M * lat_step.to_radians()],
            Shape::Lambert { cone, reach, .. } => reach.map(|reach| across / (cone * self.out(col, row) * reach)),
        }
    }

    /// The last column meets the first.
    pub fn wraps(&self) -> bool {
        matches!(self.shape, Shape::LatLon { wraps: true, .. })
    }

    /// The index of the cell a place lies in.
    pub fn cell(&self, at: Point) -> Option<usize> {
        let [col, row] = self.place(at)?.map(|n| n.round() as usize);
        Some(row * self.cols + col % self.cols)
    }

    /// How far clockwise of true north the grid's columns run in one of its cells, in degrees. Adding it to a
    /// bearing measured from the grid's "north" gives a true one.
    pub fn lean(&self, col: usize, row: usize) -> f64 {
        match self.shape {
            Shape::LatLon { .. } => 0.0,
            Shape::Lambert { reach, pole, .. } => {
                // The angle at the pole, which the cone's lines of longitude all meet at.
                let (across, down) = ((col as f64 - pole[0]) / reach[0], (pole[1] - row as f64) / reach[1]);
                across.atan2(down).to_degrees()
            }
        }
    }
}

/// An angle as one from -180 up to 180 degrees.
fn turn(degrees: f64) -> f64 {
    (degrees + 180.0).rem_euclid(360.0) - 180.0
}

/// The tangent of the angle halfway to the pole: 1 at the equator and nought at the pole.
fn shrink(lat: f64) -> f64 {
    (45.0 - lat / 2.0).to_radians().tan()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hrrr() -> Grid {
        Grid::lambert(1799, 1059, [21.138123, 237.280472], [3000.0; 2], 262.5, [38.5; 2], 6_371_229.0).unwrap()
    }

    /// Checked against eccodes' latitudes and longitudes for the same cells.
    #[test]
    fn the_hrrrs_cells_are_where_eccodes_puts_them() {
        let known = [
            ([0, 0], [21.138123, -122.719528]),
            ([1798, 0], [21.140547, -72.289718]),
            ([0, 1058], [47.838623, -134.095480]),
            ([1798, 1058], [47.842195, -60.917193]),
            ([899, 529], [38.497247, -97.505977]),
        ];
        for ([col, row], [lat, lon]) in known {
            let [x, y] = hrrr().place(Point::from_lat_lon(lat, lon)).unwrap_or_else(|| panic!("{col},{row} is on the grid"));
            assert!((x - col as f64).abs() < 0.01 && (y - row as f64).abs() < 0.01, "{col},{row} came out as {x},{y}");
        }
        assert_eq!(hrrr().cell(Point::from_lat_lon(61.2, -150.0)), None, "Alaska");
        assert_eq!(hrrr().cell(Point::from_lat_lon(-30.0, -97.5)), None, "south of the equator");
    }

    /// The same check for a cone that touches the earth at 25 degrees, with another radius.
    #[test]
    fn the_national_blends_cells_are_where_eccodes_puts_them() {
        let grid = Grid::lambert(2345, 1597, [19.229, 233.7234], [2539.703; 2], 265.0, [25.0; 2], 6_371_200.0).unwrap();
        for ([col, row], [lat, lon]) in [
            ([0, 0], [19.229, -126.2766]),
            ([2344, 0], [20.331746, -69.208228]),
            ([0, 1596], [53.050563, -138.373268]),
            ([2344, 1596], [54.372791, -59.042190]),
            ([1200, 800], [40.673967, -97.547110]),
        ] {
            let [x, y] = grid.place(Point::from_lat_lon(lat, lon)).unwrap_or_else(|| panic!("{col},{row} is on the grid"));
            assert!((x - col as f64).abs() < 0.01 && (y - row as f64).abs() < 0.01, "{col},{row} came out as {x},{y}");
        }
    }

    #[test]
    fn a_world_of_cells_has_no_seam_whichever_way_it_runs() {
        // GFS starts at Greenwich, and ECMWF at the date line.
        for (from, to) in [([90.0, 0.0], [-90.0, 359.75]), ([90.0, 180.0], [-90.0, 179.75])] {
            let grid = Grid::lat_lon(1440, 721, from, to, false).unwrap();
            assert!(matches!(grid.shape, Shape::LatLon { wraps: true, .. }));
            for tenths in -1800..1800 {
                let lon = tenths as f64 / 10.0;
                let cell = grid.cell(Point::from_lat_lon(40.0, lon)).unwrap_or_else(|| panic!("{lon} is on the grid"));
                let (row, col) = (cell / 1440, cell % 1440);
                let away = turn(from[1] + col as f64 * 0.25 - lon).abs();
                assert!(row == 200 && away <= 0.1251, "{lon} is {away} from its cell");
            }
        }
    }

    /// GFS's own rows are where a polynomial of as many degrees crosses nought. See `grib.rs` for why even steps will do.
    #[test]
    fn a_gaussian_grids_rows_are_nearly_even() {
        const ROWS: usize = 1536;
        // Newton's way to the polynomial's crossings.
        let latitude = |row: usize| {
            let mut x = (std::f64::consts::PI * (row as f64 + 0.75) / (ROWS as f64 + 0.5)).cos();
            for _ in 0..5 {
                let (mut last, mut now) = (1.0, x);
                for n in 2..=ROWS {
                    let n = n as f64;
                    (last, now) = (now, ((2.0 * n - 1.0) * x * now - (n - 1.0) * last) / n);
                }
                x -= now * (x * x - 1.0) / (ROWS as f64 * (x * now - last));
            }
            x.asin().to_degrees()
        };
        assert!((latitude(0) - 89.910324).abs() < 1e-6 && (latitude(767) - 0.058575).abs() < 1e-6, "as eccodes has them");
        let grid = Grid::lat_lon(3072, ROWS, [89.910324, 0.0], [-89.910324, 359.882813], false).unwrap();
        for row in (0..ROWS).step_by(5) {
            let [col, at] = grid.place(Point::from_lat_lon(latitude(row), -90.0)).unwrap();
            assert!((at - row as f64).abs() < 0.02 && (col - 2304.0).abs() < 0.02, "row {row} came out as {at}, and column 2304 as {col}");
        }
        assert_eq!(grid.cell(Point::from_lat_lon(0.05, -0.01)), Some(767 * 3072), "back round to the first column");
    }

    #[test]
    fn a_part_of_the_world_ends_at_its_edges() {
        let grid = Grid::lat_lon(100, 50, [50.0, 230.0], [25.5, 279.5], false).unwrap();
        assert!(matches!(grid.shape, Shape::LatLon { wraps: false, .. }));
        assert_eq!(grid.cell(Point::from_lat_lon(50.0, -130.0)), Some(0));
        assert_eq!(grid.cell(Point::from_lat_lon(50.0, -130.2)), Some(0), "the first cell reaches half a step out");
        assert_eq!(grid.cell(Point::from_lat_lon(50.0, -130.3)), None);
        assert_eq!(grid.cell(Point::from_lat_lon(25.5, -80.5)), Some(4999));
        assert_eq!(grid.cell(Point::from_lat_lon(25.5, -80.0)), None);
    }

    #[test]
    fn a_cell_and_its_place_lead_to_each_other() {
        let world = Grid::lat_lon(1440, 721, [90.0, 180.0], [-90.0, 179.75], false).unwrap();
        for grid in [hrrr(), world] {
            for (col, row) in [(3.0, 5.0), (700.25, 300.5), (1400.0, 700.0)] {
                let [x, y] = grid.place(grid.at(col, row)).unwrap();
                assert!((x - col).abs() < 1e-6 && (y - row).abs() < 1e-6, "{col},{row} came back as {x},{y}");
            }
        }
    }

    #[test]
    fn grids_that_make_no_sense_are_refused() {
        assert!(Grid::lat_lon(10, 10, [95.0, 0.0], [20.0, 9.0], false).is_err());
        assert!(Grid::lat_lon(10, 10, [20.0, 0.0], [20.0, 9.0], false).is_err());
        assert!(Grid::lambert(10, 10, [21.0, 237.0], [0.0, 3000.0], 262.5, [38.5; 2], 6_371_229.0).is_err());
        assert!(Grid::lambert(10, 10, [21.0, 237.0], [3000.0; 2], 262.5, [0.0; 2], 6_371_229.0).is_err());
    }

    /// Measured on the globe, from one cell to the next.
    #[test]
    fn cells_are_as_large_as_the_ground_they_cover() {
        let world = Grid::lat_lon(1440, 721, [90.0, 180.0], [-90.0, 179.75], false).unwrap();
        for grid in [hrrr(), world] {
            for (col, row) in [(1, 90), (700, 300), (1200, 529), (1400, 620)] {
                let at = |col: usize, row: usize| grid.at(col as f64, row as f64);
                let [across, up] = [at(col + 1, row), at(col, row + 1)].map(|next| crate::geo::distance_bearing(at(col, row), next).0);
                let [wide, tall] = grid.cell_m(col, row);
                assert!(
                    (wide / across - 1.0).abs() < 2e-3 && (tall.abs() / up - 1.0).abs() < 2e-3,
                    "{col},{row}: {wide} by {tall} rather than {across} by {up}"
                );
                assert_eq!(tall > 0.0, at(col, row + 1).lat() > at(col, row).lat());
                assert!((grid.latitude(col, row).to_degrees() - at(col, row).lat()).abs() < 1e-6);
            }
        }
    }

    /// The way from one cell to the one above it, worked out on the globe.
    #[test]
    fn the_grids_columns_lean_as_its_cells_do() {
        let grid = hrrr();
        for (col, row) in [(0, 0), (1798, 1058), (899, 529), (1500, 200)] {
            let (here, above) = (grid.at(col as f64, row as f64), grid.at(col as f64, row as f64 + 0.01));
            let bearing = crate::geo::distance_bearing(here, above).1;
            assert!(turn(bearing - grid.lean(col, row)).abs() < 0.05, "{col},{row} leans {} rather than {bearing}", grid.lean(col, row));
        }
        assert!(grid.lean(0, 500) < -15.0 && grid.lean(1798, 500) > 10.0, "the east leans clockwise");
    }
}
