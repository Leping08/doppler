//! Measures rotation: a couplet of winds toward and away from the radar, side by side.
//!
//! Rotational velocity is half the difference between a couplet's strongest inbound and outbound
//! gates. Both products of velocity give the same number, because the storm's motion always comes
//! off first. Across a couplet the beam's direction changes a little, so a motion left in would add
//! a small difference that isn't rotation.

use std::cell::RefCell;
use std::f64::consts::TAU;
use std::sync::{Arc, Weak};

use crate::State;
use crate::geo::{self, Point};
use crate::motion::Motion;
use crate::palette::Moment;
use crate::sweep::{Format, Scan, Sweep};

/// How far from the chosen point a couplet's middle may be.
pub const REACH_M: f64 = 6_000.0;
/// Closer to the radar than this, buildings, trees and traffic return winds of their own.
pub const NEAREST_M: f64 = 8_000.0;
/// The furthest apart a couplet's peaks may be, and how far their ranges may differ.
const APART_M: f64 = 6_000.0;
const RANGE_SLIP_M: f64 = 1_000.0;
/// The widest angle a couplet may fill, in radians. Close in, wider ones can't be told from a wind.
const WIDEST: f64 = 0.5;
/// The slowest rotation worth reporting, in metres per second: turbulence reaches about this.
const SLOWEST: f64 = 10.0;
/// Faster than these radars have seen in any storm: the unfolding has gone wrong.
const FASTEST: f64 = 100.0;
/// The most a peak may usually change from one gate to the next, in metres per second, and as a
/// share of the couplet's speed. Beyond either it's noise.
const ROUGHEST: f32 = 6.0;
const ROUGHEST_SHARE: f32 = 0.33;
/// A steady wind looks stronger along some beams than others. A couplet has to beat what one of
/// this speed, in metres per second, would do.
const WIND: f64 = 50.0;
/// Echoes needed to tell: this many, and this much of the area.
const FEWEST_ECHOES: usize = 30;
const LEAST_COVER: f64 = 0.25;
/// Rows looked at beyond a peak, for one the scan hasn't filled in.
const EDGE_ROWS: usize = 3;
/// The block of gates around a peak that tells wind from noise. A few would pass by chance.
const BLOCK_ROWS: usize = 2;
const BLOCK_GATES: usize = 4;
/// How much of that block needs an echo. What's left of ground clutter is patchier than rain.
const BLOCK_COVER: f32 = 0.6;
/// How much of the block nearest a peak has to go at least half its way from the couplet's middle.
/// Tuned on archived scans: tornadoes reach this, and wind scattered by noise doesn't.
const PEAK_COVER: f32 = 0.4;
/// How much of a couplet's step has to lie to each side of the wind around it.
const LEAST_SIDE: f32 = 0.1;

/// Rain and snow correlate above 0.95, and wet hail seldom gets below this.
const LOW_CORRELATION: f32 = 0.8;
/// Without a strong echo, less than this is birds, insects or ground clutter. A tornado's debris
/// can get this low, but returns a strong one.
const NOT_WEATHER: f32 = 0.6;
const DEBRIS_ECHO_DBZ: f32 = 35.0;
/// Weak echoes correlate poorly through noise alone, and birds and insects seldom return this much.
const STRONG_ECHO_DBZ: f32 = 30.0;
/// Clear air and sea return less than this. Their velocities wander enough to pass for rotation.
const WEAKEST_ECHO_DBZ: f32 = 5.0;

/// A place as the radar sees it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    pub ground_m: f64,
    pub bearing: f64,
}

impl Spot {
    fn away_m(self, other: Spot) -> f64 {
        let turn = (self.bearing - other.bearing).to_radians().cos();
        (self.ground_m.powi(2) + other.ground_m.powi(2) - 2.0 * self.ground_m * other.ground_m * turn).max(0.0).sqrt()
    }

    fn halfway(self, other: Spot) -> Spot {
        let turn = (other.bearing - self.bearing + 180.0).rem_euclid(360.0) - 180.0;
        Spot { ground_m: (self.ground_m + other.ground_m) / 2.0, bearing: (self.bearing + turn / 2.0).rem_euclid(360.0) }
    }

    /// Where something here will be after `seconds`, moving in metres per second east and north.
    fn moved(self, [east, north]: [f32; 2], seconds: f64) -> Spot {
        let (s, c) = self.bearing.to_radians().sin_cos();
        let [x, y] = [self.ground_m * s + east as f64 * seconds, self.ground_m * c + north as f64 * seconds];
        Spot { ground_m: x.hypot(y), bearing: geo::bearing(x, y) }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Couplet {
    pub inbound: Spot,
    pub outbound: Spot,
    /// Half the difference between the two, in metres per second.
    pub speed: f32,
    /// Between the two peaks.
    pub apart_m: f64,
    /// How wide one row is here: distances are known no better than this.
    pub row_m: f64,
    /// Turning anticlockwise seen from above, as most storms do north of the equator.
    pub cyclonic: bool,
    /// Either peak was wrapped at the radar's limit, so the speed rests on unfolding it correctly.
    pub unfolded: bool,
    /// When the peaks were scanned, in Unix milliseconds.
    pub ms: i64,
}

impl Couplet {
    /// Halfway between its peaks.
    pub fn middle(&self) -> Spot {
        self.inbound.halfway(self.outbound)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Reading {
    Couplet(Couplet),
    /// Enough echoes, but none that make a believable couplet.
    Nothing,
    /// Or echoes too weak to trust.
    TooFewEchoes,
    /// Some of the area is nearer the radar than [`NEAREST_M`].
    TooClose,
    /// The radar hasn't finished scanning here, so a couplet could be cut off or missed.
    Unfinished,
}

/// The strongest believable couplet near a spot, in a scan that began at `start_ms`. `motion` is
/// the storm's, in metres per second east and north.
pub fn find(sweep: &Sweep, start_ms: i64, motion: [f32; 2], at: Spot) -> Reading {
    let patch = Patch::new(sweep, start_ms, motion, at);
    let inside = patch.inside.iter().filter(|&&inside| inside).count();
    let mut echoes: Vec<f32> = patch.values.iter().zip(&patch.inside).filter(|(_, inside)| **inside).filter_map(|(v, _)| *v).collect();
    let unfinished = (0..patch.rows).any(|row| !patch.scanned[row]);
    if echoes.len() < FEWEST_ECHOES || (echoes.len() as f64) < LEAST_COVER * inside as f64 {
        return if unfinished { Reading::Unfinished } else { Reading::TooFewEchoes };
    }
    let around = median(&mut echoes).expect("counted above");
    match patch.strongest(around, at, NEAREST_M) {
        Some(pair) if patch.is_cut_off(pair) => Reading::Unfinished,
        Some(pair) if patch.runs_inside(pair, around, at) => Reading::TooClose,
        Some(pair) => Reading::Couplet(patch.couplet(pair)),
        None if unfinished => Reading::Unfinished,
        None if at.ground_m - REACH_M < NEAREST_M => Reading::TooClose,
        None => Reading::Nothing,
    }
}

/// The typical value within `radius_m` of a spot, if enough gates there hold an echo.
fn typical(sweep: &Sweep, at: Spot, radius_m: f64) -> Option<f32> {
    const FEWEST: usize = 3;
    let f = &sweep.format;
    let gates: Vec<(usize, f64)> = (0..f.gates).map(|g| (g, sweep.gate_ground_m(g))).filter(|(_, m)| (m - at.ground_m).abs() <= radius_m).collect();
    let mut values = Vec::new();
    for row in 0..f.rows {
        let bearing = azimuth(f, row);
        let near = gates.iter().filter(|(_, ground_m)| Spot { ground_m: *ground_m, bearing }.away_m(at) <= radius_m);
        values.extend(near.filter_map(|(gate, _)| sweep.gate(row, *gate)));
    }
    if values.len() < FEWEST { None } else { median(&mut values) }
}

fn median(values: &mut [f32]) -> Option<f32> {
    let middle = values.len() / 2;
    (!values.is_empty()).then(|| *values.select_nth_unstable_by(middle, f32::total_cmp).1)
}

/// The middle of a row, in degrees.
fn azimuth(f: &Format, row: usize) -> f64 {
    (row as f64 + 0.5) * 360.0 / f.rows as f64
}

/// Two gates of a patch, as row and gate. The first is further left, seen from the radar.
type Pair = [(usize, usize); 2];

/// The part of a sweep around a spot, cut out so that north is no longer an edge.
struct Patch<'a> {
    sweep: &'a Sweep,
    first_row: usize,
    first_gate: usize,
    rows: usize,
    gates: usize,
    /// Radians from one row to the next.
    turn: f64,
    /// Whether each row belongs with the others, rather than being empty or left from the last scan.
    scanned: Vec<bool>,
    ground_m: Vec<f64>,
    /// Velocities less the storm's motion.
    values: Vec<Option<f32>>,
    /// The middle one of each gate and those either side of it along the beam, so that one bad gate
    /// is never a peak.
    steady: Vec<Option<f32>>,
    inside: Vec<bool>,
    /// Around each gate that could be a peak, how rough the wind is. Infinite for the rest.
    rough: Vec<f32>,
}

impl<'a> Patch<'a> {
    fn new(sweep: &'a Sweep, start_ms: i64, [east, north]: [f32; 2], at: Spot) -> Self {
        let f = &sweep.format;
        let turn = TAU / f.rows as f64;
        // A couplet in the middle of this can have a peak half its width beyond.
        let reach = REACH_M + APART_M / 2.0;
        let margin = reach + BLOCK_GATES as f64 * f.gate_m as f64;
        let mut near = (0..f.gates).filter(|&g| (sweep.gate_ground_m(g) - at.ground_m).abs() <= margin);
        let first_gate = near.next().unwrap_or(0);
        let gates = near.next_back().map_or(0, |last| last + 1 - first_gate);
        let half = if at.ground_m > reach { ((reach / at.ground_m).asin() / turn).ceil() as usize + EDGE_ROWS } else { f.rows };
        let half = half.min((f.rows - 1) / 2);
        let (rows, first_row) = (2 * half + 1, (sweep.row_at(at.bearing) + f.rows - half) % f.rows);

        // Until the radar comes round again, all of them can be from the last scan: they still
        // belong together.
        let row = |i: usize| (first_row + i) % f.rows;
        let begun = (0..rows).any(|i| sweep.scanned_since(row(i), start_ms));
        let scanned: Vec<bool> = (0..rows).map(|i| sweep.row_ms(row(i)) > 0 && (!begun || sweep.scanned_since(row(i), start_ms))).collect();
        let ground_m: Vec<f64> = (0..gates).map(|g| sweep.gate_ground_m(first_gate + g)).collect();
        let (mut values, mut away) = (Vec::with_capacity(rows * gates), Vec::with_capacity(rows * gates));
        for (i, &scanned) in scanned.iter().enumerate() {
            let bearing = azimuth(f, row(i));
            let (s, c) = bearing.to_radians().sin_cos();
            let along = east * s as f32 + north * c as f32;
            for (g, &ground_m) in ground_m.iter().enumerate() {
                values.push(sweep.gate(row(i), first_gate + g).filter(|_| scanned).map(|v| v - along));
                away.push(Spot { ground_m, bearing }.away_m(at));
            }
        }
        let steady = |at: usize| {
            let gate = at % gates;
            if gate == 0 || gate + 1 == gates {
                return None;
            }
            let [a, b, c] = [values[at - 1]?, values[at]?, values[at + 1]?];
            Some(a.max(b).min(a.min(b).max(c)))
        };
        let steady = (0..values.len()).map(steady).collect();
        let inside = away.iter().map(|&m| m <= REACH_M).collect();
        let mut patch = Self { sweep, first_row, first_gate, rows, gates, turn, scanned, ground_m, values, steady, inside, rough: Vec::new() };
        // Once for each gate, not for every pair it could be in.
        let could = |at: usize| away[at] <= reach && patch.steady[at].is_some() && patch.ground_m[at % gates] >= NEAREST_M - RANGE_SLIP_M;
        patch.rough = (0..rows * gates).map(|at| if could(at) { patch.roughness(at / gates, at % gates) } else { f32::INFINITY }).collect();
        patch
    }

    fn steady(&self, row: usize, gate: usize) -> Option<f32> {
        self.steady[row * self.gates + gate]
    }

    /// The believable pair that differs most, with its middle in reach of `at` and neither peak
    /// closer to the radar than `nearest`. `around` is the velocity typical of the area.
    fn strongest(&self, around: f32, at: Spot, nearest: f64) -> Option<Pair> {
        let slip = (RANGE_SLIP_M / self.sweep.format.gate_m as f64) as usize;
        let peak =
            |row: usize, gate: usize| self.steady(row, gate).filter(|_| self.rough[row * self.gates + gate] < ROUGHEST && self.ground_m[gate] >= nearest);
        let in_reach = |[a, b]: Pair| self.spot(a).halfway(self.spot(b)).away_m(at) <= REACH_M;
        let (mut best, mut most) = (None, 0.0);
        for (row, gate) in (0..self.rows).flat_map(|row| (0..self.gates).map(move |gate| (row, gate))) {
            let Some(a) = peak(row, gate) else { continue };
            for by in 1..self.rows - row {
                let (angle, across) = (by as f64 * self.turn, by as f64 * self.turn * self.ground_m[gate]);
                if angle > WIDEST || across > APART_M {
                    break;
                }
                let least = SLOWEST + WIND * angle / 2.0;
                for other in gate.saturating_sub(slip)..=(gate + slip).min(self.gates - 1) {
                    let Some(b) = peak(row + by, other) else { continue };
                    let speed = (b - a).abs() as f64 / 2.0;
                    let along = (self.ground_m[other] - self.ground_m[gate]).abs();
                    let pair = [(row, gate), (row + by, other)];
                    if speed > most
                        && (least..FASTEST).contains(&speed)
                        && along <= across
                        && along.hypot(across) <= APART_M
                        && in_reach(pair)
                        && self.is_believable(pair, a, b, around)
                    {
                        (best, most) = (Some(pair), speed);
                    }
                }
            }
        }
        best
    }

    fn is_believable(&self, [(left, near), (right, far)]: Pair, a: f32, b: f32, around: f32) -> bool {
        let step = b - a;
        // Rotation shows across the beam: at each peak's own range, most of the step is there
        // between the two rows. A wind that only spreads out along the beam has none.
        let across = |gate| Some((self.steady(right, gate)? - self.steady(left, gate)?) / step);
        if [near, far].into_iter().any(|gate| across(gate).is_none_or(|share| share < 0.5)) {
            return false;
        }
        // One side has to be inbound and the other outbound of the wind around them. A jet, a burst
        // or a badly unfolded patch stands out to one side only.
        if [around - a, b - around].into_iter().any(|side| side / step < LEAST_SIDE) {
            return false;
        }
        let middle = (a + b) / 2.0;
        // A front crossing the beam at a slant has both peaks along each row too. In a vortex, the
        // wind on either side blows only one way.
        let apart = (self.ground_m[far] - self.ground_m[near]).hypot((right - left) as f64 * self.turn * self.ground_m[near]);
        let swings = |row: usize, gate: usize, opposite: f32| {
            let along = (0..self.gates).filter(|&g| (self.ground_m[g] - self.ground_m[gate]).abs() <= apart);
            along.filter_map(|g| self.steady(row, g)).any(|v| (v - middle) / (opposite - middle) >= 0.5)
        };
        if swings(left, near, b) && swings(right, far, a) {
            return false;
        }
        [((left, near), a), ((right, far), b)].into_iter().all(|((row, gate), peak)| {
            // The beam is wider than a row, so a real peak also shows in one beside it.
            let beside = [row.checked_sub(1), Some(row + 1).filter(|&r| r < self.rows)];
            let agrees = |row| self.steady(row, gate).is_some_and(|v| (v - middle) / (peak - middle) >= 0.3);
            beside.into_iter().flatten().any(agrees)
                && self.rough[row * self.gates + gate] < ROUGHEST_SHARE * step.abs() / 2.0
                && self.support(row, gate, (left + right) as f32 / 2.0, middle, peak) >= PEAK_COVER
        })
    }

    /// How much of the block around a peak goes at least half its way from the middle. Noise leaves
    /// a peak with little around it that agrees. Rows on the other peak's side of `between` don't
    /// count: far from the radar, a tight couplet is only a few rows wide.
    fn support(&self, row: usize, gate: usize, between: f32, middle: f32, peak: f32) -> f32 {
        let gates = gate.saturating_sub(BLOCK_GATES - 1)..(gate + BLOCK_GATES).min(self.gates);
        let rows = row.saturating_sub(BLOCK_ROWS)..(row + BLOCK_ROWS + 1).min(self.rows);
        let rows = rows.filter(|&r| (r as f32 - between) * (row as f32 - between) > 0.0);
        let all = rows.clone().count() * gates.len();
        let agrees = |at: usize| self.values[at].is_some_and(|v| (v - middle) / (peak - middle) >= 0.5);
        rows.flat_map(|row| gates.clone().map(move |gate| row * self.gates + gate)).filter(|&at| agrees(at)).count() as f32 / all as f32
    }

    /// The usual difference from one gate to the next along the beam around a peak: small in wind,
    /// large in noise, and beyond telling where echoes are patchy.
    fn roughness(&self, row: usize, gate: usize) -> f32 {
        let gates = gate.saturating_sub(BLOCK_GATES)..(gate + BLOCK_GATES).min(self.gates - 1);
        let rows = row.saturating_sub(BLOCK_ROWS)..(row + BLOCK_ROWS + 1).min(self.rows);
        let step = |at: usize| Some((self.values[at + 1]? - self.values[at]?).abs());
        let least = (rows.len() * gates.len()) as f32 * BLOCK_COVER;
        let mut steps: Vec<f32> = rows.flat_map(|row| gates.clone().filter_map(move |gate| step(row * self.gates + gate))).collect();
        median(&mut steps).filter(|_| steps.len() as f32 >= least).unwrap_or(f32::INFINITY)
    }

    /// Whether the scan leaves off just outside a pair, where a stronger peak could be.
    fn is_cut_off(&self, [(left, _), (right, _)]: Pair) -> bool {
        let beyond = (left.saturating_sub(EDGE_ROWS)..left).chain(right + 1..(right + 1 + EDGE_ROWS).min(self.rows));
        beyond.into_iter().any(|row| !self.scanned[row])
    }

    /// Whether a pair is only the edge of a stronger one, with a peak too near the radar to trust.
    fn runs_inside(&self, pair: Pair, around: f32, at: Spot) -> bool {
        let nearest = |pair: Pair| pair.into_iter().map(|(_, gate)| self.ground_m[gate]).fold(f64::INFINITY, f64::min);
        nearest(pair) < NEAREST_M + RANGE_SLIP_M && self.strongest(around, at, NEAREST_M - RANGE_SLIP_M).is_some_and(|pair| nearest(pair) < NEAREST_M)
    }

    fn spot(&self, (row, gate): (usize, usize)) -> Spot {
        let f = &self.sweep.format;
        Spot { ground_m: self.ground_m[gate], bearing: azimuth(f, (self.first_row + row) % f.rows) }
    }

    fn couplet(&self, pair: Pair) -> Couplet {
        let f = &self.sweep.format;
        let row = |i: usize| (self.first_row + i) % f.rows;
        let spot = |peak| self.spot(peak);
        let value = |(i, gate)| self.steady(i, gate).expect("a peak has a value");
        let [left, right] = pair;
        let step = value(right) - value(left);
        let cyclonic = step > 0.0;
        let (inbound, outbound) = if cyclonic { (spot(left), spot(right)) } else { (spot(right), spot(left)) };
        let wrapped = |(i, gate): (usize, usize)| (gate - 1..=gate + 1).any(|g| self.sweep.was_unfolded(row(i), self.first_gate + g));
        // A row that borrowed its radial reads early; the row it came from has the true time.
        let times = (left.0.saturating_sub(1)..(right.0 + 2).min(self.rows)).filter(|&i| self.scanned[i]).map(|i| self.sweep.row_ms(row(i)));
        Couplet {
            inbound,
            outbound,
            speed: step.abs() / 2.0,
            apart_m: inbound.away_m(outbound),
            row_m: self.turn * (inbound.ground_m + outbound.ground_m) / 2.0,
            cyclonic,
            unfolded: pair.into_iter().any(wrapped),
            ms: times.max().unwrap_or(0),
        }
    }
}

/// What the meter's card says.
#[derive(Clone, Copy, Debug)]
pub struct Report {
    pub reading: Reading,
    /// The correlation coefficient around the couplet, if the same scan has it.
    pub correlation: Option<f32>,
    /// It's low, and the echo there is strong enough for that to mean something.
    pub low_correlation: bool,
}

/// The rotation meter, and the ground it was last pointed at.
#[derive(Default)]
pub struct Meter {
    pub at: Option<Point>,
    /// The last report and what it was made from. The view asks every frame, but only a new sweep
    /// or motion can change the answer.
    last: RefCell<Option<(Source, Report)>>,
}

/// Weak, so that it doesn't keep a sweep's texture on the GPU.
type Source = ([Weak<Sweep>; Moment::COUNT], [f32; 2]);

impl Meter {
    pub fn at(at: Point) -> Self {
        Self { at: Some(at), last: RefCell::default() }
    }

    /// Measures at the chosen point, in a scan from a radar at `site`.
    pub fn read(&self, site: Point, scan: &Scan, motion: [f32; 2]) -> Option<Report> {
        let at = self.at?;
        let sweeps = scan.sweeps.each_ref().map(|s| s.as_ref().map_or_else(Weak::new, Arc::downgrade));
        let mut last = self.last.borrow_mut();
        let same = |(before, moving): &Source| *moving == motion && before.iter().zip(&sweeps).all(|(a, b)| a.ptr_eq(b));
        if let Some((_, report)) = last.as_ref().filter(|(source, _)| same(source)) {
            return Some(*report);
        }
        let (ground_m, bearing) = geo::distance_bearing(site, at);
        let report = report(scan, motion, Spot { ground_m, bearing });
        *last = Some(((sweeps, motion), report));
        Some(report)
    }
}

fn report(scan: &Scan, motion: [f32; 2], at: Spot) -> Report {
    let blank = |reading| Report { reading, correlation: None, low_correlation: false };
    let Some(velocity) = &scan.sweeps[Moment::Velocity as usize] else { return blank(Reading::Unfinished) };
    let reading = find(velocity, scan.start_ms, motion, at);
    let Reading::Couplet(couplet) = reading else { return blank(reading) };
    let middle = couplet.middle();
    // At least a few gates, and no wider than the core of a broad couplet.
    let radius_m = (couplet.apart_m / 2.0).max(couplet.row_m).clamp(750.0, 1_500.0);
    // A pass measures these before velocity, so they can be a scan ahead of it.
    let fresh = |s: &Sweep| s.scanned_since(s.row_at(middle.bearing), scan.start_ms);
    let there = |moment: Moment| {
        let sweep = scan.sweeps[moment as usize].as_ref()?;
        if fresh(sweep) == fresh(velocity) { typical(sweep, middle, radius_m) } else { None }
    };
    let dbz = there(Moment::Reflectivity);
    // Without an echo to go with it, a couplet can't be told from noise.
    let Some(reflectivity) = &scan.sweeps[Moment::Reflectivity as usize] else { return blank(Reading::Unfinished) };
    let echo = dbz.or_else(|| {
        let ms = reflectivity.row_ms(reflectivity.row_at(middle.bearing));
        let since = (ms - couplet.ms) as f64 / 1000.0;
        // The storm has moved on by the scan ahead, to about here.
        if ms == 0 || fresh(reflectivity) == fresh(velocity) { None } else { typical(reflectivity, middle.moved(motion, since), 2.0 * radius_m) }
    });
    let correlation = there(Moment::Correlation);
    let not_weather = correlation.is_some_and(|cc| cc < NOT_WEATHER) && echo.is_some_and(|dbz| dbz < DEBRIS_ECHO_DBZ);
    if not_weather || echo.is_none_or(|dbz| dbz < WEAKEST_ECHO_DBZ) {
        return blank(Reading::TooFewEchoes);
    }
    let strong = dbz.is_some_and(|dbz| dbz >= STRONG_ECHO_DBZ);
    Report { reading, correlation, low_correlation: strong && correlation.is_some_and(|cc| cc < LOW_CORRELATION) }
}

/// A made-up storm with a couplet at a spot, for scenes.
pub fn example(at: Spot, ms: i64) -> Scan {
    let velocity = Format { rows: 720, gates: 600, first_gate_m: 2125.0, gate_m: 250.0, scale: 2.0, offset: 129.0, interval: 106.0 };
    let dbz = Format { offset: 66.0, interval: 0.0, ..velocity };
    let ratio = Format { scale: 300.0, offset: -60.5, ..dbz };
    let sweep = |moment, format, value: &dyn Fn(f64, f64) -> Option<f64>| {
        let bare = Sweep::new(moment, format);
        let place = |row, gate| {
            let turn = (azimuth(&format, row) - at.bearing).to_radians();
            let ground_m = bare.gate_ground_m(gate);
            // Kilometres right of the couplet, and beyond it.
            value(ground_m * turn.sin() / 1000.0, (ground_m * turn.cos() - at.ground_m) / 1000.0).map(|v| v as f32)
        };
        Some(Arc::new(Sweep::made_up(moment, format, |_| ms, place)))
    };
    let bell = |across: f64, along: f64, size: f64| (-(across * across + along * along) / (2.0 * size * size)).exp();
    let storm = move |x: f64, y: f64| 58.0 * bell(x / 1.5 + 3.0, y - 9.0, 8.0) + 30.0 * bell(x, y, 2.2);
    let echo = move |x: f64, y: f64| storm(x, y) > 14.0;
    let wind = move |x: f64, y: f64| 9.0 + 0.3 * x + 36.0 * x * bell(x, y, 1.0) * 0.5f64.exp();
    Scan {
        // After any real scan, so that it stays the newest.
        id: (u64::MAX, 0),
        tilt: 0.5,
        start_ms: ms,
        sweeps: [
            sweep(Moment::Reflectivity, dbz, &|x, y| echo(x, y).then(|| storm(x, y))),
            sweep(Moment::Velocity, velocity, &|x, y| echo(x, y).then(|| wind(x, y))),
            sweep(Moment::Correlation, ratio, &|x, y| echo(x, y).then(|| 0.985 - 0.33 * bell(x, y, 1.2))),
            None,
            None,
        ],
    }
}

impl State {
    /// The rotation meter, if it's in use. The national picture has no velocities, so over that it
    /// only waits for the radar to come back.
    pub fn metering(&self) -> Option<&Meter> {
        self.rotation.as_ref().filter(|_| !self.national)
    }

    /// Turns the rotation meter on, over a product that shows rotation, or off.
    pub fn toggle_rotation(&mut self) {
        if self.metering().is_some() {
            self.rotation = None;
            return;
        }
        self.end_tools();
        self.show_velocity();
        self.rotation = Some(Meter::default());
    }

    /// What the rotation meter makes of the scan on show, and where it's pointed.
    pub fn rotation_report(&self) -> Option<(Point, Report)> {
        let meter = self.metering()?;
        let motion = self.storm_motion().map_or([0.0; 2], Motion::velocity);
        Some((meter.at?, meter.read(self.site.at, self.scan()?, motion)?))
    }

    /// How high above the radar the velocities on show were measured, this far out.
    pub fn sweep_height_m(&self, ground_m: f64) -> Option<f64> {
        Some(self.scan()?.sweeps[Moment::Velocity as usize].as_ref()?.beam_height_m(ground_m))
    }

    /// The gates the meter measured between, inbound first.
    pub fn couplet(&self) -> Option<[Point; 2]> {
        let Reading::Couplet(c) = self.rotation_report()?.1.reading else { return None };
        Some([c.inbound, c.outbound].map(|spot| geo::destination(self.site.at, spot.ground_m, spot.bearing)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palette::Product;

    const NOW: i64 = 1_700_000_000_000;
    const BEFORE: i64 = NOW - 300_000;
    const FORMAT: Format = Format { rows: 720, gates: 400, first_gate_m: 2125.0, gate_m: 250.0, scale: 2.0, offset: 129.0, interval: 126.0 };

    /// Velocities by kilometres right of a spot and beyond it, seen from the radar.
    fn sweep(at: Spot, scanned: impl Fn(usize) -> i64, value: impl Fn(f64, f64) -> Option<f64>) -> Sweep {
        by_gate(scanned, |row, _, ground_m| {
            let turn = (azimuth(&FORMAT, row) - at.bearing).to_radians();
            value(ground_m * turn.sin() / 1000.0, (ground_m * turn.cos() - at.ground_m) / 1000.0)
        })
    }

    fn by_gate(scanned: impl Fn(usize) -> i64, value: impl Fn(usize, usize, f64) -> Option<f64>) -> Sweep {
        let bare = Sweep::new(Moment::Velocity, FORMAT);
        Sweep::made_up(Moment::Velocity, FORMAT, scanned, |row, gate| value(row, gate, bare.gate_ground_m(gate)).map(|v| v as f32))
    }

    /// A vortex whose fastest wind, `speed`, is a kilometre from its centre. Positive is cyclonic.
    fn vortex(speed: f64) -> impl Fn(f64, f64) -> f64 {
        move |x, y| speed * x * (0.5 - (x * x + y * y) / 2.0).exp()
    }

    fn look(sweep: &Sweep, at: Spot) -> Reading {
        find(sweep, NOW, [0.0; 2], at)
    }

    fn measured(reading: Reading) -> Couplet {
        let Reading::Couplet(couplet) = reading else { panic!("{reading:?}") };
        couplet
    }

    /// Rows here are 350 m apart and codes half a metre per second, so a peak can fall between them.
    fn close(speed: f32, to: f32) -> bool {
        (speed - to).abs() < 1.5
    }

    const SPOT: Spot = Spot { ground_m: 40_000.0, bearing: 137.0 };

    #[test]
    fn a_couplet_gives_its_speed_width_place_and_sense() {
        for (speed, cyclonic) in [(28.0, true), (-28.0, false)] {
            let wind = vortex(speed);
            let couplet = measured(look(&sweep(SPOT, |_| NOW, |x, y| Some(wind(x, y))), SPOT));
            assert!(close(couplet.speed, 28.0), "{}", couplet.speed);
            assert!((couplet.apart_m - 2_000.0).abs() < 400.0, "{}", couplet.apart_m);
            assert!(couplet.middle().away_m(SPOT) < 400.0);
            assert_eq!((couplet.cyclonic, couplet.unfolded, couplet.ms), (cyclonic, false, NOW));
            // Seen from the radar, a cyclonic one is inbound on the left.
            assert_eq!(couplet.inbound.bearing < couplet.outbound.bearing, cyclonic);
        }
    }

    #[test]
    fn a_couplet_is_found_from_a_click_beside_it_but_not_from_far_off() {
        let wind = vortex(28.0);
        let s = sweep(SPOT, |_| NOW, |x, y| Some(wind(x, y)));
        measured(look(&s, Spot { ground_m: 42_500.0, bearing: 139.0 }));
        assert_eq!(look(&s, Spot { ground_m: 60_000.0, ..SPOT }), Reading::Nothing);
    }

    #[test]
    fn a_couplet_across_north_is_measured_like_any_other() {
        for bearing in [0.0, 0.3, 359.8] {
            let at = Spot { bearing, ..SPOT };
            let wind = vortex(28.0);
            let couplet = measured(look(&sweep(at, |_| NOW, |x, y| Some(wind(x, y))), at));
            assert!(close(couplet.speed, 28.0) && couplet.cyclonic, "{couplet:?}");
            assert!((couplet.apart_m - 2_000.0).abs() < 400.0 && couplet.middle().away_m(at) < 400.0, "{couplet:?}");
        }
    }

    #[test]
    fn a_couplet_past_the_radars_limit_is_measured_once_unfolded() {
        // The limit is 31.5 m/s: the outbound side reaches 55 and comes back wrapped.
        let wind = vortex(35.0);
        let couplet = measured(look(&sweep(SPOT, |_| NOW, |x, y| Some(20.0 + wind(x, y))), SPOT));
        assert!(close(couplet.speed, 35.0), "{}", couplet.speed);
        assert!(couplet.unfolded && couplet.cyclonic);
    }

    #[test]
    fn the_storms_motion_comes_off_and_hardly_changes_the_speed() {
        let (east, north) = (18.0, 12.0);
        let wind = vortex(28.0);
        let s = by_gate(
            |_| NOW,
            |row, _, ground_m| {
                let azimuth = azimuth(&FORMAT, row).to_radians();
                let turn = azimuth - SPOT.bearing.to_radians();
                let (x, y) = (ground_m * turn.sin() / 1000.0, (ground_m * turn.cos() - SPOT.ground_m) / 1000.0);
                Some(wind(x, y) + east * azimuth.sin() + north * azimuth.cos())
            },
        );
        let relative = measured(find(&s, NOW, [east as f32, north as f32], SPOT));
        assert!(close(relative.speed, 28.0), "{}", relative.speed);
        assert!((measured(look(&s, SPOT)).speed - relative.speed).abs() < 1.5);
    }

    #[test]
    fn one_bad_gate_or_radial_is_not_rotation() {
        let (row, gate) = (274, 151);
        let spot = Spot { ground_m: 39_800.0, bearing: 137.25 };
        let gate_only = by_gate(|_| NOW, |r, g, _| Some(if (r, g) == (row, gate) { -30.0 } else { 6.0 }));
        assert_eq!(look(&gate_only, spot), Reading::Nothing);
        let two = by_gate(
            |_| NOW,
            |r, g, _| {
                Some(match (r, g) {
                    (274, 151) => -30.0,
                    (276, 151) => 30.0,
                    _ => 0.0,
                })
            },
        );
        assert_eq!(look(&two, spot), Reading::Nothing);
        let radials = by_gate(
            |_| NOW,
            |r, _, _| {
                Some(match r {
                    274 => -25.0,
                    275 => 25.0,
                    _ => 0.0,
                })
            },
        );
        assert_eq!(look(&radials, spot), Reading::Nothing);
    }

    #[test]
    fn a_steady_wind_is_not_rotation_even_close_to_the_radar() {
        for speed in [15.0, 45.0] {
            let s = by_gate(|_| NOW, |row, _, _| Some(speed * (azimuth(&FORMAT, row) - 47.0).to_radians().cos()));
            for (ground_m, says) in [(3_000.0, Reading::TooClose), (12_000.0, Reading::TooClose), (15_000.0, Reading::Nothing), (80_000.0, Reading::Nothing)] {
                for bearing in [0.0, 47.0, 137.0, 200.0] {
                    assert_eq!(look(&s, Spot { ground_m, bearing }), says, "{speed} m/s, {ground_m} m out at {bearing}");
                }
            }
        }
    }

    #[test]
    fn wind_spreading_out_along_the_beam_is_not_rotation() {
        // All round the radar, then a burst with an edge to each side.
        let front = sweep(SPOT, |_| NOW, |_, y| Some(28.0 * y * (0.5 - y * y / 2.0).exp()));
        assert_eq!(look(&front, SPOT), Reading::Nothing);
        let burst = sweep(SPOT, |_| NOW, |x, y| Some(28.0 * y * (0.5 - (x * x + y * y) / 2.0).exp()));
        assert_eq!(look(&burst, SPOT), Reading::Nothing);
    }

    #[test]
    fn a_couplet_beside_the_radar_is_not_measured_nor_denied() {
        let at = Spot { ground_m: 5_000.0, ..SPOT };
        let wind = vortex(28.0);
        assert_eq!(look(&sweep(at, |_| NOW, |x, y| Some(wind(x, y))), at), Reading::TooClose);
    }

    #[test]
    fn a_couplet_is_not_cut_short_by_the_edge_of_the_area() {
        let wind = vortex(28.0);
        let s = sweep(SPOT, |_| NOW, |x, y| Some(wind(x, y)));
        // Clicks to either side, so that the further peak is out of reach but the middle isn't.
        for right_m in [-5_700.0_f64, 5_700.0] {
            let bearing = SPOT.bearing + (right_m / SPOT.ground_m).to_degrees();
            let couplet = measured(look(&s, Spot { bearing, ..SPOT }));
            assert!(close(couplet.speed, 28.0), "{right_m}: {}", couplet.speed);
        }
        // Straddling the ground too near the radar, the part beyond it would read low.
        let at = Spot { ground_m: NEAREST_M - 300.0, ..SPOT };
        let s = sweep(at, |_| NOW, |x, y| Some(wind(x, y)));
        assert_eq!(look(&s, Spot { ground_m: 9_000.0, ..SPOT }), Reading::TooClose);
    }

    #[test]
    fn a_couplet_much_stronger_on_one_side_still_counts() {
        // 5 m/s one way and 45 the other, against the wind around it.
        let s = sweep(SPOT, |_| NOW, |x, y| Some(vortex(if x < 0.0 { 6.5 } else { 45.0 })(x, y)));
        assert!(measured(look(&s, SPOT)).speed > 22.0);
    }

    #[test]
    fn a_tight_couplet_far_out_is_not_denied() {
        // Its peaks are 1.5 km apart, where rows are 520 m.
        let at = Spot { ground_m: 60_000.0, ..SPOT };
        let wind = vortex(28.0);
        let couplet = measured(look(&sweep(at, |_| NOW, |x, y| Some(wind(x / 0.75, y / 0.75))), at));
        assert!(couplet.speed > 24.0, "{}", couplet.speed);
    }

    #[test]
    fn a_few_stray_gates_are_not_a_peak() {
        // Strong enough on both sides, and in two rows, but with calm all round.
        let stray = by_gate(
            |_| NOW,
            |row, gate, _| {
                Some(match (row, gate) {
                    (271 | 272, 150..=152) => -20.0,
                    (276 | 277, 150..=152) => 20.0,
                    _ => 0.0,
                })
            },
        );
        assert_eq!(look(&stray, SPOT), Reading::Nothing);
    }

    #[test]
    fn a_jet_to_one_side_of_the_wind_is_not_rotation() {
        let jet = sweep(SPOT, |_| NOW, |x, y| Some(29.0 * (-(x * x + y * y) / 2.0).exp()));
        assert_eq!(look(&jet, SPOT), Reading::Nothing);
    }

    #[test]
    fn noise_is_not_rotation() {
        for spread in [5.0, 12.0, 20.0, 30.0, 45.0] {
            let mut seed = 7u64;
            let noise: Vec<f64> = (0..FORMAT.rows * FORMAT.gates)
                .map(|_| {
                    seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                    ((seed >> 33) as f64 / (1u64 << 31) as f64 * 2.0 - 1.0) * spread
                })
                .collect();
            let s = by_gate(|_| NOW, |row, gate, _| Some(noise[row * FORMAT.gates + gate]));
            for i in 0..200 {
                let at = Spot { ground_m: 5_000.0 + i as f64 * 480.0, bearing: i as f64 * 37.0 % 360.0 };
                let said = look(&s, at);
                assert!(!matches!(said, Reading::Couplet(_)), "{spread} at {at:?}: {said:?}");
            }
        }
    }

    #[test]
    fn too_few_echoes_give_no_answer() {
        assert_eq!(look(&sweep(SPOT, |_| NOW, |_, _| None), SPOT), Reading::TooFewEchoes);
        let wind = vortex(28.0);
        let speck = sweep(SPOT, |_| NOW, |x, y| (x.hypot(y) < 1.3).then(|| wind(x, y)));
        assert_eq!(look(&speck, SPOT), Reading::TooFewEchoes);
        // Past the last gate, and past anything a radar reaches.
        for ground_m in [130_000.0, 3_000_000.0] {
            assert_eq!(look(&speck, Spot { ground_m, ..SPOT }), Reading::TooFewEchoes);
        }
    }

    #[test]
    fn missing_radials_are_never_read_as_no_rotation() {
        let wind = vortex(28.0);
        let value = |x: f64, y: f64| Some(wind(x, y));
        // The spot is on row 274, with a peak about three rows to each side.
        let between = sweep(SPOT, |row| if row == 274 { 0 } else { NOW }, value);
        assert!(close(measured(look(&between, SPOT)).speed, 28.0));
        let one_side = sweep(SPOT, |row| if row > 274 { 0 } else { NOW }, value);
        assert_eq!(look(&one_side, SPOT), Reading::Unfinished);
        let none = sweep(SPOT, |_| 0, value);
        assert_eq!(look(&none, SPOT), Reading::Unfinished);
    }

    #[test]
    fn a_scan_partway_through_is_not_mixed_with_the_one_before() {
        let wind = vortex(28.0);
        let value = |x: f64, y: f64| Some(wind(x, y));
        let halfway = sweep(SPOT, |row| if row > 274 { BEFORE } else { NOW }, value);
        assert_eq!(look(&halfway, SPOT), Reading::Unfinished);
        // The new scan has yet to get here: the old one is whole, and says how old it is.
        let elsewhere = sweep(SPOT, |row| if row < 100 { NOW } else { BEFORE }, value);
        assert_eq!(measured(look(&elsewhere, SPOT)).ms, BEFORE);
    }

    #[test]
    fn low_correlation_counts_only_where_the_echo_is_strong() {
        let scan = example(SPOT, NOW);
        let said = report(&scan, [0.0; 2], SPOT);
        assert!(close(measured(said.reading).speed, 36.0), "{said:?}");
        assert!(said.low_correlation && said.correlation.is_some_and(|cc| cc < LOW_CORRELATION), "{said:?}");

        let format = scan.sweeps[0].as_ref().unwrap().format;
        let mut faint = scan.clone();
        let mut at_dbz = |dbz: f32| {
            faint.sweeps[0] = Some(Arc::new(Sweep::made_up(Moment::Reflectivity, format, |_| NOW, |_, _| Some(dbz))));
            report(&faint, [0.0; 2], SPOT)
        };
        let said = at_dbz(15.0);
        assert!(!said.low_correlation && matches!(said.reading, Reading::Couplet(_)));
        assert_eq!(at_dbz(-10.0).reading, Reading::TooFewEchoes, "clear air is nothing to measure");

        // The correlation is from the next scan, or missing.
        let format = scan.sweeps[2].as_ref().unwrap().format;
        let mut ahead = scan.clone();
        ahead.sweeps[2] = Some(Arc::new(Sweep::made_up(Moment::Correlation, format, |_| BEFORE, |_, _| Some(0.6))));
        assert_eq!(report(&ahead, [0.0; 2], SPOT).correlation, None);
        ahead.sweeps[2] = None;
        assert_eq!(report(&ahead, [0.0; 2], SPOT).correlation, None);
    }

    #[test]
    fn a_couplet_needs_an_echo_that_could_be_weather() {
        let scan = example(SPOT, NOW);
        let [dbz, ratio] = [0, 2].map(|i: usize| scan.sweeps[i].as_ref().unwrap().format);
        let with = |ms: i64, echo: Option<f32>, cc: f32| {
            let mut scan = scan.clone();
            scan.start_ms = ms;
            scan.sweeps[0] = Some(Arc::new(Sweep::made_up(Moment::Reflectivity, dbz, |_| ms, |_, _| echo)));
            scan.sweeps[2] = Some(Arc::new(Sweep::made_up(Moment::Correlation, ratio, |_| ms, |_, _| Some(cc))));
            report(&scan, [0.0; 2], SPOT).reading
        };
        let next = NOW + 300_000;
        assert_eq!(with(NOW, None, 0.98), Reading::TooFewEchoes);
        assert_eq!(with(next, Some(-10.0), 0.98), Reading::TooFewEchoes, "the next scan's echo will do");
        assert!(matches!(with(next, Some(40.0), 0.98), Reading::Couplet(_)));
        assert_eq!(with(NOW, Some(20.0), 0.45), Reading::TooFewEchoes, "birds");
        assert!(matches!(with(NOW, Some(50.0), 0.45), Reading::Couplet(_)), "debris");
        let mut missing = scan.clone();
        missing.sweeps[0] = None;
        assert_eq!(report(&missing, [0.0; 2], SPOT).reading, Reading::Unfinished);
    }

    #[test]
    fn the_next_scans_echo_is_looked_for_where_the_storm_has_gone() {
        // Moving across the beam at 25 m/s, it's 7.5 km further on in five minutes.
        let at = Spot { ground_m: 40_000.0, bearing: 0.0 };
        let mut scan = example(at, NOW);
        let (format, next) = (scan.sweeps[0].as_ref().unwrap().format, NOW + 300_000);
        let gone = at.moved([25.0, 0.0], 300.0);
        let bare = Sweep::new(Moment::Reflectivity, format);
        let echo = |row, gate| {
            let here = Spot { ground_m: bare.gate_ground_m(gate), bearing: azimuth(&format, row) };
            (here.away_m(gone) < 4_000.0).then_some(45.0)
        };
        scan.sweeps[0] = Some(Arc::new(Sweep::made_up(Moment::Reflectivity, format, |_| next, echo)));
        scan.start_ms = next;
        assert!(matches!(report(&scan, [25.0, 0.0], at).reading, Reading::Couplet(_)));
        assert_eq!(report(&scan, [0.0; 2], at).reading, Reading::TooFewEchoes);
    }

    #[test]
    fn a_meter_measures_again_only_for_another_scan() {
        let site = geo::site("KTLX").unwrap().at;
        let meter = Meter::at(geo::destination(site, SPOT.ground_m, SPOT.bearing));
        let mut scan = example(SPOT, NOW);
        let speed = |r: Option<Report>| measured(r.unwrap().reading).speed;
        let first = speed(meter.read(site, &scan, [0.0; 2]));
        // Nothing but the sweeps and motion is looked at, so an unchanged sweep keeps the answer.
        scan.start_ms = i64::MAX;
        assert_eq!(speed(meter.read(site, &scan, [0.0; 2])), first);
        scan = Scan { sweeps: Default::default(), ..scan };
        assert_eq!(meter.read(site, &scan, [0.0; 2]).unwrap().reading, Reading::Unfinished);
    }

    #[test]
    fn the_rotation_meter_turns_measuring_off_and_shows_a_velocity() {
        let mut s = State::new();
        s.size = [1280.0, 820.0];
        s.toggle_measure();
        s.toggle_rotation();
        assert!(s.measure.is_none() && s.product == Product::StormRelative);
        s.click([400.0, 300.0], 1);
        assert!(s.rotation.as_ref().unwrap().at.is_some());
        s.toggle_measure();
        assert!(s.rotation.is_none());
        s.toggle_rotation();
        s.pick_place();
        assert!(s.rotation.is_none(), "the next click is for the place");
        s.product = Product::Velocity;
        s.toggle_rotation();
        assert!(s.product == Product::Velocity, "either velocity will do");
        s.toggle_rotation();
        assert!(s.rotation.is_none());
        // Over the national picture it's out of sight, so it can only be asked for.
        s.toggle_rotation();
        s.national = true;
        assert!(s.metering().is_none());
        s.toggle_rotation();
        assert!(s.rotation.is_some());
    }

    #[test]
    fn the_rotation_meter_follows_the_loop_and_forgets_its_point_at_another_radar() {
        let mut s = State::new();
        (s.site, s.size) = (geo::site("KTLX").unwrap(), [1280.0, 820.0]);
        let spot = Spot { ground_m: 60_000.0, bearing: 215.0 };
        let still = Format { rows: 720, gates: 400, first_gate_m: 2125.0, gate_m: 250.0, scale: 2.0, offset: 129.0, interval: 126.0 };
        let calm = Some(Arc::new(Sweep::made_up(Moment::Velocity, still, |_| 60_000, |_, _| Some(5.0))));
        let storm = example(spot, 360_000);
        let calm = Scan { id: (1, 0), tilt: 0.5, start_ms: 60_000, sweeps: [None, calm, None, None, None] };
        s.hear_radar(s.site, crate::feed::Update::Scans(vec![calm, storm]));
        s.product = Product::Velocity;
        s.toggle_rotation();
        s.rotation = Some(Meter::at(geo::destination(s.site.at, spot.ground_m, spot.bearing)));
        assert!(s.couplet().is_some());
        s.step(-1);
        assert_eq!(s.rotation_report().unwrap().1.reading, Reading::Nothing);
        s.show_newest();
        assert!(s.couplet().is_some());
        s.follow(geo::site("KFWS").unwrap());
        assert!(s.rotation.as_ref().is_some_and(|r| r.at.is_none()));
    }
}
