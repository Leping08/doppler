//! Scans of one site, assembled radial by radial from Level II chunks.

use std::borrow::Cow;
use std::ops::Range;
use std::sync::Arc;

use nexrad_data::volume::{File, Record};
use nexrad_decode::messages::digital_radar_data::{self, GenericDataBlock};
use nexrad_decode::messages::{Message, MessageContents};

use crate::dealias;
use crate::geo::EARTH_M;
use crate::net::Result;
use crate::palette::Moment;

/// The 4/3-earth radius the standard beam height equation uses.
pub const BEAM_EARTH_M: f64 = EARTH_M * 4.0 / 3.0;

/// How the bins of a sweep map to range and value. A change starts a new sweep.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Format {
    pub rows: usize,
    pub gates: usize,
    pub first_gate_m: f32,
    pub gate_m: f32,
    pub scale: f32,
    pub offset: f32,
    /// Codes in one fold: how far velocity goes before it wraps, or [`SPAN`] for a moment too fine for one byte. 0
    /// where there are none.
    pub interval: f32,
}

#[derive(Clone, Debug)]
pub struct Sweep {
    pub moment: Moment,
    pub format: Format,
    pub elevation_deg: f32,
    /// One byte per gate, `rows * gates`; row `i` is centred on azimuth `(i + 0.5) * 360 / rows`.
    pub codes: Vec<u8>,
    /// Whole intervals to add to each code; empty when there are none to add. For velocity they're worked out, and for
    /// others part of what the radar sent.
    pub folds: Vec<i8>,
    /// The wind this sweep's velocities fit, for the layer storms move with.
    pub wind: Option<Wind>,
    /// When each row was scanned, in Unix milliseconds; 0 before its first radial.
    row_ms: Vec<i64>,
    /// The rows whose radial is the one beside's.
    lent: Vec<bool>,
    /// When the newest radial was scanned.
    pub newest_ms: i64,
}

/// A wind in metres per second toward the east and north, and how many gates it was fitted to.
#[derive(Clone, Copy, Debug)]
pub struct Wind {
    pub east: f32,
    pub north: f32,
    pub gates: f32,
}

impl Sweep {
    pub fn new(moment: Moment, format: Format) -> Self {
        Self {
            moment,
            format,
            elevation_deg: 0.5,
            codes: vec![0; format.rows * format.gates],
            folds: Vec::new(),
            wind: None,
            row_ms: vec![0; format.rows],
            lent: vec![false; format.rows],
            newest_ms: 0,
        }
    }

    /// A made-up sweep, for scenes and tests: when each row was scanned, 0 for never, and the value
    /// at each row and gate, wrapped and unfolded again as the radar's own would be.
    pub fn made_up(moment: Moment, format: Format, scanned: impl Fn(usize) -> i64, value: impl Fn(usize, usize) -> Option<f32>) -> Self {
        let mut sweep = Self::new(moment, format);
        sweep.row_ms = (0..format.rows).map(scanned).collect();
        sweep.newest_ms = sweep.row_ms.iter().copied().max().unwrap_or(0);
        for (at, code) in sweep.codes.iter_mut().enumerate() {
            let (row, gate) = (at / format.gates, at % format.gates);
            let Some(value) = value(row, gate).filter(|_| sweep.row_ms[row] > 0) else { continue };
            let from_zero = value * format.scale;
            let wraps = if format.interval > 0.0 { (from_zero / format.interval).round() } else { 0.0 };
            *code = (from_zero - wraps * format.interval + format.offset).round().clamp(2.0, 255.0) as u8;
        }
        if moment == Moment::Velocity {
            sweep.unfold();
        }
        sweep
    }

    /// A sweep that comes whole, scanned at `ms`: the azimuth of each radial's middle, and its codes.
    pub fn whole<'a>(moment: Moment, format: Format, elevation_deg: f32, ms: i64, radials: impl Iterator<Item = (f32, &'a [u8])>) -> Self {
        let mut sweep = Self::new(moment, format);
        radials.for_each(|(azimuth, codes)| sweep.insert(azimuth, elevation_deg, ms, ms, codes, &[]));
        if moment == Moment::Velocity {
            sweep.unfold();
        }
        sweep
    }

    fn unfold(&mut self) {
        let f = self.format;
        if f.interval > 0.0 {
            self.folds = dealias::folds(&self.codes, f.gates, f.offset, f.interval);
        }
        self.wind = self.fit_wind();
    }

    /// Puts in a radial from a pass that began at `start_ms`.
    fn insert(&mut self, azimuth: f32, elevation: f32, ms: i64, start_ms: i64, codes: &[u8], folds: &[i8]) {
        let rows = self.format.rows;
        let row = (azimuth.rem_euclid(360.0) / 360.0 * rows as f32) as usize % rows;
        if ms > self.row_ms[row] || self.lent[row] {
            self.write(row, ms, codes, folds);
            self.lent[row] = false;
        }
        // Radials drift a little off the half-degree grid, so some rows never get one of their own. The one beside
        // stands in, but never for one from the same pass, however long that took.
        for beside in [(row + 1) % rows, (row + rows - 1) % rows] {
            if ms > self.row_ms[beside] && (self.lent[beside] || self.row_ms[beside] < start_ms) {
                self.write(beside, ms, codes, folds);
                self.lent[beside] = true;
            }
        }
        if ms > self.newest_ms {
            (self.newest_ms, self.elevation_deg) = (ms, elevation);
        }
    }

    fn write(&mut self, row: usize, ms: i64, codes: &[u8], folds: &[i8]) {
        self.row_ms[row] = ms;
        let row = row * self.format.gates..(row + 1) * self.format.gates;
        if folds.is_empty() {
            // Unfolded again once the chunks at hand are in.
            self.folds.clear();
        } else {
            self.folds.resize(self.codes.len(), 0);
            self.folds[row.clone()].copy_from_slice(folds);
        }
        self.codes[row].copy_from_slice(codes);
    }

    /// Fits a wind to the velocities between 1 and 6 km up. Without echoes on enough sides of the
    /// radar there is no telling the wind's direction.
    fn fit_wind(&self) -> Option<Wind> {
        const EVERY: usize = 4;
        let f = &self.format;
        let layer: Vec<usize> = (0..f.gates)
            .step_by(EVERY)
            .filter(|&g| (1000.0..6000.0).contains(&self.height_at_slant_m((f.first_gate_m + g as f32 * f.gate_m) as f64)))
            .collect();
        let [mut n, mut ss, mut cc, mut sc, mut vs, mut vc] = [0.0f64; 6];
        for row in 0..f.rows {
            let (s, c) = ((row as f64 + 0.5) / f.rows as f64 * std::f64::consts::TAU).sin_cos();
            for at in layer.iter().map(|g| row * f.gates + g).filter(|&at| self.codes[at] > 1) {
                let v = self.value(at, true) as f64;
                n += 1.0;
                (ss, cc, sc, vs, vc) = (ss + s * s, cc + c * c, sc + s * c, vs + v * s, vc + v * c);
            }
        }
        let det = ss * cc - sc * sc;
        // An even spread round the circle gives a quarter of n squared.
        (n > 2000.0 && det > 0.06 * n * n).then(|| Wind {
            east: ((vs * cc - vc * sc) / det) as f32,
            north: ((vc * ss - vs * sc) / det) as f32,
            gates: n as f32,
        })
    }

    /// Whether its folds undo a wrap, which can be left as measured, rather than being part of the value.
    pub fn wraps(&self) -> bool {
        self.moment == Moment::Velocity && self.format.interval > 0.0
    }

    /// The radar's value at an index into `codes` that holds an echo.
    fn value(&self, at: usize, unfold: bool) -> f32 {
        let f = &self.format;
        let folds = self.folds.get(at).filter(|_| unfold || !self.wraps()).map_or(0.0, |&folds| folds as f32);
        (self.codes[at] as f32 + folds * f.interval - f.offset) / f.scale
    }

    pub fn is_complete(&self) -> bool {
        self.row_ms.iter().all(|&ms| ms > 0)
    }

    /// Slant range in metres for a ground distance from the radar.
    pub fn slant_m(&self, ground_m: f64) -> f64 {
        let (arc, tilt) = (ground_m / BEAM_EARTH_M, (self.elevation_deg as f64).to_radians());
        BEAM_EARTH_M * arc.sin() / (tilt + arc).cos()
    }

    /// The beam's height above the radar, in metres.
    pub fn beam_height_m(&self, ground_m: f64) -> f64 {
        self.height_at_slant_m(self.slant_m(ground_m))
    }

    /// Ground distance from the radar to the middle of a gate: [`Self::slant_m`] the other way.
    pub fn gate_ground_m(&self, gate: usize) -> f64 {
        let r = self.format.first_gate_m as f64 + gate as f64 * self.format.gate_m as f64;
        let (s, c) = (self.elevation_deg as f64).to_radians().sin_cos();
        BEAM_EARTH_M * (r * c).atan2(BEAM_EARTH_M + r * s)
    }

    /// The unfolded value of a gate that holds an echo.
    pub fn gate(&self, row: usize, gate: usize) -> Option<f32> {
        let at = row * self.format.gates + gate;
        (gate < self.format.gates && self.codes[at] > 1).then(|| self.value(at, true))
    }

    /// Whether a gate's value was moved by whole intervals to unfold it.
    pub fn was_unfolded(&self, row: usize, gate: usize) -> bool {
        self.folds.get(row * self.format.gates + gate).is_some_and(|&folds| folds != 0)
    }

    pub fn row_at(&self, bearing: f64) -> usize {
        (bearing / 360.0 * self.format.rows as f64) as usize % self.format.rows
    }

    /// When a row was scanned, in Unix milliseconds; 0 before its first radial.
    pub fn row_ms(&self, row: usize) -> i64 {
        self.row_ms[row]
    }

    /// Whether a row belongs to a scan that began at `start_ms`, rather than being left from the
    /// one before.
    pub fn scanned_since(&self, row: usize, start_ms: i64) -> bool {
        self.row_ms[row] >= start_ms
    }

    fn height_at_slant_m(&self, r: f64) -> f64 {
        let tilt = (self.elevation_deg as f64).to_radians();
        (r * r + BEAM_EARTH_M * BEAM_EARTH_M + 2.0 * r * BEAM_EARTH_M * tilt.sin()).sqrt() - BEAM_EARTH_M
    }

    /// The radar's value at a ground distance and bearing, if there is an echo there.
    pub fn sample(&self, ground_m: f64, bearing: f64, unfold: bool) -> Option<f32> {
        let f = &self.format;
        let gate = ((self.slant_m(ground_m) - f.first_gate_m as f64) / f.gate_m as f64).round();
        if gate < 0.0 || gate >= f.gates as f64 {
            return None;
        }
        let at = self.row_at(bearing) * f.gates + gate as usize;
        (self.codes[at] > 1).then(|| self.value(at, unfold))
    }
}

/// Tilts this close are the same one: patterns differ by hundredths of a degree.
const SAME_TILT_DEG: f32 = 0.15;

pub fn same_tilt(a: f32, b: f32) -> bool {
    (a - b).abs() < SAME_TILT_DEG
}

/// One pass at a tilt within a volume, from the coverage pattern. Low tilts are scanned twice in a
/// row, and the lowest ones come around again partway through a volume.
#[derive(Clone, Debug, PartialEq)]
pub struct Pass {
    pub tilt: f32,
    cuts: Range<u8>,
    /// Numbers of the chunks that carry it.
    pub chunks: Range<usize>,
}

/// Groups a pattern's cuts, each an angle and whether its rows are half a degree, into passes.
fn passes(cuts: impl Iterator<Item = (f32, bool)>) -> Vec<Pass> {
    let mut passes: Vec<Pass> = Vec::new();
    let mut chunk = 2;
    for (cut, (tilt, fine)) in (1..).zip(cuts) {
        // A chunk holds 120 radials.
        let end = chunk + if fine { 6 } else { 3 };
        match passes.last_mut() {
            Some(pass) if same_tilt(pass.tilt, tilt) => (pass.cuts.end, pass.chunks.end) = (cut + 1, end),
            _ => passes.push(Pass { tilt, cuts: cut..cut + 1, chunks: chunk..end }),
        }
        chunk = end;
    }
    passes
}

/// A volume's start time as the number `YYYYMMDDHHMMSS`, then the pass within it.
pub type ScanId = (u64, u8);

/// A pass's sweeps, by [`Moment`].
pub type Sweeps = [Option<Arc<Sweep>>; Moment::COUNT];

/// Every moment from one pass.
#[derive(Clone, Debug)]
pub struct Scan {
    pub id: ScanId,
    pub tilt: f32,
    /// When its first radial was scanned, in Unix milliseconds.
    pub start_ms: i64,
    pub sweeps: Sweeps,
}

/// Collects one site's scans. A new scan starts as a copy of the one before it at that tilt, which
/// its radials then replace.
#[derive(Default)]
pub struct Builder {
    volume: u64,
    pub passes: Vec<Pass>,
    scans: Vec<Scan>,
    changed: Vec<ScanId>,
}

impl Builder {
    /// Reads a volume's coverage pattern from its first chunk.
    pub fn start(&mut self, volume: u64, chunk: Vec<u8>) -> Result<()> {
        let previous = self.volume;
        self.scans.retain(|s| s.id.0 >= previous);
        (self.volume, self.passes) = (volume, Vec::new());
        for record in File::new(chunk).records()? {
            self.record(&record)?;
        }
        if self.passes.is_empty() { Err("no coverage pattern in the volume's first chunk".into()) } else { Ok(()) }
    }

    pub fn chunk(&mut self, chunk: &[u8]) -> Result<()> {
        self.record(&Record::from_slice(chunk))
    }

    /// The pattern's tilts, lowest first.
    pub fn tilts(&self) -> Vec<f32> {
        let mut tilts: Vec<f32> = self.passes.iter().map(|p| p.tilt).collect();
        tilts.sort_by(f32::total_cmp);
        tilts.dedup_by(|a, b| same_tilt(*a, *b));
        tilts
    }

    /// The scans changed since the last call, with their velocities unfolded.
    pub fn take_changed(&mut self) -> Vec<Scan> {
        let changed = std::mem::take(&mut self.changed);
        let mut out = Vec::new();
        for scan in self.scans.iter_mut().filter(|s| changed.contains(&s.id)) {
            if let Some(sweep) = scan.sweeps[Moment::Velocity as usize].as_mut().filter(|s| s.folds.is_empty()) {
                Arc::make_mut(sweep).unfold();
            }
            out.push(scan.clone());
        }
        out
    }

    fn record(&mut self, record: &Record<'_>) -> Result<()> {
        let record = record.decompress()?;
        for message in record.messages()? {
            self.message(&message);
        }
        Ok(())
    }

    fn message(&mut self, message: &Message<'_>) {
        match message.contents() {
            MessageContents::RdaVolumeCoveragePattern(pattern) => {
                let elevations = pattern.elevations();
                self.passes = passes(elevations.iter().map(|e| (e.elevation_angle_degrees(), e.super_resolution_half_degree_azimuth())));
            }
            MessageContents::DigitalRadarData(radial) => self.radial(radial),
            _ => {}
        }
    }

    fn radial(&mut self, radial: &digital_radar_data::Message<'_>) {
        let header = radial.header();
        let cut = header.elevation_number();
        let Some(index) = self.passes.iter().position(|p| p.cuts.contains(&cut)) else { return };
        let Some(time) = header.date_time() else { return };
        let ms = time.timestamp_millis();
        let nyquist = radial.radial_data_block().map_or(0.0, |r| r.inner().nyquist_velocity_mps());
        // A pass's first cut reaches furthest. A second one is for velocity: its reflectivity is shorter.
        let first = cut == self.passes[index].cuts.start;
        let blocks = [
            (Moment::Reflectivity, radial.reflectivity_data_block().filter(|_| first)),
            (Moment::Velocity, radial.velocity_data_block()),
            (Moment::Correlation, radial.correlation_coefficient_data_block().filter(|_| first)),
            (Moment::SpectrumWidth, radial.spectrum_width_data_block()),
            (Moment::DifferentialReflectivity, radial.differential_reflectivity_data_block().filter(|_| first)),
        ];
        for (moment, block) in blocks {
            let Some(block) = block.map(|b| b.inner()) else { continue };
            let Some(format) = format(block, header.azimuth_resolution_spacing_degrees(), moment, nyquist) else { continue };
            let (sweep, start_ms) = self.sweep(index, ms, moment, format);
            let (codes, folds) = codes(block, &format);
            sweep.insert(header.azimuth_angle_degrees(), header.elevation_angle_degrees(), ms, start_ms, &codes, &folds);
        }
    }

    /// The sweep a radial belongs to, started if this is its first, and when its pass began.
    fn sweep(&mut self, pass: usize, ms: i64, moment: Moment, format: Format) -> (&mut Sweep, i64) {
        let (id, tilt) = ((self.volume, pass as u8), self.passes[pass].tilt);
        if !self.changed.contains(&id) {
            self.changed.push(id);
        }
        let at = self.scans.iter().position(|s| s.id == id).unwrap_or_else(|| {
            let before = self.scans.iter().filter(|s| s.id < id && same_tilt(s.tilt, tilt)).max_by_key(|s| s.id);
            let sweeps = before.map_or_else(Sweeps::default, |s| s.sweeps.clone());
            self.scans.push(Scan { id, tilt, start_ms: ms, sweeps });
            self.scans.len() - 1
        });
        let scan = &mut self.scans[at];
        scan.start_ms = scan.start_ms.min(ms);
        let slot = &mut scan.sweeps[moment as usize];
        if slot.as_ref().is_none_or(|s| s.format != format) {
            *slot = Some(Arc::new(Sweep::new(moment, format)));
        }
        (Arc::make_mut(slot.as_mut().expect("just filled")), scan.start_ms)
    }
}

/// Two-byte codes are kept whole: one byte for the code within a fold of this many, clear of the two flags, and one for
/// the fold.
const SPAN: u16 = 254;

/// A radial's codes, one byte each, and their folds if they take two.
fn codes<'a>(block: &'a GenericDataBlock<'_>, format: &Format) -> (Cow<'a, [u8]>, Vec<i8>) {
    let bytes = block.encoded_values();
    if block.header().data_word_size_raw() == 8 {
        return (Cow::Borrowed(&bytes[..format.gates]), Vec::new());
    }
    let (codes, folds): (Vec<u8>, Vec<i8>) = bytes.as_chunks().0.iter().take(format.gates).map(|&wide| split(u16::from_be_bytes(wide))).unzip();
    (codes.into(), folds)
}

fn split(code: u16) -> (u8, i8) {
    match code {
        // Flags, not values.
        0 | 1 => (code as u8, 0),
        _ => (((code - 2) % SPAN) as u8 + 2, ((code - 2) / SPAN).min(i8::MAX as u16) as i8),
    }
}

fn format(block: &GenericDataBlock<'_>, spacing: f32, moment: Moment, nyquist: f32) -> Option<Format> {
    let header = block.header();
    let gates = header.data_moment_gate_count() as usize;
    let wide = header.data_word_size_raw() == 16;
    // Differential reflectivity comes in two bytes. A velocity's folds are its own.
    if !(wide && moment != Moment::Velocity || header.data_word_size_raw() == 8) {
        return None;
    }
    if block.encoded_values().len() < gates * if wide { 2 } else { 1 } || gates == 0 {
        return None;
    }
    let interval = match moment {
        Moment::Velocity => 2.0 * nyquist * header.scale(),
        _ if wide => SPAN as f32,
        _ => 0.0,
    };
    Some(Format {
        rows: if spacing < 0.75 { 720 } else { 360 },
        gates,
        first_gate_m: header.data_moment_range_km() as f32 * 1000.0,
        gate_m: header.data_moment_range_sample_interval_km() as f32 * 1000.0,
        scale: header.scale(),
        offset: header.offset(),
        interval,
    })
    .filter(|f| moment != Moment::Velocity || f.interval > 0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sweep() -> Sweep {
        let format = Format { rows: 720, gates: 4, first_gate_m: 2125.0, gate_m: 250.0, scale: 2.0, offset: 66.0, interval: 0.0 };
        Sweep::new(Moment::Reflectivity, format)
    }

    #[test]
    fn newer_radials_win_whatever_order_chunks_arrive_in() {
        let mut s = sweep();
        s.insert(90.1, 0.5, 200_000, 200_000, &[150; 4], &[]);
        s.insert(90.1, 0.5, 100_000, 100_000, &[50; 4], &[]);
        let bearing = 90.1;
        assert_eq!(s.sample(2380.0, bearing, true), Some((150.0 - 66.0) / 2.0));
        assert_eq!(s.newest_ms, 200_000);
    }

    #[test]
    fn a_neighbour_fills_a_gap_but_never_replaces_a_fresh_radial() {
        let mut s = sweep();
        s.insert(10.2, 0.5, 100_000, 100_000, &[100; 4], &[]);
        assert_eq!(s.sample(2380.0, 10.7, true), Some(17.0), "the empty row beside it borrows the radial");
        s.insert(10.7, 0.5, 100_040, 100_000, &[120; 4], &[]);
        assert_eq!(s.sample(2380.0, 10.7, true), Some(27.0));
        assert_eq!(s.sample(2380.0, 10.2, true), Some(17.0));
    }

    #[test]
    fn the_end_of_a_slow_pass_leaves_its_first_radial_alone() {
        let mut s = sweep();
        // A radar looking for faint echoes takes over a minute to go round, and comes back in a few.
        let round = |s: &mut Sweep, start_ms: i64, code: u8| {
            for (azimuth, after_ms, code) in [(10.2, 0, code), (10.7, 100, code + 2), (9.7, 71_000, code + 4)] {
                s.insert(azimuth, 0.5, start_ms + after_ms, start_ms, &[code; 4], &[]);
            }
        };
        let seen = |s: &Sweep| [10.2, 10.7, 11.2, 9.7, 9.2].map(|bearing| s.sample(2380.0, bearing, true));
        round(&mut s, 1_000_000, 100);
        assert_eq!(seen(&s), [17.0, 18.0, 18.0, 19.0, 19.0].map(Some));
        round(&mut s, 1_075_000, 140);
        assert_eq!(seen(&s), [37.0, 38.0, 38.0, 39.0, 39.0].map(Some), "the next pass replaces every row, lent ones too");
    }

    #[test]
    fn codes_below_threshold_and_out_of_range_are_not_echoes() {
        let mut s = sweep();
        s.insert(0.1, 0.5, 1_000_000, 1_000_000, &[0, 1, 2, 3], &[]);
        assert_eq!(s.sample(2125.0, 0.1, true), None);
        assert_eq!(s.sample(2375.0, 0.1, true), None);
        assert_eq!(s.sample(2625.0, 0.1, true), Some(-32.0));
        assert_eq!(s.sample(1500.0, 0.1, true), None);
        assert_eq!(s.sample(9000.0, 0.1, true), None);
    }

    #[test]
    fn two_byte_codes_keep_every_value_and_flag() {
        // As radars send differential reflectivity: thirty-seconds of a decibel, from -13 to 20.
        const LAST: u16 = 1058;
        let format = Format { rows: 720, gates: LAST as usize + 1, first_gate_m: 2125.0, gate_m: 250.0, scale: 32.0, offset: 418.0, interval: SPAN as f32 };
        let mut s = Sweep::new(Moment::DifferentialReflectivity, format);
        let (codes, folds): (Vec<u8>, Vec<i8>) = (0..=LAST).map(split).unzip();
        s.insert(0.1, 0.5, 1_000_000, 1_000_000, &codes, &folds);
        assert_eq!([0, 1].map(|flag| s.gate(0, flag)), [None, None]);
        for code in 2..=LAST {
            let db = (code as f32 - 418.0) / 32.0;
            assert_eq!(s.gate(0, code as usize), Some(db));
            // Leaving velocities as measured has no say in this.
            assert_eq!(s.value(code as usize, false), db);
        }
    }

    #[test]
    fn beam_height_follows_the_four_thirds_earth() {
        // 100 km out at 0.5 degrees: r sin(e) + r^2 / (2 * 4/3 R) = 873 + 589 m.
        let h = sweep().beam_height_m(100_000.0);
        assert!((h - 1462.0).abs() < 15.0, "{h}");
    }

    #[test]
    fn a_gates_ground_distance_leads_back_to_the_gate() {
        let mut s = sweep();
        s.elevation_deg = 4.0;
        for gate in [0, 3] {
            let slant = s.slant_m(s.gate_ground_m(gate));
            assert!((slant - 2125.0 - gate as f64 * 250.0).abs() < 0.01, "{slant}");
        }
    }

    #[test]
    fn passes_pair_split_cuts_and_keep_repeats_apart() {
        // The start of a real pattern: split cuts at 0.5 and 0.9, one at 1.8, then 0.5 again.
        let cuts = [(0.48, true), (0.48, true), (0.88, true), (0.88, true), (1.8, false), (0.48, true), (0.48, true)];
        let found: Vec<_> = passes(cuts.into_iter()).into_iter().map(|p| (p.tilt, p.chunks)).collect();
        assert_eq!(found, [(0.48, 2..14), (0.88, 14..26), (1.8, 26..29), (0.48, 29..41)]);
    }
}
