//! How fast the air turns on the spot, worked out from its wind for models that don't give it: relative vorticity, which leaves
//! out the turning of the earth itself. Against the clock is more than nought in both halves of the world.

use super::grid::Grid;

/// A turn's rate is kept in hundred-thousandths a second.
const PER_SECOND: f64 = 1e5;
/// How fast the earth turns, in radians a second.
const EARTH_TURNS: f64 = 7.292_115e-5;
const EARTH_M: f64 = 6_371_229.0;

/// From the wind along the grid's rows and up its columns, in m/s: how much the one changes across the other, between the cells
/// on either side.
pub fn of(grid: &Grid, east: &[f32], north: &[f32]) -> Vec<f32> {
    let (cols, rows, wraps) = (grid.cols, grid.rows, grid.wraps());
    let cells: Vec<[f32; 2]> = (0..grid.len()).map(|i| grid.cell_m(i % cols, i / cols).map(|m| m as f32)).collect();
    // The wind along a cell's side times how long that is, so that cells growing wider make no spin of their own.
    let along = |col: usize, row: usize| cells[row * cols + col][0] as f64 * east[row * cols + col] as f64;
    let up = |col: usize, row: usize| cells[row * cols + col][1] as f64 * north[row * cols + col] as f64;
    let spin = |i: usize| {
        let (col, row) = (i % cols, i / cols);
        if grid.latitude(col, row).abs().to_degrees() > 89.999 {
            return at_pole(grid, east, row);
        }
        // At the grid's edge there's a cell on one side only.
        let (left, right, columns) = if wraps {
            ((col + cols - 1) % cols, (col + 1) % cols, 2)
        } else {
            (col.saturating_sub(1), (col + 1).min(cols - 1), (col + 1).min(cols - 1) - col.saturating_sub(1))
        };
        let (before, after) = (row.saturating_sub(1), (row + 1).min(rows - 1));
        let turning = (up(right, row) - up(left, row)) / columns as f64 - (along(col, after) - along(col, before)) / (after - before) as f64;
        turning / (cells[i][0] as f64 * cells[i][1] as f64) * PER_SECOND
    };
    (0..grid.len()).map(|i| spin(i) as f32).collect()
}

/// All of a pole's row is one place. Its spin is how fast the wind goes round it in the next row, over the ground inside that.
fn at_pole(grid: &Grid, east: &[f32], row: usize) -> f64 {
    if !grid.wraps() {
        return f64::NAN;
    }
    let beside = if row == 0 { 1 } else { row - 1 };
    let round = east[beside * grid.cols..][..grid.cols].iter().map(|u| *u as f64).sum::<f64>() / grid.cols as f64;
    let (lat, way) = (grid.latitude(0, beside), grid.latitude(0, row).signum());
    way * round * lat.cos() / (EARTH_M * (1.0 - lat.abs().sin())) * PER_SECOND
}

/// Takes the earth's own turning out of absolute vorticity, given for each second.
pub fn without_the_earths(grid: &Grid, mut absolute: Vec<f32>) -> Vec<f32> {
    for (i, spin) in absolute.iter_mut().enumerate() {
        let earth = 2.0 * EARTH_TURNS * grid.latitude(i % grid.cols, i / grid.cols).sin();
        *spin = ((*spin as f64 - earth) * PER_SECOND) as f32;
    }
    absolute
}

/// In cells of a few kilometres every shower has spin of its own, in specks that hide what steers the weather. Those are averaged
/// over about as much ground as one of the coarser models' cells covers. The rest stay as they are.
pub fn averaged(grid: &Grid, values: Vec<f32>) -> Vec<f32> {
    const FINE_KM: f64 = 5.0;
    const OVER_KM: f64 = 27.0;
    let km = grid.cell_m(grid.cols / 2, grid.rows / 2)[1].abs() / 1000.0;
    if km > FINE_KM {
        return values;
    }
    let half = (OVER_KM / km / 2.0) as usize;
    let mut sums: Vec<[f32; 2]> = values.iter().map(|value| if value.is_nan() { [0.0; 2] } else { [*value, 1.0] }).collect();
    let mut line = Vec::new();
    // Along each row, then down each column.
    for (lines, count, step, next) in [(grid.rows, grid.cols, 1, grid.cols), (grid.cols, grid.rows, grid.cols, 1)] {
        for first in (0..lines).map(|i| i * next) {
            line.clear();
            line.extend((0..count).map(|i| sums[first + i * step]));
            for i in 0..count {
                let near = &line[i.saturating_sub(half)..(i + half + 1).min(count)];
                sums[first + i * step] = near.iter().fold([0.0; 2], |sum, one| [sum[0] + one[0], sum[1] + one[1]]);
            }
        }
    }
    // What had no value still has none.
    values.iter().zip(sums).map(|(value, [sum, count])| if value.is_nan() { f32::NAN } else { sum / count }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geo::{Point, distance_bearing};

    fn hrrr() -> Grid {
        Grid::lambert(1799, 1059, [21.138123, 237.280472], [3000.0; 2], 262.5, [38.5; 2], 6_371_229.0).unwrap()
    }

    fn world() -> Grid {
        Grid::lat_lon(720, 361, [90.0, 180.0], [-90.0, 179.5], false).unwrap()
    }

    /// Air that goes round a place as a wheel does, turning `rate` times a hundred-thousandth of a radian a second. On a globe that's
    /// a wind of `rate * R * sin(d / R)` at a distance `d`, whose spin is `2 * rate * cos(d / R)` everywhere.
    fn wheel(grid: &Grid, middle: Point, rate: f64) -> (Vec<f32>, Vec<f32>) {
        let wind = |i: usize| {
            let (col, row) = (i % grid.cols, i / grid.cols);
            let at = grid.at(col as f64, row as f64);
            let (away, toward) = distance_bearing(at, middle);
            let speed = rate * 1e-5 * EARTH_M * (away / EARTH_M).sin();
            // With the middle on its left, along the grid's own rows and columns.
            let heading = (toward + 90.0 - grid.lean(col, row)).to_radians();
            [(speed * heading.sin()) as f32, (speed * heading.cos()) as f32]
        };
        (0..grid.len()).map(wind).map(|[u, v]| (u, v)).unzip()
    }

    fn check(grid: &Grid, middle: Point, places: &[(f64, f64)]) {
        let (east, north) = wheel(grid, middle, 5.0);
        let spin = of(grid, &east, &north);
        for (lat, lon) in places {
            let at = Point::from_lat_lon(*lat, *lon);
            let cell = grid.cell(at).unwrap();
            let there = grid.at((cell % grid.cols) as f64, (cell / grid.cols) as f64);
            let wanted = 10.0 * (distance_bearing(there, middle).0 / EARTH_M).cos();
            assert!((spin[cell] as f64 - wanted).abs() < 0.03, "{lat},{lon}: {} rather than {wanted}", spin[cell]);
        }
    }

    #[test]
    fn a_wheel_of_air_has_twice_its_rate_of_spin_all_over_a_cone() {
        let grid = hrrr();
        // In the middle, where the cells are largest and smallest, and at the edges and corners.
        check(&grid, Point::from_lat_lon(39.0, -96.0), &[(39.0, -96.0), (47.0, -122.0), (25.0, -80.0), (44.0, -70.0), (21.14, -122.71), (47.84, -60.93)]);
    }

    #[test]
    fn a_wheel_of_air_has_the_same_spin_across_the_date_line_and_near_the_poles() {
        let places = [(40.0, -179.9), (40.0, 179.6), (40.0, 0.0), (0.0, 100.0), (-60.0, 20.0), (84.0, 10.0), (-84.0, -170.0)];
        check(&world(), Point::from_lat_lon(35.0, 179.0), &places);
        // Rows from south to north, and columns westward.
        let turned = Grid::lat_lon(720, 361, [-90.0, 179.5], [90.0, 180.0], true).unwrap();
        check(&turned, Point::from_lat_lon(35.0, 179.0), &places);
    }

    #[test]
    fn a_pole_has_one_spin_which_is_the_airs_around_it() {
        let grid = world();
        // The whole of the air going round with the earth, half as fast again: against the clock seen from over the north pole.
        let rate = 0.5 * EARTH_TURNS;
        let east: Vec<f32> = (0..grid.len()).map(|i| (rate * EARTH_M * grid.latitude(i % 720, i / 720).cos()) as f32).collect();
        let spin = of(&grid, &east, &vec![0.0; grid.len()]);
        for (row, wanted) in [(0, 2.0), (1, 2.0), (120, 1.0), (180, 0.0), (359, -2.0), (360, -2.0)] {
            let wanted = wanted * rate * PER_SECOND;
            assert!(spin[row * 720..][..720].iter().all(|spin| (*spin as f64 - wanted).abs() < 0.02), "row {row}: {} rather than {wanted}", spin[row * 720]);
        }
        let part = Grid::lat_lon(10, 10, [90.0, 0.0], [81.0, 9.0], false).unwrap();
        assert!(of(&part, &[1.0; 100], &[0.0; 100])[0].is_nan(), "part of a row says nothing of the pole");
    }

    #[test]
    fn the_earths_own_turning_is_taken_out() {
        let grid = Grid::lat_lon(2, 3, [30.0, 0.0], [-30.0, 1.0], false).unwrap();
        let left = without_the_earths(&grid, vec![7.292_115e-5, 9.292_115e-5, 0.0, 1e-5, -7.292_115e-5, f32::NAN]);
        let wanted = [0.0, 2.0, 0.0, 1.0, 0.0];
        assert!(left.iter().zip(wanted).all(|(a, b)| (a - b).abs() < 1e-3) && left[5].is_nan(), "{left:?}");
    }

    #[test]
    fn specks_in_small_cells_are_averaged_and_larger_cells_are_left_alone() {
        let grid = hrrr();
        let mut values = vec![2.0; grid.len()];
        values[500 * 1799 + 900] = 83.0;
        values[100 * 1799 + 100] = f32::NAN;
        let smooth = averaged(&grid, values.clone());
        // One cell in nine by nine.
        assert!(
            (smooth[500 * 1799 + 900] - 3.0).abs() < 1e-3 && (smooth[504 * 1799 + 896] - 3.0).abs() < 1e-3 && (smooth[505 * 1799 + 900] - 2.0).abs() < 1e-3
        );
        assert!((smooth[0] - 2.0).abs() < 1e-5 && smooth[100 * 1799 + 100].is_nan() && (smooth[100 * 1799 + 101] - 2.0).abs() < 1e-5);
        let coarse = world();
        let values: Vec<f32> = (0..coarse.len()).map(|i| i as f32).collect();
        assert_eq!(averaged(&coarse, values.clone()), values);
    }
}
