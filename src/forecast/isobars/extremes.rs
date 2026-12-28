//! Highs and lows: where they are, and how far each stands out from what's around it.

use std::collections::HashMap;

use super::smoothing::in_parts;
use super::{Center, Isobars, Mixed, REACH_KM};
use crate::forecast::grid::Grid;

/// Highs and lows that stand out by less than this from what's around them aren't worth a mark, in hPa.
const LEAST_DEPTH: f32 = 1.0;
/// A cell without a value belongs to no top.
const NONE: u32 = u32::MAX;
/// The cells around one, down and across. The second four are the first four's opposites.
const AROUND: [(isize, isize); 8] = [(0, 1), (1, -1), (1, 0), (1, 1), (0, -1), (-1, 1), (-1, 0), (-1, -1)];

/// The highs, or the lows. Every cell belongs to the top its steepest way up leads to. Then, from the highest pass between two
/// tops down, the lower one joins the higher: how far down that pass is says how much it stands out.
pub fn find(isobars: &Isobars, grid: &Grid, raw: &[f32], row_km: f64, is_high: bool) -> Vec<Center> {
    let relief = Relief { isobars, grid, sign: if is_high { 1.0 } else { -1.0 } };
    let tops = relief.tops();
    let passes = relief.passes(&tops);
    let mut found = relief.stand_outs(tops, passes);
    // At the edge of what's known it may go on rising past it.
    found.retain(|top| top.depth >= LEAST_DEPTH && AROUND.iter().all(|step| relief.beside(top.cell, *step).is_some_and(|next| relief.is_known(next))));
    let marks = found.into_iter().map(|top| {
        let cell = relief.own_extreme(raw, top.cell, row_km);
        let at = grid.at((cell % grid.cols) as f64, (cell / grid.cols) as f64);
        Center { at, is_high, value: raw[cell], depth: top.depth, reach: top.reach }
    });
    marks.filter(|center| center.value > 0.0).collect()
}

/// The smoothed copy as hills, whose tops are its highs, or upside down, its lows.
struct Relief<'a> {
    isobars: &'a Isobars,
    grid: &'a Grid,
    sign: f32,
}

/// A top, how far it is down to the way to a higher one, and how far off that one is, across the world as 1.
struct StandOut {
    cell: usize,
    depth: f32,
    reach: f64,
}

impl Relief<'_> {
    fn height(&self, i: usize) -> f32 {
        self.sign * self.isobars.smooth[i]
    }

    fn is_known(&self, i: usize) -> bool {
        self.isobars.smooth[i] >= 0.0
    }

    /// Of two just as high the first is taken for the higher, so that level ground leads somewhere too.
    fn is_higher(&self, a: usize, b: usize) -> bool {
        self.height(a) > self.height(b) || self.height(a) == self.height(b) && a < b
    }

    fn beside(&self, i: usize, (down, across): (isize, isize)) -> Option<usize> {
        let (cols, rows) = (self.isobars.cols, self.isobars.rows);
        let row = (i / cols).checked_add_signed(down).filter(|row| *row < rows)?;
        let col = match (i % cols).checked_add_signed(across) {
            Some(col) if col < cols => col,
            _ if self.grid.wraps() => (i % cols + cols).wrapping_add_signed(across) % cols,
            _ => return None,
        };
        Some(row * cols + col)
    }

    /// The highest of a cell and those around it.
    fn uphill(&self, i: usize) -> usize {
        let around = AROUND.into_iter().filter_map(|step| self.beside(i, step)).filter(|next| self.is_known(*next));
        around.fold(i, |best, next| if self.is_higher(next, best) { next } else { best })
    }

    /// The top that each cell belongs to.
    fn tops(&self) -> Vec<u32> {
        let cols = self.isobars.cols;
        let mut tops: Vec<u32> = vec![NONE; self.isobars.smooth.len()];
        in_parts(&mut tops, cols, |from, part| {
            for (i, top) in part.iter_mut().enumerate().map(|(i, top)| (from * cols + i, top)).filter(|(i, _)| self.is_known(*i)) {
                *top = self.uphill(i) as u32;
            }
        });
        for i in 0..tops.len() {
            if tops[i] != NONE {
                tops[i] = root(&mut tops, i as u32);
            }
        }
        tops
    }

    /// The highest way between each two tops that meet, the highest of all first.
    fn passes(&self, tops: &[u32]) -> Vec<((u32, u32), f32)> {
        let mut passes: HashMap<(u32, u32), f32, Mixed> = HashMap::default();
        for i in (0..tops.len()).filter(|i| tops[*i] != NONE) {
            for next in AROUND[..4].iter().filter_map(|step| self.beside(i, *step)).filter(|next| tops[*next] != NONE && tops[*next] != tops[i]) {
                let pass = passes.entry((tops[i].min(tops[next]), tops[i].max(tops[next]))).or_insert(f32::MIN);
                *pass = pass.max(self.height(i).min(self.height(next)));
            }
        }
        let mut passes: Vec<_> = passes.into_iter().collect();
        passes.sort_unstable_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        passes
    }

    fn stand_outs(&self, mut tops: Vec<u32>, passes: Vec<((u32, u32), f32)>) -> Vec<StandOut> {
        let all: Vec<usize> = (0..tops.len()).filter(|i| tops[*i] == *i as u32).collect();
        let mut found = Vec::new();
        for ((a, b), pass) in passes {
            let (a, b) = (root(&mut tops, a) as usize, root(&mut tops, b) as usize);
            if a == b {
                continue;
            }
            let (higher, lower) = if self.is_higher(a, b) { (a, b) } else { (b, a) };
            found.push(StandOut { cell: lower, depth: self.height(lower) - pass, reach: self.apart(lower, higher) });
            tops[lower] = higher as u32;
        }
        // One with nothing higher to be measured against is measured against the bottom.
        let bottom = (0..tops.len()).filter(|i| self.is_known(*i)).map(|i| self.height(i)).fold(f32::MAX, f32::min);
        let highest = all.into_iter().filter(|i| tops[*i] == *i as u32);
        found.extend(highest.map(|cell| StandOut { cell, depth: self.height(cell) - bottom, reach: 1.0 }));
        found
    }

    /// How far it is from one cell to another, across the world as 1.
    fn apart(&self, a: usize, b: usize) -> f64 {
        let (cols, every) = (self.isobars.cols, self.isobars.every);
        let [a, b] = [a, b].map(|i| self.grid.at((i % cols * every) as f64, (i / cols * every) as f64));
        let across = (a.x - b.x).abs();
        across.min(1.0 - across).hypot(a.y - b.y)
    }

    /// The model's own highest or lowest cell near one of the smoothed copy's, so that a mark agrees with the pointer. If it
    /// only goes on rising out of reach, that's some other top's side.
    fn own_extreme(&self, raw: &[f32], i: usize, row_km: f64) -> usize {
        let (grid, cols, every) = (self.grid, self.isobars.cols, self.isobars.every);
        let (row, col) = (i / cols * every, i % cols * every);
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
        let best = cells.max_by(|a, b| (self.sign * raw[a.1]).total_cmp(&(self.sign * raw[b.1])));
        best.filter(|(at_rim, _)| !at_rim || reach == 1).map_or(row * grid.cols + col, |(_, cell)| cell)
    }
}

/// The top that a cell leads to, by way of others. The way is made shorter for the next time.
fn root(up: &mut [u32], mut i: u32) -> u32 {
    while up[i as usize] != i {
        up[i as usize] = up[up[i as usize] as usize];
        i = up[i as usize];
    }
    i
}
