//! The smoothed copy of a picture that its lines, highs and lows are found in.

use super::{MISSING, REACH_KM};
use crate::forecast::grid::Grid;
use crate::geo::distance_bearing;

/// Where that would fill in a storm's centre by this much, in hPa, it gives way to a lighter one, and entirely by the second.
const LOST: [f32; 2] = [2.0, 5.0];
const LIGHT_KM: f64 = 8.0;
/// Specks can be as deep, but then those around them are too. A storm's centre is this many times as deep as is usual for so
/// many kilometres around.
const UNUSUAL: f32 = 4.0;
const AROUND_KM: f64 = 150.0;

/// Values at every so many of the grid's columns and rows, without a rough model's specks but with its storms.
pub fn without_specks(grid: &Grid, raw: &[f32], every: usize) -> Vec<f32> {
    let light = smoothed(grid, raw, 1, LIGHT_KM, every);
    let mut smooth = smoothed(grid, raw, 1, REACH_KM, every);
    let rough: Vec<f32> = smooth.iter().zip(&light).map(|(a, b)| if *a >= 0.0 && *b >= 0.0 { (a - b).abs() } else { MISSING }).collect();
    let usual = smoothed(grid, &rough, every, AROUND_KM, 1);
    for ((smooth, light), usual) in smooth.iter_mut().zip(light).zip(usual).filter(|((a, b), _)| **a >= 0.0 && *b >= 0.0) {
        let lost = ((*smooth - light - UNUSUAL * usual - LOST[0]) / (LOST[1] - LOST[0])).clamp(0.0, 1.0);
        *smooth += (light - *smooth) * lost * lost * (3.0 - 2.0 * lost);
    }
    smooth
}

/// Values blurred by a bell curve so many kilometres wide, at every so many of their columns and rows. They're at every `step`
/// of the grid's own. Cells without a value are left out of it.
fn smoothed(grid: &Grid, values: &[f32], step: usize, km: f64, every: usize) -> Vec<f32> {
    /// Near the poles a grid's columns run together.
    const MOST_CELLS: f64 = 60.0;
    let bell = |cells: f64| -> Vec<f32> {
        let cells = cells.min(MOST_CELLS);
        let half = (cells * 2.5).ceil() as i32;
        (-half..=half).map(|i| (-0.5 * (i as f64 / cells).powi(2)).exp() as f32).collect()
    };
    let [from_cols, from_rows] = [grid.cols, grid.rows].map(|n| (n - 1) / step + 1);
    let [cols, rows] = [from_cols, from_rows].map(|n| (n - 1) / every + 1);
    let cells = |km: f64, row: f64, next: [f64; 2]| {
        let middle = grid.cols as f64 / 2.0;
        km / (distance_bearing(grid.at(middle, row), grid.at(middle + next[0], row + next[1])).0 / 1000.0).max(0.01)
    };
    // Along each row, then down each column. Each holds a sum and what it weighs.
    let mut across = vec![[0.0f32; 2]; from_rows * cols];
    in_parts(&mut across, cols, |from, part| {
        let mut padded: Vec<[f32; 2]> = Vec::new();
        for (row, sums) in part.chunks_exact_mut(cols).enumerate().map(|(i, sums)| (from + i, sums)) {
            let bell = bell(cells(km, (row * step) as f64, [step as f64, 0.0]));
            let half = bell.len() / 2;
            let values = &values[row * from_cols..][..from_cols];
            // The row with what's past its ends: its other end round the world, or nothing.
            padded.clear();
            padded.extend((0..from_cols + 2 * half).map(|i| {
                let col = i as isize - half as isize;
                let col = if grid.wraps() { col.rem_euclid(from_cols as isize) } else { col };
                let value = usize::try_from(col).ok().and_then(|col| values.get(col)).filter(|value| **value >= 0.0);
                value.map_or([0.0; 2], |value| [*value, 1.0])
            }));
            for (i, sum) in sums.iter_mut().enumerate() {
                for (value, weight) in padded[i * every..].iter().zip(&bell) {
                    *sum = [sum[0] + value[0] * weight, sum[1] + value[1] * weight];
                }
            }
        }
    });
    let bell = bell(cells(km, (grid.rows / 2) as f64, [0.0, step as f64]));
    let half = bell.len() / 2;
    let mut all = vec![MISSING; rows * cols];
    in_parts(&mut all, cols, |from, part| {
        let mut sums = vec![[0.0f32; 2]; cols];
        for (row, smooth) in part.chunks_exact_mut(cols).enumerate().map(|(i, smooth)| ((from + i) * every, smooth)) {
            sums.fill([0.0; 2]);
            for (i, weight) in bell.iter().enumerate() {
                let Some(from) = (row + i).checked_sub(half).filter(|row| *row < from_rows) else { continue };
                for (sum, more) in sums.iter_mut().zip(&across[from * cols..][..cols]) {
                    *sum = [sum[0] + more[0] * weight, sum[1] + more[1] * weight];
                }
            }
            for (smooth, [sum, weight]) in smooth.iter_mut().zip(&sums).filter(|(_, sum)| sum[1] > 0.0) {
                *smooth = sum / weight;
            }
        }
    });
    all
}

/// Works on a grid's rows a few at a time, side by side. Each part is told its first row.
pub fn in_parts<T: Send>(rows: &mut [T], cols: usize, work: impl Fn(usize, &mut [T]) + Sync) {
    /// Enough to be quick, and few enough to leave the map its own.
    const PARTS: usize = 4;
    let each = (rows.len() / cols).div_ceil(PARTS).max(1);
    std::thread::scope(|scope| {
        for (i, part) in rows.chunks_mut(each * cols).enumerate() {
            let work = &work;
            scope.spawn(move || work(i * each, part));
        }
    });
}
