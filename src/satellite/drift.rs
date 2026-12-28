//! How the clouds moved from one picture to the next, so that a playing loop can show them on their way between the two.
//!
//! The movement is found a patch at a time, by shifting both pictures towards each other until they agree: first at a small
//! size, where even a jet stream's clouds move only a pixel or two, and then at finer ones. Where a patch says little, as in
//! clear sky, it goes along with those around it. After Lucas and Kanade, and Horn and Schunck.

use crate::feed::parallel;

use super::kind::DARK;
use super::{Codes, Ground, Layer, Origin, Picture, Plan, Sheet};

/// Two pictures further apart than this have too little in common.
pub const MOST_GAP_MS: i64 = 21 * 60_000;

/// Pixels between the places a movement is found for, and how far around each it looks, at every size.
const APART: usize = 8;
const REACH: usize = 8;
/// The finest size looked at has no more pixels than this.
const MOST_PIXELS: usize = 1_200_000;
const SIZES: usize = 6;
const LEAST_SIDE: usize = 24;
const ROUNDS: usize = 5;
const WORKERS: usize = 4;
/// The codes that make a difference worth noticing: 1.5 degrees, or a thirtieth of the way from black to white.
const NOTABLE_DEEP: f32 = 41.0;
const NOTABLE_LIGHT: f32 = 7.6;
/// The fastest a cloud goes, in metres a second. The strongest jet streams are a little slower.
const FASTEST: f64 = 120.0;
/// How firmly a patch holds to those around it, against what it sees for itself.
const TOGETHER: f32 = 0.03;

/// How the clouds moved between two pictures, for each satellite's part of them.
pub struct Drift {
    from_ms: i64,
    to_ms: i64,
    plan: Plan,
    origin: Origin,
    /// Found from pictures with less detail than their plan.
    pub rough: bool,
    pub flows: Vec<Flow>,
}

/// The movement over one satellite's part, at places spread evenly over it.
pub struct Flow {
    pub ground: Ground,
    pub cols: usize,
    pub rows: usize,
    /// How far each went, on the ground's own axes.
    pub moves: Vec<[f32; 2]>,
}

impl Drift {
    /// `None` if the two don't show the same ground from the same satellites.
    pub fn between(from: &Picture, to: &Picture) -> Option<Self> {
        if !line_up(from, to) {
            return None;
        }
        let flow = |(i, main): (usize, &Sheet)| {
            // Infrared says how the clouds move by night, and helps by day.
            let pair = |layer: Layer| nth(from, layer, i).zip(nth(to, layer, i)).filter(|(a, b)| a.ground == b.ground);
            let stacks: Vec<[Stack; 2]> =
                [Layer::Main, Layer::Tops].into_iter().filter_map(pair).map(|(a, b)| [a, b].map(|sheet| Stack::new(sheet, main.ground))).collect();
            // One still coarse may have none that the other does.
            let most = FASTEST * (to.ms - from.ms).abs() as f64 / 1000.0 * main.ground.per_metre();
            (!stacks.is_empty()).then(|| find(&stacks, main.ground, most))
        };
        let flows = mains(from).enumerate().map(flow).collect::<Option<_>>()?;
        Some(Self { from_ms: from.ms, to_ms: to.ms, plan: from.plan.clone(), origin: from.origin, rough: from.rough || to.rough, flows })
    }

    pub fn joins(&self, from: &Picture, to: &Picture) -> bool {
        (self.from_ms, self.to_ms, self.origin) == (from.ms, to.ms, from.origin) && self.plan == from.plan && line_up(from, to)
    }
}

impl Flow {
    /// How far the clouds at a spot went, both on the ground's own axes.
    pub(super) fn at(&self, spot: [f64; 2]) -> [f64; 2] {
        let ([x, y], [cols, rows]) = (self.ground.cell(spot), self.ground.size());
        blend(&self.moves, self.cols, self.rows, [x / cols as f64, y / rows as f64].map(|v| v as f32)).map(f64::from)
    }
}

/// The movement a share of the way across and down some that are spread evenly.
fn blend(moves: &[[f32; 2]], cols: usize, rows: usize, [x, y]: [f32; 2]) -> [f32; 2] {
    let near = |share: f32, count: usize| {
        let at = (share * count as f32 - 0.5).clamp(0.0, count as f32 - 1.0);
        (at as usize, (at as usize + 1).min(count - 1), at.fract())
    };
    let ((left, right, fx), (top, bottom, fy)) = (near(x, cols), near(y, rows));
    let mix = |a: [f32; 2], b: [f32; 2], t: f32| [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
    let along = |row: usize| mix(moves[row * cols + left], moves[row * cols + right], fx);
    mix(along(top), along(bottom), fy)
}

fn mains(p: &Picture) -> impl Iterator<Item = &Sheet> {
    p.sheets.iter().filter(|s| s.layer == Layer::Main)
}

fn nth(p: &Picture, layer: Layer, i: usize) -> Option<&Sheet> {
    p.sheets.iter().filter(|s| s.layer == layer).nth(i)
}

/// Whether two pictures show the same ground from the same satellites, so that one can turn into the other.
fn line_up(a: &Picture, b: &Picture) -> bool {
    let alike = |a: &Sheet, b: &Sheet| match (a.ground, b.ground) {
        (Ground::Sky(a), Ground::Sky(b)) => (a.bird, a.sector) == (b.bird, b.sector),
        (a, b) => a == b,
    };
    a.origin == b.origin && a.plan == b.plan && mains(a).count() == mains(b).count() && mains(a).zip(mains(b)).all(|(a, b)| alike(a, b))
}

/// A sheet at one size: what it measures at each pixel, counted in differences worth noticing, and how that changes to the
/// right and down. What isn't known is `NAN`.
struct Plane {
    cols: usize,
    rows: usize,
    pixels: Vec<[f32; 3]>,
}

impl Plane {
    fn new(cols: usize, rows: usize, values: &[f32]) -> Self {
        let at = |c: usize, r: usize| values[r * cols + c];
        let pixels = (0..cols * rows).map(|i| {
            let (c, r) = (i % cols, i / cols);
            let across = (at((c + 1).min(cols - 1), r) - at(c.saturating_sub(1), r)) / 2.0;
            let down = (at(c, (r + 1).min(rows - 1)) - at(c, r.saturating_sub(1))) / 2.0;
            [values[i], across, down]
        });
        Self { cols, rows, pixels: pixels.collect() }
    }

    /// What's at a place counted in pixels from the corner, blended between the four nearest, if all are known.
    fn at(&self, x: f32, y: f32) -> Option<[f32; 3]> {
        let (x, y) = (x - 0.5, y - 0.5);
        if !(x >= 0.0 && y >= 0.0 && x < self.cols as f32 - 1.0 && y < self.rows as f32 - 1.0) {
            return None;
        }
        let (c, r, fx, fy) = (x as usize, y as usize, x.fract(), y.fract());
        let (top, bottom) = (&self.pixels[r * self.cols + c..][..2], &self.pixels[(r + 1) * self.cols + c..][..2]);
        let [a, b, c, d] = [(1.0 - fx) * (1.0 - fy), fx * (1.0 - fy), (1.0 - fx) * fy, fx * fy];
        let found: [f32; 3] = std::array::from_fn(|i| top[0][i] * a + top[1][i] * b + bottom[0][i] * c + bottom[1][i] * d);
        (found[0] + found[1] + found[2]).is_finite().then_some(found)
    }
}

/// A sheet at every size, the finest first, each half the last.
struct Stack {
    planes: Vec<Plane>,
    /// How many of its pixels go across one of those the movement is counted in, and where its corner is among its own.
    scale: [f32; 2],
    offset: [f32; 2],
}

/// How many times the pixels of a sheet are halved for the finest size that's looked at.
fn halvings(ground: Ground) -> usize {
    let [cols, rows] = ground.size();
    (0..).find(|h| (cols >> h) * (rows >> h) <= MOST_PIXELS).unwrap_or(0)
}

impl Stack {
    /// For a movement counted in the pixels of another ground's finest size.
    fn new(sheet: &Sheet, main: Ground) -> Self {
        let wide = |ground: Ground, halvings: usize| ground.pixel().map(|p| p * (1 << halvings) as f64);
        let across = wide(main, halvings(main));
        // No finer than those, so that a step between two never skips any.
        let first = (halvings(sheet.ground)..).find(|h| wide(sheet.ground, *h)[0].abs() > across[0].abs() * 0.75).unwrap_or(0);
        let own = wide(sheet.ground, first);
        let corner = sheet.ground.cell(main.corner()).map(|c| c / (1 << first) as f64);
        let mut planes = Vec::new();
        let (codes, taken) = match first {
            0 => (&sheet.codes, 0),
            1 => (&sheet.smaller[0], 1),
            _ => (&sheet.smaller[1], 2),
        };
        let size = |h: usize| sheet.ground.size().map(|s| (s >> h).max(1));
        let [mut cols, mut rows] = size(taken);
        let mut values = known(codes);
        for h in taken..first + SIZES {
            if h >= first {
                planes.push(Plane::new(cols, rows, &values));
            }
            if cols.min(rows) < LEAST_SIDE * 2 {
                break;
            }
            values = halved(&values, cols, rows);
            (cols, rows) = (cols / 2, rows / 2);
        }
        Self { planes, scale: std::array::from_fn(|i| (across[i] / own[i]) as f32), offset: corner.map(|c| c as f32) }
    }
}

/// What's measured at each pixel, counted in differences worth noticing.
fn known(codes: &Codes) -> Vec<f32> {
    let one = |code: u16, notable: f32| if code > DARK { code as f32 / notable } else { f32::NAN };
    match codes {
        Codes::Bytes(codes) => codes.iter().map(|&c| one(c as u16, NOTABLE_LIGHT)).collect(),
        Codes::Deep(codes) => codes.iter().map(|&c| one(c, NOTABLE_DEEP)).collect(),
        Codes::Pairs(_) => Vec::new(),
    }
}

/// The same at half the size. A pixel is known if any of its four are.
fn halved(values: &[f32], cols: usize, rows: usize) -> Vec<f32> {
    let (across, down) = (cols / 2, rows / 2);
    let mean = |i: usize| {
        let at = i / across * 2 * cols + i % across * 2;
        let known = [at, at + 1, at + cols, at + cols + 1].map(|i| values[i]).into_iter().filter(|v| v.is_finite());
        let (sum, count) = known.fold((0.0, 0.0), |(sum, count), v| (sum + v, count + 1.0));
        sum / count
    };
    (0..across * down).map(mean).collect()
}

/// Finds the movement from the first of each pair to the second, over some ground, where nothing goes further than `most` on
/// its axes.
fn find(pairs: &[[Stack; 2]], ground: Ground, most: f64) -> Flow {
    let halvings = halvings(ground);
    let [cols, rows] = ground.size().map(|s| (s >> halvings).max(1));
    let sizes = pairs.iter().map(|p| p[0].planes.len()).max().unwrap_or(0);
    let mut field = Field { cols: 1, rows: 1, moves: vec![[0.0; 2]] };
    for size in (0..sizes).rev() {
        let across = [cols, rows].map(|s| s as f32 / (1 << size) as f32);
        let [c, r] = across.map(|a| (a as usize).div_ceil(APART).max(1));
        let place = |i: usize| [(i % c) as f32 + 0.5, (i / c) as f32 + 0.5];
        // What's found at one size counts double in the pixels of the next.
        let doubled = |[x, y]: [f32; 2]| blend(&field.moves, field.cols, field.rows, [x / c as f32, y / r as f32]).map(|v| v * 2.0);
        field = Field { moves: (0..c * r).map(|i| doubled(place(i))).collect(), cols: c, rows: r };
        let most = most / (ground.pixel()[0].abs() * (1 << (halvings + size)) as f64);
        field.refine(pairs, size, across, most as f32);
    }
    let pixel = ground.pixel().map(|p| (p * (1 << halvings) as f64) as f32);
    Flow { ground, cols: field.cols, rows: field.rows, moves: field.moves.iter().map(|m| [m[0] * pixel[0], m[1] * pixel[1]]).collect() }
}

/// The movement at one size, in its pixels right and down.
struct Field {
    cols: usize,
    rows: usize,
    moves: Vec<[f32; 2]>,
}

/// What a patch says of its movement.
#[derive(Clone, Copy, Default)]
struct Said {
    /// How the two pictures' difference changes with the movement, and how well that settles it.
    pull: [f32; 2],
    grip: [f32; 3],
    /// How much brighter or colder the second is all over, which isn't movement.
    more: f32,
}

impl Said {
    /// How sure a patch is of its movement in the way it's least sure of.
    fn sure(&self) -> f32 {
        let [xx, xy, yy] = self.grip;
        let (half, apart) = ((xx + yy) / 2.0, ((xx - yy) / 2.0).hypot(xy));
        (half - apart).max(0.0)
    }
}

impl Field {
    fn refine(&mut self, pairs: &[[Stack; 2]], size: usize, across: [f32; 2], most: f32) {
        let (cols, rows) = (self.cols, self.rows);
        let step = [across[0] / cols as f32, across[1] / rows as f32];
        let mut said = vec![Said::default(); cols * rows];
        let middle = |i: usize| [((i % cols) as f32 + 0.5) * step[0], ((i / cols) as f32 + 0.5) * step[1]];
        let shares: Vec<_> = (0..rows).collect::<Vec<_>>().chunks(rows.div_ceil(WORKERS)).map(|c| c[0]..c[c.len() - 1] + 1).collect();
        for _ in 0..ROUNDS {
            let look = |i: usize| look(pairs, size, middle(i), self.moves[i], said[i].more);
            let looked = parallel(&shares, |share| Ok((share.start * cols..share.end * cols).map(look).collect::<Vec<Said>>()));
            let looked: Vec<Said> = looked.into_iter().flatten().flatten().collect();
            // A thread that failed leaves the movement as it was.
            if looked.len() != said.len() {
                return;
            }
            said = looked;
            let around = self.smooth(&said);
            for ((at, said), around) in self.moves.iter_mut().zip(&said).zip(&around) {
                let [xx, xy, yy] = [said.grip[0] + TOGETHER, said.grip[1], said.grip[2] + TOGETHER];
                let [x, y] = [0, 1].map(|i| TOGETHER * (around[i] - at[i]) - said.pull[i]);
                let whole = xx * yy - xy * xy;
                // Further than a pixel or so, what it says of the slope no longer holds.
                let step = [(yy * x - xy * y) / whole, (xx * y - xy * x) / whole].map(|v| v.clamp(-1.5, 1.5));
                let to = [at[0] + step[0], at[1] + step[1]];
                let held = (most / to[0].hypot(to[1])).min(1.0);
                *at = to.map(|v| v * held);
            }
        }
        self.moves = self.is_settled(&said);
        let trusted = parallel(&shares, |share| {
            Ok((share.start * cols..share.end * cols).map(|i| trust(pairs, size, middle(i), self.moves[i])).collect::<Vec<[f32; 2]>>())
        });
        let trusted: Vec<[f32; 2]> = trusted.into_iter().flatten().flatten().collect();
        if trusted.len() == self.moves.len() {
            // Shared with those around it, so that nothing tears here either, and clear sky does as the clouds beside it.
            let share = |i: usize| {
                self.near(i).fold([0.0; 2], |[sum, all], (n, weight)| {
                    let [trust, seen] = trusted[n];
                    [sum + trust * seen * weight, all + seen * weight]
                })
            };
            self.moves = (0..trusted.len()).map(|i| (share(i), self.moves[i])).map(|([sum, all], moved)| moved.map(|v| v * sum / all)).collect();
        }
    }

    fn near(&self, i: usize) -> impl Iterator<Item = (usize, f32)> + use<> {
        let (cols, rows) = (self.cols as isize, self.rows as isize);
        let (c, r) = (i as isize % cols, i as isize / cols);
        (0..9_isize)
            .map(move |n| (n % 3 - 1, n / 3 - 1))
            .filter(move |(x, y)| (0..cols).contains(&(c + x)) && (0..rows).contains(&(r + y)))
            .map(move |(x, y)| (((r + y) * cols + c + x) as usize, if x == 0 { 2.0 } else { 1.0 } * if y == 0 { 2.0 } else { 1.0 }))
    }

    /// The movement around each place, the surest counting most.
    fn smooth(&self, said: &[Said]) -> Vec<[f32; 2]> {
        let one = |i: usize| {
            let sum = self.near(i).fold([0.0; 3], |sum, (n, weight)| {
                let weight = weight * (said[n].sure().min(1.0) + 1e-4);
                [sum[0] + self.moves[n][0] * weight, sum[1] + self.moves[n][1] * weight, sum[2] + weight]
            });
            [sum[0] / sum[2], sum[1] / sum[2]]
        };
        (0..self.moves.len()).map(one).collect()
    }

    /// The same without any that stand out from all those around them, so that nothing tears.
    fn is_settled(&self, said: &[Said]) -> Vec<[f32; 2]> {
        let middle = |i: usize, way: usize| {
            let mut near: Vec<f32> = self.near(i).map(|(n, _)| self.moves[n][way]).collect();
            near.sort_unstable_by(f32::total_cmp);
            near[near.len() / 2]
        };
        let moves = (0..self.moves.len()).map(|i| [middle(i, 0), middle(i, 1)]).collect();
        Self { moves, ..*self }.smooth(said)
    }
}

/// What a patch around a place says, with both pictures shifted halfway along its movement so far.
fn look(pairs: &[[Stack; 2]], size: usize, [x, y]: [f32; 2], moved: [f32; 2], more: f32) -> Said {
    /// A difference this large is more likely to be another cloud than the same one.
    const LARGE: f32 = 3.0;
    let half = moved.map(|v| v / 2.0);
    // Weights, slopes, differences, and their products.
    let mut sums = [0.0_f32; 9];
    for [first, second] in pairs {
        let (Some(a), Some(b)) = (first.planes.get(size), second.planes.get(size)) else { continue };
        let corner = first.offset.map(|o| o / (1 << size) as f32);
        let place = |x: f32, y: f32| [x * first.scale[0] + corner[0], y * first.scale[1] + corner[1]];
        for (i, j) in (0..REACH * 2).flat_map(|j| (0..REACH * 2).map(move |i| (i, j))) {
            let [dx, dy] = [i, j].map(|v| v as f32 + 0.5 - REACH as f32);
            let ([ax, ay], [bx, by]) = (place(x + dx - half[0], y + dy - half[1]), place(x + dx + half[0], y + dy + half[1]));
            let (Some(a), Some(b)) = (a.at(ax, ay), b.at(bx, by)) else { continue };
            let slope = [(a[1] + b[1]) / 2.0 * first.scale[0], (a[2] + b[2]) / 2.0 * first.scale[1]];
            let apart = b[0] - a[0];
            let near = 1.0 - (dx * dx + dy * dy) / (2.0 * (REACH * REACH) as f32);
            let odd = (apart - more) / LARGE;
            let weight = near * near / (1.0 + odd * odd);
            let of = [1.0, slope[0], slope[1], apart, slope[0] * slope[0], slope[0] * slope[1], slope[1] * slope[1], slope[0] * apart, slope[1] * apart];
            for (sum, of) in sums.iter_mut().zip(of) {
                *sum += of * weight;
            }
        }
    }
    let [weight, x, y, apart, xx, xy, yy, xa, ya] = sums;
    // Next to nothing known here.
    if weight < REACH as f32 {
        return Said::default();
    }
    let [x, y, apart] = [x, y, apart].map(|v| v / weight);
    Said { pull: [xa / weight - x * apart, ya / weight - y * apart], grip: [xx / weight - x * x, xy / weight - x * y, yy / weight - y * y], more: apart }
}

/// How far to believe a movement, from 0 to 1: not at all if the two pictures agree no better for it, as where a cloud is new.
/// And how much there is to tell by.
fn trust(pairs: &[[Stack; 2]], size: usize, at: [f32; 2], moved: [f32; 2]) -> [f32; 2] {
    /// How much of the difference may be left by a movement that's all believed, and by one that isn't at all.
    const LEFT: [f32; 2] = [0.8, 0.98];
    /// A difference this small is noise.
    const LITTLE: f32 = 0.3;
    // From where the first picture has it and where the second does, or a new cloud could be moved out of the way.
    let still = unlike(pairs, size, at, [0.0; 2], 0.0);
    let after = unlike(pairs, size, at, moved, 0.0).max(unlike(pairs, size, at, moved, 1.0));
    let left = after / (still + LITTLE);
    [1.0 - ((left - LEFT[0]) / (LEFT[1] - LEFT[0])).clamp(0.0, 1.0), still.max(after).min(1.0) + 1e-3]
}

/// How unlike the two pictures are around a place, once shifted along a movement, besides one being brighter all over. The
/// place is some share of the way along it.
fn unlike(pairs: &[[Stack; 2]], size: usize, [x, y]: [f32; 2], moved: [f32; 2], share: f32) -> f32 {
    let (back, on) = (moved.map(|v| v * share), moved.map(|v| v * (1.0 - share)));
    let mut sums = [0.0_f32; 3];
    for [first, second] in pairs {
        let (Some(a), Some(b)) = (first.planes.get(size), second.planes.get(size)) else { continue };
        let corner = first.offset.map(|o| o / (1 << size) as f32);
        let place = |x: f32, y: f32| [x * first.scale[0] + corner[0], y * first.scale[1] + corner[1]];
        // Every other pixel says enough.
        for (i, j) in (0..REACH).flat_map(|j| (0..REACH).map(move |i| (i, j))) {
            let [dx, dy] = [i, j].map(|v| (v * 2) as f32 + 1.0 - REACH as f32);
            let ([ax, ay], [bx, by]) = (place(x + dx - back[0], y + dy - back[1]), place(x + dx + on[0], y + dy + on[1]));
            let (Some(a), Some(b)) = (a.at(ax, ay), b.at(bx, by)) else { continue };
            let apart = b[0] - a[0];
            for (sum, of) in sums.iter_mut().zip([1.0, apart, apart * apart]) {
                *sum += of;
            }
        }
    }
    let [count, sum, squares] = sums;
    if count == 0.0 { 0.0 } else { (squares / count - (sum / count).powi(2)).max(0.0) }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::satellite::kind::{Kind, NO_DATA};
    use crate::satellite::tests::{MINUTE, over};
    use crate::satellite::{Onward, Shown, goes};

    const SIZE: [f32; 2] = [1280.0, 820.0];
    const CLEAR: u16 = 60;
    const CLOUD: u16 = 200;

    fn plan(kind: Kind) -> Plan {
        Plan::around(over(28.0, -82.0, 16.0), SIZE, kind, true, &[]).unwrap()
    }

    /// A picture whose every part has some codes, by pixels right and down.
    fn picture(minute: i64, plan: &Plan, codes: impl Fn(f32, f32) -> u16) -> Arc<Picture> {
        let sheet = |w: &goes::Window| {
            let codes = (0..w.cols * w.rows).map(|i| codes((i % w.cols) as f32, (i / w.cols) as f32));
            let codes = if plan.kind.needs_sun() { Codes::Bytes(codes.map(|c| c as u8).collect()) } else { Codes::Deep(codes.map(|c| c * 16).collect()) };
            Sheet::new(Layer::Main, Ground::Sky(*w), codes)
        };
        Arc::new(Picture { ms: minute * MINUTE, plan: plan.clone(), origin: Origin::Files, rough: false, sheets: plan.windows.iter().map(sheet).collect() })
    }

    /// Round clouds in rows, each with a sharp edge, that have moved so far right and down.
    fn puffs([right, down]: [f32; 2]) -> impl Fn(f32, f32) -> u16 {
        const ACROSS: f32 = 60.0;
        move |x, y| {
            let (x, y) = (x - right, y - down);
            let (col, row) = ((x / ACROSS).floor(), (y / ACROSS).floor());
            // No two are the same size, or one could pass for the next.
            let radius = 12.0 + 12.0 * ((col * 12.9898 + row * 78.233).sin() * 43758.547).fract().abs();
            let away = ((x - (col + 0.5) * ACROSS).hypot(y - (row + 0.5) * ACROSS)) - radius;
            CLEAR + ((CLOUD - CLEAR) as f32 * (0.5 - away).clamp(0.0, 1.0)) as u16
        }
    }

    /// The mean and the worst miss, in pixels, away from the edges.
    fn missed(drift: &Drift, moved: [f32; 2]) -> [f64; 2] {
        let flow = &drift.flows[0];
        let ([cols, rows], corner, pixel) = (flow.ground.size(), flow.ground.corner(), flow.ground.pixel());
        let (mut sum, mut worst, mut count) = (0.0, 0.0_f64, 0.0);
        for (c, r) in (60..cols - 60).step_by(20).flat_map(|c| (60..rows - 60).step_by(20).map(move |r| (c, r))) {
            let found = flow.at([corner[0] + c as f64 * pixel[0], corner[1] + r as f64 * pixel[1]]);
            let off = (found[0] / pixel[0] - moved[0] as f64).hypot(found[1] / pixel[1] - moved[1] as f64);
            (sum, worst, count) = (sum + off, worst.max(off), count + 1.0);
        }
        [sum / count, worst]
    }

    #[test]
    fn clouds_that_all_move_one_way_are_found_to() {
        for (kind, moved) in [(Kind::Infrared, [3.0, -2.0]), (Kind::WaterVapor, [-9.0, 5.0]), (Kind::Visible, [14.0, 6.0])] {
            let plan = plan(kind);
            let drift = Drift::between(&picture(0, &plan, puffs([0.0; 2])), &picture(5, &plan, puffs(moved))).unwrap();
            let [mean, worst] = missed(&drift, moved);
            assert!(mean < 0.25 && worst < 1.5, "{kind:?}: {mean} {worst}");
        }
    }

    /// Where a row of pixels goes from clear to cloud or back.
    fn edges(codes: &[f32]) -> Vec<f32> {
        let middle = (CLEAR + CLOUD) as f32 / 2.0;
        (1..codes.len()).filter(|&i| (codes[i - 1] < middle) != (codes[i] < middle)).map(|i| i as f32).collect()
    }

    #[test]
    fn halfway_between_two_pictures_a_cloud_is_halfway_along_with_one_edge() {
        const MOVED: f32 = 24.0;
        let plan = plan(Kind::Visible);
        let (from, to) = (picture(0, &plan, puffs([0.0; 2])), picture(5, &plan, puffs([MOVED, 0.0])));
        let drift = Arc::new(Drift::between(&from, &to).unwrap());
        let Ground::Sky(window) = from.sheets[0].ground else { panic!("a satellite's") };
        let row = |shown: Shown<'_>| -> Vec<f32> {
            let place = |c: usize| goes::place_at(window, [c as f64 + 0.5, 330.5]);
            (100..700).map(|c| shown.layer(Layer::Main, place(c)) as f32).collect()
        };
        let first = edges(&row(Shown { picture: &from, onward: None }));
        for share in [0.25, 0.5, 0.75] {
            let codes = row(Shown { picture: &from, onward: Some(Onward { to: &to, drift: &drift, share }) });
            let now = edges(&codes);
            assert!(now.len().abs_diff(first.len()) <= 1, "{share}: {first:?} {now:?}");
            for edge in first.iter().map(|e| e + MOVED * share).filter(|e| (30.0..570.0).contains(e)) {
                assert!(now.iter().any(|n| (n - edge).abs() <= 1.5), "{share}: {edge} {now:?}");
            }
            // Two half-clouds would leave much of the row neither clear nor cloud.
            let between = codes.iter().filter(|c| (CLEAR as f32 + 25.0..CLOUD as f32 - 25.0).contains(*c)).count();
            assert!(between <= now.len() * 4, "{share}: {between} of {}", codes.len());
        }
    }

    #[test]
    fn still_ground_stays_still_and_nothing_known_moves_nothing() {
        let plan = plan(Kind::Infrared);
        let of = |minute, codes: &dyn Fn(f32, f32) -> u16| picture(minute, &plan, codes);
        let [mean, worst] = missed(&Drift::between(&of(0, &puffs([0.0; 2])), &of(5, &puffs([0.0; 2]))).unwrap(), [0.0; 2]);
        assert!(mean < 0.01 && worst < 0.05);
        for codes in [NO_DATA, DARK, CLEAR] {
            let drift = Drift::between(&of(0, &|_, _| codes), &of(5, &|_, _| codes)).unwrap();
            assert!(drift.flows[0].moves.iter().all(|m| *m == [0.0; 2]), "{codes}");
        }
    }

    #[test]
    fn a_cloud_that_is_new_comes_in_where_it_is_and_nothing_goes_faster_than_a_jet_stream() {
        let plan = plan(Kind::Infrared);
        let pixels = |drift: &Drift| {
            let pixel = drift.flows[0].ground.pixel();
            let mut far: Vec<f64> = drift.flows[0].moves.iter().map(|m| (m[0] as f64 / pixel[0]).hypot(m[1] as f64 / pixel[1])).collect();
            far.sort_by(f64::total_cmp);
            [far[far.len() / 2], far[far.len() - 1]]
        };
        for radius in [10.0, 25.0, 60.0] {
            let new = |x: f32, y: f32| if (x - 250.0).hypot(y - 130.0) < radius { CLOUD } else { CLEAR };
            let drift = Drift::between(&picture(0, &plan, |_, _| CLEAR), &picture(5, &plan, new)).unwrap();
            // Over the cloud and just around it. What clear sky does further off can't be seen.
            let (flow, around) = (&drift.flows[0], radius as i32 + 6);
            let (corner, pixel) = (flow.ground.corner(), flow.ground.pixel());
            let far = |x: i32, y: i32| {
                let found = flow.at([corner[0] + (250 + x) as f64 * pixel[0], corner[1] + (130 + y) as f64 * pixel[1]]);
                (found[0] / pixel[0]).hypot(found[1] / pixel[1])
            };
            let most = (-around..=around)
                .flat_map(|x| (-around..=around).map(move |y| (x, y)))
                .filter(|(x, y)| x * x + y * y <= around * around)
                .map(|(x, y)| far(x, y))
                .fold(0.0, f64::max);
            println!("{radius}: {most}");
            assert!(most < 3.0, "{radius}: {most}");
        }
        // Skies with nothing in common.
        let other = |x: f32, y: f32| puffs([0.0; 2])(y * 0.7 + 31.0, x * 1.3 + 17.0);
        let [middle, most] = pixels(&Drift::between(&picture(0, &plan, puffs([0.0; 2])), &picture(5, &plan, other)).unwrap());
        // In five minutes: 36 km, over pixels of 2.
        assert!(middle < 3.0 && most < 18.5, "{middle} {most}");
    }

    #[test]
    fn pictures_of_other_ground_or_another_kind_are_never_joined() {
        let (here, vapor) = (plan(Kind::Infrared), plan(Kind::WaterVapor));
        let beside = Plan::around(over(40.0, -100.0, 16.0), SIZE, Kind::Infrared, true, &[]).unwrap();
        let clear = |minute, plan: &Plan| picture(minute, plan, |_, _| CLEAR);
        for other in [&vapor, &beside] {
            assert!(Drift::between(&clear(0, &here), &clear(5, other)).is_none());
        }
        let drift = Drift::between(&clear(0, &here), &clear(5, &here)).unwrap();
        assert!(drift.joins(&clear(0, &here), &clear(5, &here)));
        assert!(!drift.joins(&clear(0, &here), &clear(10, &here)) && !drift.joins(&clear(0, &vapor), &clear(5, &vapor)));
    }
}
