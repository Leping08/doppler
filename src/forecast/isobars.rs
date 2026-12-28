//! What goes over a pressure map: the pressure its lines follow, where to write their values, and the highs and lows. It does
//! the same for anything else with lines over it. The thread that fetched the picture works it all out once, so moving the map
//! only looks it up.
//!
//! Over mountains a model's guess at sea-level pressure is full of specks a few cells wide. The lines, highs and lows
//! are found in a smoothed copy without them. Colours, and the value under the pointer, are still the model's own.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

use super::grid::Grid;
use crate::geo::{Point, distance_bearing};

/// How far the smoothing reaches, in kilometres: one standard deviation.
const REACH_KM: f64 = 40.0;
/// Where that would fill in a storm's centre by this much, in hPa, it gives way to a lighter one, and entirely by the second.
const LOST: [f32; 2] = [2.0, 5.0];
const LIGHT_KM: f64 = 8.0;
/// Specks can be as deep, but then those around them are too. A storm's centre is this many times as deep as is usual for so
/// many kilometres around.
const UNUSUAL: f32 = 4.0;
const AROUND_KM: f64 = 150.0;
/// How far apart the smoothed copy's cells may be, in kilometres. A model of the whole world has broader weather, and holding
/// all of it finely would leave room for fewer hours.
const APART_KM: f64 = 10.0;
const WORLD_APART_KM: f64 = 25.0;
/// Highs and lows that stand out by less than this from what's around them aren't worth a mark, in hPa.
const LEAST_DEPTH: f32 = 1.0;
/// Values are written once in every square of a lattice, for each line that crosses it. The world is this many squares across,
/// as a power of two, at the least and at the most.
const LATTICE: [u32; 2] = [4, 9];

/// Where there's nothing to follow, in the smoothed copy.
pub const MISSING: f32 = -1.0;

/// How far apart lines are: those always there, then those that come between them as the map comes closer. Each goes into the
/// one before a whole number of times.
pub type Steps = [i32; 3];
/// In hPa.
pub const PRESSURE: Steps = [4, 2, 1];
/// In decametres. Near sea level the pressure falls by 1 hPa in about 8 metres, so every other figure here suits both.
pub const HEIGHT: Steps = [6, 3, 1];

#[derive(Debug)]
pub struct Isobars {
    pub cols: usize,
    pub rows: usize,
    /// The smoothed copy has every so many of the picture's columns and rows, from the first.
    pub every: usize,
    /// In the lines' units, or [`MISSING`].
    pub smooth: Vec<f32>,
    pub steps: Steps,
    /// By square.
    labels: Vec<Written>,
    pub centers: Vec<Center>,
}

/// A square of a lattice: which lattice, its row and its column, so that they sort in that order.
fn square([lattice, row, col]: [u32; 3]) -> u32 {
    lattice << 24 | row << 12 | col
}

/// A label as it's kept, since a fine grid of the world has hundreds of thousands.
#[derive(Clone, Copy, Debug)]
struct Written {
    square: u32,
    value: i16,
    at: [f32; 2],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Label {
    pub at: Point,
    pub value: i32,
}

/// A high or a low.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Center {
    pub at: Point,
    pub is_high: bool,
    /// The model's own value there.
    pub value: f32,
    /// How far it stands out from the way to a stronger one.
    pub depth: f32,
    /// How far off that one is, across the world as 1.
    pub reach: f64,
}

/// How strongly the lines at the second of their [`Steps`] and at the third show. Those at the first always do.
pub fn finer(zoom: f64) -> [f32; 2] {
    [13.9, 15.7].map(|from| ((zoom - from) / 0.5).clamp(0.0, 1.0) as f32)
}

impl Isobars {
    /// From a value for each cell, or [`MISSING`].
    pub fn find(grid: &Grid, raw: &[f32], steps: Steps) -> Self {
        let middle = grid.rows / 2;
        let row_km = distance_bearing(grid.at(grid.cols as f64 / 2.0, middle as f64), grid.at(grid.cols as f64 / 2.0, middle as f64 + 1.0)).0 / 1000.0;
        let apart = if grid.wraps() { WORLD_APART_KM } else { APART_KM };
        let mut every = ((apart / row_km) as usize).max(1);
        if grid.wraps() && !grid.cols.is_multiple_of(every) {
            every = 1;
        }
        let [cols, rows] = [grid.cols, grid.rows].map(|n| (n - 1) / every + 1);
        let light = smoothed(grid, raw, 1, LIGHT_KM, every);
        let mut smooth = smoothed(grid, raw, 1, REACH_KM, every);
        let rough: Vec<f32> = smooth.iter().zip(&light).map(|(a, b)| if *a >= 0.0 && *b >= 0.0 { (a - b).abs() } else { MISSING }).collect();
        let usual = smoothed(grid, &rough, every, AROUND_KM, 1);
        for ((smooth, light), usual) in smooth.iter_mut().zip(light).zip(usual).filter(|((a, b), _)| **a >= 0.0 && *b >= 0.0) {
            let lost = ((*smooth - light - UNUSUAL * usual - LOST[0]) / (LOST[1] - LOST[0])).clamp(0.0, 1.0);
            *smooth += (light - *smooth) * lost * lost * (3.0 - 2.0 * lost);
        }
        let mut found = Self { cols, rows, every, smooth, steps, labels: Vec::new(), centers: Vec::new() };
        (found.labels, found.centers) = std::thread::scope(|scope| {
            let centers = [false, true].map(|is_high| {
                scope.spawn({
                    let found = &found;
                    move || found.stand_outs(grid, raw, row_km, is_high)
                })
            });
            let labels = found.label(grid);
            (labels, centers.into_iter().flat_map(|centers| centers.join().expect("find the highs and lows")).collect())
        });
        found.centers.sort_by(|a, b| b.depth.total_cmp(&a.depth));
        found
    }

    pub fn bytes(&self) -> usize {
        size_of_val(&self.smooth[..]) + size_of_val(&self.labels[..]) + size_of_val(&self.centers[..])
    }

    /// Where to write the lines' values in a view: about one to a line in every square `apart` points across. The same spots
    /// come back wherever the map is moved. `corners` are its top left and bottom right.
    pub fn labels(&self, scale: f64, apart: f64, corners: [Point; 2]) -> impl Iterator<Item = Label> {
        let lattice = ((scale / apart).log2().floor() as i64).clamp(LATTICE[0] as i64, LATTICE[1] as i64) as u32;
        let across = lattice.exp2();
        let along = move |along: f64| ((along.clamp(0.0, 1.0) * across) as u32).min(across as u32 - 1);
        let columns = [along(corners[0].x), along(corners[1].x)];
        (along(corners[0].y)..=along(corners[1].y)).flat_map(move |row| {
            let [first, last] = columns.map(|col| square([lattice, row, col]));
            let start = self.labels.partition_point(|label| label.square < first);
            let row = self.labels[start..].iter().take_while(move |label| label.square <= last);
            row.map(|label| Label { at: Point { x: label.at[0] as f64, y: label.at[1] as f64 }, value: label.value as i32 })
        })
    }

    fn label(&self, grid: &Grid) -> Vec<Written> {
        /// Of the places a line crosses a square, the one nearest its middle.
        fn keep(best: &mut HashMap<(u32, i16), (f32, [f32; 2]), Mixed>, lattice: u32, value: i16, at: [f32; 2]) {
            let [x, y] = at.map(|along| along * (1u32 << lattice) as f32);
            let off = (x.fract() - 0.5).hypot(y.fract() - 0.5);
            let held = best.entry((square([lattice, y as u32, x as u32]), value)).or_insert((f32::MAX, at));
            if off < held.0 {
                *held = (off, at);
            }
        }
        let mut best = HashMap::default();
        let wide = if grid.wraps() { self.cols } else { self.cols - 1 };
        for row in 0..self.rows - 1 {
            for col in 0..wide {
                // Round the square, so that each side is between two that are next to each other.
                let corners = [(0, 0), (1, 0), (1, 1), (0, 1)].map(|(x, y)| self.smooth[(row + y) * self.cols + (col + x) % self.cols]);
                let (least, most) = corners.iter().fold((f32::MAX, f32::MIN), |(lo, hi), v| (lo.min(*v), hi.max(*v)));
                if least < 0.0 {
                    continue;
                }
                for value in least.ceil() as i32..=most.floor() as i32 {
                    let level = value as f32;
                    let crossing = |side: usize| {
                        let (a, b) = (corners[side], corners[(side + 1) % 4]);
                        ((a < level) != (b < level)).then(|| {
                            let t = ((level - a) / (b - a)) as f64;
                            [[t, 0.0], [1.0, t], [1.0 - t, 1.0], [0.0, 1.0 - t]][side]
                        })
                    };
                    let mut crossings = (0..4).filter_map(crossing);
                    let (Some(a), Some(b)) = (crossings.next(), crossings.next()) else { continue };
                    let every = self.every as f64;
                    let at = grid.at((col as f64 + (a[0] + b[0]) / 2.0) * every, (row as f64 + (a[1] + b[1]) / 2.0) * every);
                    let at = [at.x as f32, at.y as f32];
                    if at.iter().all(|along| (0.0..1.0).contains(along)) {
                        keep(&mut best, LATTICE[1], value as i16, at);
                    }
                }
            }
        }
        let kept = |best: HashMap<(u32, i16), (f32, [f32; 2]), Mixed>| best.into_iter().map(|((square, value), (_, at))| Written { square, value, at });
        let mut labels: Vec<Written> = kept(best).collect();
        // Each coarser lattice takes its pick from the one before.
        let mut finer = 0..labels.len();
        for lattice in (LATTICE[0]..LATTICE[1]).rev() {
            let mut best = HashMap::default();
            // From far out the lines between aren't there.
            let step = self.steps[if lattice < 6 {
                0
            } else if lattice < 8 {
                1
            } else {
                2
            }];
            for label in labels[finer.clone()].iter().filter(|label| label.value as i32 % step == 0) {
                keep(&mut best, lattice, label.value, label.at);
            }
            let from = labels.len();
            labels.extend(kept(best));
            finer = from..labels.len();
        }
        // The rounder values first, since they get the room.
        let first_step = |value: i16| self.steps.iter().position(|step| value as i32 % step == 0);
        labels.sort_unstable_by_key(|label| (label.square, first_step(label.value), label.value));
        labels
    }

    /// The tops of the smoothed copy, or the bottoms. Every cell belongs to the top its steepest way up leads to. Then,
    /// from the highest pass between two tops down, the lower one joins the higher: how far down that pass is says how much
    /// it stands out.
    fn stand_outs(&self, grid: &Grid, raw: &[f32], row_km: f64, is_high: bool) -> Vec<Center> {
        const NONE: u32 = u32::MAX;
        let sign = if is_high { 1.0 } else { -1.0 };
        let (cols, rows) = (self.cols, self.rows);
        let height = |i: usize| sign * self.smooth[i];
        let is_known = |i: usize| self.smooth[i] >= 0.0;
        // Of two just as high the first is taken for the higher, so that level ground leads somewhere too.
        let is_higher = |a: usize, b: usize| height(a) > height(b) || height(a) == height(b) && a < b;
        let beside = |i: usize, (down, across): (isize, isize)| {
            let row = (i / cols).checked_add_signed(down).filter(|row| *row < rows)?;
            let col = match (i % cols).checked_add_signed(across) {
                Some(col) if col < cols => col,
                _ if grid.wraps() => (i % cols + cols).wrapping_add_signed(across) % cols,
                _ => return None,
            };
            Some(row * cols + col)
        };
        // The second four are the first four's opposites.
        const AROUND: [(isize, isize); 8] = [(0, 1), (1, -1), (1, 0), (1, 1), (0, -1), (-1, 1), (-1, 0), (-1, -1)];
        fn root(up: &mut [u32], mut i: u32) -> u32 {
            while up[i as usize] != i {
                up[i as usize] = up[up[i as usize] as usize];
                i = up[i as usize];
            }
            i
        }
        let up = |i: usize| {
            let next = AROUND.into_iter().filter_map(|step| beside(i, step)).filter(|next| is_known(*next));
            next.fold(i, |best, next| if is_higher(next, best) { next } else { best }) as u32
        };
        let mut top: Vec<u32> = vec![NONE; self.smooth.len()];
        in_parts(&mut top, cols, |from, part| {
            for (i, top) in part.iter_mut().enumerate().map(|(i, top)| (from * cols + i, top)).filter(|(i, _)| is_known(*i)) {
                *top = up(i);
            }
        });
        for i in 0..top.len() {
            if top[i] != NONE {
                top[i] = root(&mut top, i as u32);
            }
        }
        let mut passes: HashMap<(u32, u32), f32, Mixed> = HashMap::default();
        for i in (0..top.len()).filter(|i| top[*i] != NONE) {
            for next in AROUND[..4].iter().filter_map(|step| beside(i, *step)).filter(|next| top[*next] != NONE && top[*next] != top[i]) {
                let pass = passes.entry((top[i].min(top[next]), top[i].max(top[next]))).or_insert(f32::MIN);
                *pass = pass.max(height(i).min(height(next)));
            }
        }
        let mut passes: Vec<_> = passes.into_iter().collect();
        passes.sort_unstable_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));

        let tops: Vec<usize> = (0..top.len()).filter(|i| top[*i] == *i as u32).collect();
        let place = |i: usize| grid.at((i % cols * self.every) as f64, (i / cols * self.every) as f64);
        let mut found = Vec::new();
        for ((a, b), pass) in passes {
            let (a, b) = (root(&mut top, a), root(&mut top, b));
            if a == b {
                continue;
            }
            let (higher, lower) = if is_higher(a as usize, b as usize) { (a as usize, b as usize) } else { (b as usize, a as usize) };
            let (from, to) = (place(lower), place(higher));
            let across = (from.x - to.x).abs();
            found.push((lower, height(lower) - pass, across.min(1.0 - across).hypot(from.y - to.y)));
            top[lower] = higher as u32;
        }
        // One with nothing higher to be measured against is measured against the bottom.
        let bottom = (0..top.len()).filter(|i| is_known(*i)).map(height).fold(f32::MAX, f32::min);
        found.extend(tops.into_iter().filter(|i| top[*i] == *i as u32).map(|i| (i, height(i) - bottom, 1.0)));
        // At the edge of what's known it may go on rising past it.
        found.retain(|(i, depth, _)| *depth >= LEAST_DEPTH && AROUND.iter().all(|step| beside(*i, *step).is_some_and(is_known)));
        let marks = found.into_iter().map(|(i, depth, reach)| {
            let cell = self.own_extreme(grid, raw, i, row_km, sign);
            Center { at: grid.at((cell % grid.cols) as f64, (cell / grid.cols) as f64), is_high, value: raw[cell], depth, reach }
        });
        marks.filter(|center| center.value > 0.0).collect()
    }

    /// The model's own highest or lowest cell near one of the smoothed copy's, so that a mark agrees with the pointer. If it
    /// only goes on rising out of reach, that's some other top's side.
    fn own_extreme(&self, grid: &Grid, raw: &[f32], i: usize, row_km: f64, sign: f32) -> usize {
        let (row, col) = (i / self.cols * self.every, i % self.cols * self.every);
        let reach = (REACH_KM / row_km).round().max(1.0) as isize;
        let near = (-reach..=reach).flat_map(|down| (-reach..=reach).map(move |across| (down, across)));
        let cells = near.filter_map(|(down, across)| {
            let row = row.checked_add_signed(down).filter(|row| *row < grid.rows)?;
            let col = if grid.wraps() {
                (col + grid.cols).checked_add_signed(across)? % grid.cols
            } else {
                col.checked_add_signed(across).filter(|col| *col < grid.cols)?
            };
            let cell = row * grid.cols + col;
            (raw[cell] >= 0.0).then_some((down.abs().max(across.abs()) == reach, cell))
        });
        let best = cells.max_by(|a, b| (sign * raw[a.1]).total_cmp(&(sign * raw[b.1])));
        best.filter(|(at_rim, _)| !at_rim || reach == 1).map_or(row * grid.cols + col, |(_, cell)| cell)
    }
}

/// Works on a grid's rows a few at a time, side by side. Each part is told its first row.
fn in_parts<T: Send>(rows: &mut [T], cols: usize, work: impl Fn(usize, &mut [T]) + Sync) {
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

/// Millions of look-ups by a small key, which needn't withstand anyone choosing them.
type Mixed = BuildHasherDefault<Mixer>;

#[derive(Default)]
struct Mixer(u64);

impl Hasher for Mixer {
    fn finish(&self) -> u64 {
        self.0 ^ self.0 >> 32
    }

    fn write(&mut self, bytes: &[u8]) {
        bytes.iter().for_each(|byte| self.write_u32(*byte as u32));
    }

    fn write_u32(&mut self, n: u32) {
        self.0 = (self.0.rotate_left(16) ^ n as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    }

    fn write_i16(&mut self, n: i16) {
        self.write_u32(n as u16 as u32);
    }
}

trait Exp2 {
    fn exp2(self) -> f64;
}

impl Exp2 for u32 {
    fn exp2(self) -> f64 {
        (self as f64).exp2()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::forecast::field::Field;

    fn hrrr() -> Grid {
        Grid::lambert(1799, 1059, [21.138123, 237.280472], [3000.0; 2], 262.5, [38.5; 2], 6_371_229.0).unwrap()
    }

    /// As a pressure picture has them.
    fn find(grid: &Grid, codes: &[u16]) -> Isobars {
        let raw: Vec<f32> = codes.iter().map(|code| Field::Pressure.read(*code).map_or(MISSING, |v| v.0)).collect();
        Isobars::find(grid, &raw, PRESSURE)
    }

    /// A slope from west to east with a deep, tight low on it, and specks over the west.
    fn weather(grid: &Grid, low: Point) -> Vec<u16> {
        let value = |i: usize| {
            let at = grid.at((i % grid.cols) as f64, (i / grid.cols) as f64);
            let km = distance_bearing(low, at).0 / 1000.0;
            let speck = if at.lon() < -105.0 && (i % grid.cols) % 23 < 2 && (i / grid.cols) % 19 < 2 { 6.0 } else { 0.0 };
            1016.0 - (at.lon() as f32 + 97.0) * 0.1 - 50.0 * (-(km / 60.0).powi(2)).exp() as f32 + speck
        };
        (0..grid.len()).map(|i| Field::Pressure.code(value(i), None)).collect()
    }

    #[test]
    fn specks_go_and_a_storm_keeps_its_depth() {
        let (grid, low) = (hrrr(), Point::from_lat_lon(30.0, -90.0));
        let codes = weather(&grid, low);
        let found = find(&grid, &codes);
        let lows: Vec<_> = found.centers.iter().filter(|c| !c.is_high).collect();
        assert_eq!(lows.len(), 1, "{:?}", found.centers);
        let (off, _) = distance_bearing(lows[0].at, low);
        assert!(off < 6000.0 && (lows[0].value - 965.3).abs() < 0.5, "{:?} is {off} m off", lows[0]);
        assert!(found.centers.iter().all(|c| !c.is_high || c.at.lon() > -105.0), "a speck is no high: {:?}", found.centers);
        // The lines run where the pressure is, even round the storm.
        let [col, row] = grid.place(low).unwrap().map(|n| (n / found.every as f64).round() as usize);
        assert!(found.smooth[row * found.cols + col] < 972.0, "{}", found.smooth[row * found.cols + col]);
        // A speck of 6 hPa no longer makes a loop of its own.
        let west = found.smooth.iter().enumerate().filter(|(i, _)| (300..350).contains(&(i % found.cols)) && (200..250).contains(&(i / found.cols)));
        let rough = west.map(|(i, v)| (v - (found.smooth[i - 1] + found.smooth[i + 1]) / 2.0).abs()).fold(0.0, f32::max);
        assert!(rough < 0.05, "{rough}");
    }

    /// Over mountains a coarse model's specks are wide and deep, and there are many of them. A storm is on its own.
    #[test]
    fn wide_specks_go_too_and_make_no_highs_or_lows() {
        let grid = Grid::lat_lon(1440, 721, [90.0, 180.0], [-90.0, 179.75], false).unwrap();
        let storm = Point::from_lat_lon(27.0, -70.0);
        let value = |i: usize| {
            let (row, col) = (i / grid.cols, i % grid.cols);
            let at = grid.at(col as f64, row as f64);
            let km = distance_bearing(storm, at).0 / 1000.0;
            let is_high_ground = (35.0..48.0).contains(&at.lat()) && (-115.0..-104.0).contains(&at.lon());
            // Up to 7 hPa either way, two cells across, in no order.
            let speck =
                if is_high_ground { (((row / 2) as f32 * 12.9898 + (col / 2) as f32 * 78.233).sin() * 43758.547).rem_euclid(1.0) * 14.0 - 7.0 } else { 0.0 };
            1016.0 + (at.lat() as f32 - 40.0) * 0.1 - 45.0 * (-(km / 80.0).powi(2)).exp() as f32 + speck
        };
        let codes: Vec<u16> = (0..grid.len()).map(|i| Field::Pressure.code(value(i), None)).collect();
        let found = find(&grid, &codes);
        let marked: Vec<_> = found.centers.iter().filter(|c| c.depth >= 4.0).collect();
        assert!(marked.iter().all(|c| !c.is_high && distance_bearing(c.at, storm).0 < 40_000.0), "{marked:?}");
        assert!(marked.len() == 1 && marked[0].depth > 30.0 && marked[0].value < 975.0, "{marked:?}");
    }

    #[test]
    fn values_are_written_on_their_own_lines_and_stay_put() {
        let grid = hrrr();
        let found = find(&grid, &weather(&grid, Point::from_lat_lon(30.0, -90.0)));
        let corners = [Point::from_lat_lon(48.0, -120.0), Point::from_lat_lon(26.0, -75.0)];
        let seen: Vec<Label> = found.labels(12.6f64.exp2(), 240.0, corners).collect();
        assert!(seen.len() > 5, "{seen:?}");
        for label in &seen {
            let [col, row] = grid.place(label.at).unwrap().map(|n| (n / found.every as f64) as usize);
            let there = [0, 1, found.cols, found.cols + 1].map(|next| found.smooth[row * found.cols + col + next]);
            let (least, most) = there.iter().fold((f32::MAX, f32::MIN), |(lo, hi), v| (lo.min(*v), hi.max(*v)));
            assert!(label.value % 4 == 0 && (least - 0.01..=most + 0.01).contains(&(label.value as f32)), "{label:?} is where it's {there:?}");
        }
        // Moved a little, the map has the same ones.
        let moved = corners.map(|p| Point { x: p.x + 0.003, y: p.y });
        let after: Vec<Label> = found.labels(12.6f64.exp2(), 240.0, moved).collect();
        assert!(seen.iter().filter(|label| after.contains(label)).count() * 10 >= seen.len() * 7);
        // And closer in there are lines between.
        let close = [Point::from_lat_lon(34.0, -95.0), Point::from_lat_lon(27.0, -86.0)];
        assert!(found.labels(17f64.exp2(), 240.0, close).any(|label| label.value % 2 != 0));
    }

    #[test]
    fn a_world_has_no_seam_and_gaps_stay_gaps() {
        let grid = Grid::lat_lon(360, 181, [90.0, 0.0], [-90.0, 359.0], false).unwrap();
        // A high right at Greenwich, where the columns start over.
        let value = |i: usize| {
            let (lat, lon) = (90.0 - (i / 360) as f32, (i % 360) as f32);
            let away = lon.min(360.0 - lon).hypot(lat - 40.0);
            if lat < -80.0 { f32::NAN } else { 1000.0 + 30.0 * (-(away / 12.0).powi(2)).exp() }
        };
        let codes: Vec<u16> = (0..grid.len()).map(|i| Field::Pressure.code(value(i), None)).collect();
        let found = find(&grid, &codes);
        assert_eq!(found.every, 1);
        assert!(found.centers.iter().any(|c| c.is_high && c.at.lon().abs() < 0.1 && (c.value - 1030.0).abs() < 0.1), "{:?}", found.centers);
        assert_eq!(found.smooth[180 * 360 + 7], MISSING);
        assert!((found.smooth[50 * 360] - 1030.0).abs() < 1.0);
    }

    #[test]
    fn heights_have_a_line_every_six_decametres_and_finer_ones_between() {
        let grid = Grid::lat_lon(400, 200, [55.0, -130.0], [25.0, -70.0], false).unwrap();
        // A trough: height falls to the north, and more so down the middle.
        let raw: Vec<f32> = (0..grid.len())
            .map(|i| grid.at((i % 400) as f64, (i / 400) as f64))
            .map(|at| 640.0 - at.lat() as f32 * 1.9 - 14.0 * (-((at.lon() as f32 + 100.0) / 9.0).powi(2)).exp())
            .collect();
        let found = Isobars::find(&grid, &raw, HEIGHT);
        let written = |zoom: f64| -> Vec<i32> {
            found.labels(zoom.exp2(), 240.0, [Point::from_lat_lon(52.0, -120.0), Point::from_lat_lon(28.0, -80.0)]).map(|label| label.value).collect()
        };
        let [far, near] = [12.6, 17.0].map(written);
        assert!(far.len() > 5 && far.iter().all(|value| value % 6 == 0) && far.contains(&552), "{far:?}");
        assert!([1, 3].iter().all(|step| near.iter().any(|value| value % step == 0 && value % 6 != 0)));
        // In a square with a few of them, the ones that are always there come first.
        let first = found.labels(17f64.exp2(), 240.0, [Point::from_lat_lon(40.0, -101.0); 2]).map(|label| label.value % 6 == 0).collect::<Vec<_>>();
        assert!(first.is_sorted_by(|a, b| a >= b), "{first:?}");
    }

    #[test]
    fn finer_lines_come_with_the_zoom() {
        assert_eq!(finer(12.6), [0.0, 0.0], "the whole country");
        assert_eq!(finer(15.0), [1.0, 0.0]);
        assert_eq!(finer(17.0), [1.0, 1.0]);
    }
}
