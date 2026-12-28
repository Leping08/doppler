//! A slice through the storm along a line, from every tilt at hand.
//!
//! Each tilt gives one value over a place, at the height its beam passes there. The slice fills in
//! between two beams only where they leave little unscanned. The rest stays marked as unscanned,
//! which is not the same as scanned without an echo.

use std::cell::{Cell, RefCell};
use std::sync::{Arc, Weak};

use rune::Pixels;

use crate::State;
use crate::geo::{self, Point, RANGE_M, Site};
use crate::measuring::Measure;
use crate::palette::{Moment, Product};
use crate::sweep::{Scan, Sweep, same_tilt};
use crate::theme::Theme;

/// The most unscanned height two beams may leave between them and still have it filled in. Storms
/// change more than that over a few kilometres.
const WIDEST_GAP_M: f64 = 1_500.0;
/// How much older than the newest radial on the line another may be. A volume finishes within about
/// 10 minutes, so an older one is from a scan that has since been missed.
const OLDEST_MS: i64 = 12 * 60 * 1000;
/// Velocities further apart than this, in metres per second, are an edge rather than a change of
/// wind. Blending them would invent the calm between.
pub const STEEPEST: f32 = 10.0;
/// A line shorter than this is only a few gates long.
pub const SHORTEST_M: f64 = 1_000.0;
/// Heights above sea level the picture can reach to: the lowest that clears the echoes.
const TOPS_M: [f64; 5] = [9_000.0, 12_000.0, 15_000.0, 18_000.0, 21_000.0];

#[derive(Default)]
pub struct Section {
    /// From A to B.
    pub line: Measure,
    /// Where the pointer is on the picture, as shares of its width and height from the top left.
    pub hover: Option<[f32; 2]>,
    /// Which of its places the panel was last put in, so that it moves only when it has to.
    pub place: Cell<usize>,
    pub picture: Pixels,
    /// The last slice and what it was made from. The view asks every frame.
    last: RefCell<Option<(Source, Arc<Slice>)>>,
}

impl Section {
    pub fn between(a: Point, b: Point) -> Self {
        Self { line: Measure { from: Some(a), to: Some(b), grip: None }, ..Self::default() }
    }
}

/// What a slice and its picture are made from.
struct Source {
    /// Weak, so that it doesn't keep a sweep's texture on the GPU.
    sweeps: Vec<Weak<Sweep>>,
    view: View,
}

#[derive(Clone, Copy, PartialEq)]
struct View {
    from: Point,
    to: Point,
    product: Product,
    unfold: bool,
    smooth: bool,
    motion: [f32; 2],
    theme: Theme,
    size: [usize; 2],
}

/// What the radar found at a place it scanned.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Echo {
    Nothing,
    /// An echo from too far off for its velocity to be told.
    RangeFolded,
    Value(f32),
}

/// One tilt's beam over a place.
#[derive(Clone, Copy, Debug)]
struct Beam {
    /// Of its middle, above the radar.
    height_m: f64,
    /// From its middle to its edge.
    half_m: f64,
    echo: Echo,
    /// Values further apart than this don't blend.
    steepest: f32,
}

/// What the slice shows at a point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sample {
    pub echo: Echo,
    /// It lies between two beams, so it's an estimate from them.
    pub between: bool,
}

pub struct Slice {
    /// The beams over each place along the line, lowest first, evenly from A to B.
    columns: Vec<Vec<Beam>>,
    pub length_m: f64,
    /// The height above sea level at the top of the picture. Its bottom is at sea level.
    pub top_m: f64,
    radar_m: f64,
    smooth: bool,
    /// When the oldest and newest radials used were scanned, in Unix milliseconds.
    pub scanned: Option<[i64; 2]>,
    /// Tilts used.
    pub tilts: usize,
    /// Some scans were too old to belong with the rest.
    pub left_out: bool,
    /// There's an echo somewhere on it.
    pub echoes: bool,
}

/// The sweeps a slice is cut from: the newest at each tilt. For a past time, `shown` is the scan on
/// the map then. Other tilts keep no history, so only those from its volume or before can join it.
fn choose(scans: &[Scan], shown: Option<&Scan>, moment: Moment) -> Vec<Arc<Sweep>> {
    let mut chosen: Vec<&Scan> = shown.into_iter().collect();
    // Scans are kept oldest first.
    for scan in scans.iter().rev() {
        let then = shown.is_none_or(|shown| scan.id.0 <= shown.id.0);
        if then && scan.sweeps[moment as usize].is_some() && !chosen.iter().any(|c| same_tilt(c.tilt, scan.tilt)) {
            chosen.push(scan);
        }
    }
    chosen.into_iter().filter_map(|s| s.sweeps[moment as usize].clone()).collect()
}

/// What a sweep has over a place, or `None` out of its reach.
fn echo(sweep: &Sweep, ground_m: f64, bearing: f64, unfold: bool) -> Option<Echo> {
    let f = &sweep.format;
    let gate = ((sweep.slant_m(ground_m) - f.first_gate_m as f64) / f.gate_m as f64).round();
    if ground_m > RANGE_M || !(0.0..f.gates as f64).contains(&gate) {
        return None;
    }
    if let Some(value) = sweep.sample(ground_m, bearing, unfold) {
        return Some(Echo::Value(value));
    }
    let folded = sweep.moment.range_folds() && sweep.codes[sweep.row_at(bearing) * f.gates + gate as usize] == 1;
    Some(if folded { Echo::RangeFolded } else { Echo::Nothing })
}

impl Slice {
    fn cut(site: &Site, sweeps: &[Arc<Sweep>], view: &View) -> Self {
        let (length_m, toward) = geo::distance_bearing(view.from, view.to);
        let count = view.size[0].max(1);
        let places: Vec<(f64, f64)> = (0..count)
            .map(|i| geo::destination(view.from, length_m * (i as f64 + 0.5) / count as f64, toward))
            .map(|at| geo::distance_bearing(site.at, at))
            .collect();
        let scanned = |sweep: &Sweep, (ground_m, bearing): (f64, f64)| {
            let ms = sweep.row_ms(sweep.row_at(bearing));
            echo(sweep, ground_m, bearing, view.unfold).filter(|_| ms > 0).map(|echo| (ms, echo))
        };
        let times = || sweeps.iter().flat_map(|s| places.iter().filter_map(|&p| Some(scanned(s, p)?.0)));
        let newest = times().max();
        let fresh = |ms: i64| newest.is_some_and(|newest| ms >= newest - OLDEST_MS);

        let column = |&place: &(f64, f64)| {
            let (ground_m, bearing) = place;
            let (s, c) = bearing.to_radians().sin_cos();
            let storm = (view.motion[0] as f64 * s + view.motion[1] as f64 * c) as f32;
            let beam = |sweep: &Arc<Sweep>| {
                let (_, echo) = scanned(sweep, place).filter(|(ms, _)| fresh(*ms))?;
                let f = &sweep.format;
                Some(Beam {
                    height_m: sweep.beam_height_m(ground_m),
                    half_m: sweep.slant_m(ground_m) * (site.beam_deg() / 2.0).to_radians(),
                    echo: if let Echo::Value(v) = echo { Echo::Value(v - storm) } else { echo },
                    // Wrapped velocities differ by up to twice the radar's limit.
                    steepest: if sweep.wraps() { STEEPEST.min(f.interval / f.scale / 2.0) } else { f32::INFINITY },
                })
            };
            let mut beams: Vec<Beam> = sweeps.iter().filter_map(beam).collect();
            beams.sort_by(|a, b| a.height_m.total_cmp(&b.height_m));
            beams
        };
        let columns: Vec<Vec<Beam>> = places.iter().map(column).collect();
        let radar_m = site.elevation_m as f64;
        let highest = columns.iter().flatten().filter(|b| b.echo != Echo::Nothing).map(|b| b.height_m + b.half_m + radar_m).reduce(f64::max);
        let tops = TOPS_M.into_iter();
        Self {
            columns,
            length_m,
            top_m: tops.clone().find(|&top| top > highest.unwrap_or(0.0)).unwrap_or(TOPS_M[TOPS_M.len() - 1]),
            radar_m,
            smooth: view.smooth,
            scanned: times().filter(|&ms| fresh(ms)).min().zip(newest).map(|(a, b)| [a, b]),
            tilts: sweeps.iter().filter(|s| places.iter().any(|&p| scanned(s, p).is_some_and(|(ms, _)| fresh(ms)))).count(),
            left_out: times().any(|ms| !fresh(ms)),
            echoes: highest.is_some(),
        }
    }

    /// What's at a share of the way from A to B and a height above sea level, or `None` where the
    /// radar didn't scan.
    pub fn at(&self, along: f64, up_m: f64) -> Option<Sample> {
        let column = ((along * self.columns.len() as f64) as usize).min(self.columns.len().checked_sub(1)?);
        look(&self.columns[column], up_m - self.radar_m, self.smooth)
    }

    /// The picture, as straight-alpha sRGB from the top left.
    fn paint(&self, product: Product, theme: Theme, [w, h]: [usize; 2]) -> Vec<u8> {
        let mut rgba = Vec::with_capacity(w * h * 4);
        for (y, x) in (0..h).flat_map(|y| (0..w).map(move |x| (y, x))) {
            let up_m = self.top_m * (1.0 - (y as f64 + 0.5) / h as f64);
            rgba.extend(match self.at((x as f64 + 0.5) / w as f64, up_m).map(|s| s.echo) {
                Some(Echo::Value(v)) => product.color(v * product.per_unit()),
                // As the map has it.
                Some(Echo::RangeFolded) => [92, 66, 140, 130],
                Some(Echo::Nothing) => [0; 4],
                None => hatch(theme, x, y),
            });
        }
        rgba
    }
}

/// The stripes over whatever wasn't scanned.
fn hatch(theme: Theme, x: usize, y: usize) -> [u8; 4] {
    let ink = if theme == Theme::Light { 20 } else { 235 };
    [ink, ink, ink, if (x + y) % 7 < 2 { 46 } else { 16 }]
}

/// What the beams over a place say about a height above the radar.
fn look(beams: &[Beam], up_m: f64, smooth: bool) -> Option<Sample> {
    let above = beams.partition_point(|b| b.height_m <= up_m);
    let (below, above) = (above.checked_sub(1).map(|i| beams[i]), beams.get(above).copied());
    let within = |b: &Beam| (b.height_m - up_m).abs() <= b.half_m;
    let own = |b: Beam| within(&b).then_some(Sample { echo: b.echo, between: false });
    let (Some(a), Some(b)) = (below, above) else { return own(below.or(above)?) };
    let apart = b.height_m - a.height_m;
    let share = ((up_m - a.height_m) / apart) as f32;
    let nearest = if share < 0.5 { a } else { b };
    if apart - a.half_m - b.half_m > WIDEST_GAP_M {
        return own(nearest);
    }
    let echo = match (a.echo, b.echo) {
        (Echo::Value(low), Echo::Value(high)) if smooth && (high - low).abs() <= a.steepest.min(b.steepest) => Echo::Value(low + (high - low) * share),
        _ => nearest.echo,
    };
    Some(Sample { echo, between: !within(&a) && !within(&b) })
}

impl State {
    pub fn toggle_section(&mut self) {
        let on = self.section.is_some();
        self.end_tools();
        self.section = (!on).then(Section::default);
    }

    /// The cross-section, if it's in use. The national picture has no heights, so over that it's
    /// out of sight until the radar comes back.
    pub fn sectioning(&self) -> Option<&Section> {
        self.section.as_ref().filter(|_| !self.national)
    }

    /// The ends of the slice, A and then B, which follows the pointer until it's set.
    pub fn section_ends(&self) -> Option<(Point, Point)> {
        self.span(&self.sectioning()?.line)
    }

    /// The slice along the line, once both its ends are set, with its picture painted `size` across
    /// and down. Made again only when something it shows has changed.
    pub fn slice(&self, size: [usize; 2]) -> Option<Arc<Slice>> {
        let section = self.sectioning()?;
        let (from, to) = section.line.from.zip(section.line.to)?;
        let shown = if self.is_at_newest() { None } else { self.scan() };
        let sweeps = choose(&self.radar.scans, shown, self.product.moment());
        let view = View {
            from,
            to,
            product: self.product,
            unfold: self.unfold,
            smooth: self.smooth,
            motion: self.motion_removed(self.product),
            theme: self.theme,
            size,
        };
        let mut last = section.last.borrow_mut();
        let same = |s: &Source| s.view == view && s.sweeps.len() == sweeps.len() && s.sweeps.iter().zip(&sweeps).all(|(a, b)| a.as_ptr() == Arc::as_ptr(b));
        if let Some((_, slice)) = last.as_ref().filter(|(source, _)| same(source)) {
            return Some(slice.clone());
        }
        let slice = Arc::new(Slice::cut(self.site, &sweeps, &view));
        section.picture.set(size[0] as u32, size[1] as u32, slice.paint(self.product, self.theme, size));
        *last = Some((Source { sweeps: sweeps.iter().map(Arc::downgrade).collect(), view }, slice.clone()));
        Some(slice)
    }
}

/// A made-up storm leaning over to the east, scanned at each tilt of a storm pattern, for scenes and
/// tests. It's centred so many metres east of the radar.
pub fn example(east_m: f64, ms: i64) -> Vec<Scan> {
    use crate::sweep::Format;
    const TILTS: [f32; 14] = [0.5, 0.9, 1.3, 1.8, 2.4, 3.1, 4.0, 5.1, 6.4, 8.0, 10.0, 12.5, 15.6, 19.5];
    let dbz = Format { rows: 360, gates: 460, first_gate_m: 2125.0, gate_m: 250.0, scale: 2.0, offset: 66.0, interval: 0.0 };
    let velocity = Format { offset: 129.0, interval: 106.0, ..dbz };
    let bell = |x: f64, y: f64| (-(x * x + y * y) / 2.0).exp();
    // Kilometres east of the storm's middle, north of it, and up.
    let rain = move |x: f64, y: f64, up: f64| {
        60.0 * bell(x / 9.0, y / 12.0) * bell((up - 4.0) / 6.0, 0.0) + 42.0 * bell((x - 11.0) / 8.0, y / 12.0) * bell((up - 9.0) / 2.6, 0.0)
    };
    let wind = |x: f64, _: f64, up: f64| 4.0 + 1.4 * up - 26.0 * bell((x - 4.0) / 3.0, (up - 1.5) / 2.0);
    let scan = |(i, tilt): (usize, f32)| {
        let ms = ms - (TILTS.len() - i) as i64 * 20_000;
        let sweep = |moment, format: Format, value: &dyn Fn(f64, f64, f64) -> f64| {
            let mut bare = Sweep::new(moment, format);
            bare.elevation_deg = tilt;
            let there = |row: usize, gate: usize| {
                let ground_m = bare.gate_ground_m(gate);
                let (s, c) = (row as f64 + 0.5).to_radians().sin_cos();
                let (x, y, up) = ((ground_m * s - east_m) / 1000.0, ground_m * c / 1000.0, bare.beam_height_m(ground_m) / 1000.0);
                (rain(x, y, up) > 12.0).then(|| value(x, y, up) as f32)
            };
            let mut sweep = Sweep::made_up(moment, format, |_| ms, there);
            sweep.elevation_deg = tilt;
            Some(Arc::new(sweep))
        };
        let sweeps = [sweep(Moment::Reflectivity, dbz, &rain), sweep(Moment::Velocity, velocity, &wind), None, None, None];
        // After any real scan, so that they stay the newest.
        Scan { id: (u64::MAX, i as u8), tilt, start_ms: ms, sweeps }
    };
    TILTS.into_iter().enumerate().map(scan).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sweep::Format;
    use rune::Phase;

    const NOW: i64 = 1_700_000_000_000;
    const MINUTE: i64 = 60_000;
    const DBZ: Format = Format { rows: 360, gates: 460, first_gate_m: 2125.0, gate_m: 250.0, scale: 2.0, offset: 66.0, interval: 0.0 };
    /// A limit of 26.5 metres per second.
    const VELOCITY: Format = Format { offset: 129.0, interval: 106.0, ..DBZ };

    fn site() -> &'static Site {
        geo::site("KTLX").unwrap()
    }

    fn even(moment: Moment, format: Format, tilt: f32, ms: i64, value: Option<f32>) -> Arc<Sweep> {
        let mut sweep = Sweep::made_up(moment, format, |_| ms, |_, _| value);
        sweep.elevation_deg = tilt;
        Arc::new(sweep)
    }

    fn rain(tilt: f32, ms: i64, dbz: f32) -> Arc<Sweep> {
        even(Moment::Reflectivity, DBZ, tilt, ms, Some(dbz))
    }

    /// Along a short arc about 60 km east of the radar.
    fn view(product: Product) -> View {
        let [from, to] = [88.0, 92.0].map(|bearing| geo::destination(site().at, 60_000.0, bearing));
        View { from, to, product, unfold: true, smooth: true, motion: [0.0; 2], theme: Theme::Dark, size: [40, 30] }
    }

    fn cut(sweeps: &[Arc<Sweep>]) -> Slice {
        Slice::cut(site(), sweeps, &view(Product::Reflectivity))
    }

    /// Halfway along, at a height above the radar.
    fn over(slice: &Slice, up_m: f64) -> Option<Sample> {
        slice.at(0.5, up_m + site().elevation_m as f64)
    }

    fn close(found: Option<Sample>, value: f32) -> bool {
        matches!(found, Some(Sample { echo: Echo::Value(v), .. }) if (v - value).abs() < 1.0)
    }

    #[test]
    fn beams_sit_at_their_true_heights() {
        let slice = cut(&[rain(4.0, NOW, 40.0), rain(0.5, NOW, 20.0)]);
        let column = &slice.columns[20];
        // r sin(e) + (r cos(e))^2 / (2 * 4/3 R). At 0.5 degrees r is 60 km: 524 + 212 m. At 4 it's 60.2 km: 4,199 + 212 m.
        for (beam, height_m) in column.iter().zip([736.0, 4_411.0]) {
            assert!((beam.height_m - height_m).abs() < 25.0, "{}", beam.height_m);
            // Half of 0.95 degrees, 60 km out.
            assert!((beam.half_m - 497.0).abs() < 5.0, "{}", beam.half_m);
        }
        assert!(close(over(&slice, 736.0), 20.0) && close(over(&slice, 4_411.0), 40.0));
    }

    #[test]
    fn a_small_gap_is_blended_and_a_wide_one_left_empty() {
        // 60 km out these are 1,370 m apart, of which their widths cover 990.
        let near = cut(&[rain(0.5, NOW, 20.0), rain(1.8, NOW, 40.0)]);
        let middle = (near.columns[20][0].height_m + near.columns[20][1].height_m) / 2.0;
        assert!(close(over(&near, middle), 30.0));
        assert!(over(&near, middle).unwrap().between, "it's an estimate");
        assert!(!over(&near, 736.0).unwrap().between);

        // 3,675 m apart: nothing is known between their edges.
        let far = cut(&[rain(0.5, NOW, 20.0), rain(4.0, NOW, 40.0)]);
        assert_eq!(over(&far, 2_500.0), None);
        assert!(close(over(&far, 1_150.0), 20.0) && close(over(&far, 4_000.0), 40.0), "each beam keeps its own width");
        assert_eq!(over(&far, 1_300.0), None);
    }

    #[test]
    fn nothing_is_shown_below_the_lowest_beam_or_above_the_highest() {
        let slice = cut(&[rain(0.5, NOW, 20.0), rain(1.8, NOW, 40.0)]);
        assert_eq!(over(&slice, 200.0), None);
        assert_eq!(over(&slice, 2_700.0), None);
        // Over the radar itself, beyond its steepest beam.
        let sweeps: Vec<_> = [15.6, 19.5].map(|tilt| rain(tilt, NOW, 30.0)).into();
        let [from, to] = [270.0, 90.0].map(|bearing| geo::destination(site().at, 20_000.0, bearing));
        let slice = Slice::cut(site(), &sweeps, &View { from, to, ..view(Product::Reflectivity) });
        assert_eq!(over(&slice, 5_000.0), None);
        assert!(slice.at(0.1, 5_000.0).is_some());
    }

    #[test]
    fn no_echo_is_told_apart_from_not_scanned() {
        let slice = cut(&[even(Moment::Reflectivity, DBZ, 0.5, NOW, None), rain(1.8, NOW, 40.0)]);
        assert_eq!(over(&slice, 736.0).map(|s| s.echo), Some(Echo::Nothing));
        assert!(close(over(&slice, 1_700.0), 40.0), "an echo isn't faded by the clear air under it");
        // The other tilt stopped before it came round to here.
        let mut half = Sweep::made_up(Moment::Reflectivity, DBZ, |row| if row > 180 { NOW } else { 0 }, |_, _| Some(40.0));
        half.elevation_deg = 0.5;
        assert_eq!(over(&cut(&[Arc::new(half), rain(1.8, NOW, 40.0)]), 736.0), None);
    }

    #[test]
    fn velocities_blend_with_height_but_never_across_a_couplet_or_a_fold() {
        let wind = |tilt, speed| even(Moment::Velocity, VELOCITY, tilt, NOW, Some(speed));
        let slice = |low, high| Slice::cut(site(), &[wind(0.5, low), wind(1.8, high)], &View { unfold: false, ..view(Product::Velocity) });
        let middle = 1_420.0;
        assert!(close(over(&slice(10.0, 16.0), middle), 13.0));
        for (low, high) in [(-20.0, 20.0), (24.0, -24.0), (-6.0, 6.0)] {
            for up_m in (740..2_100).step_by(40) {
                let found = over(&slice(low, high), up_m as f64);
                assert!(close(found, low) || close(found, high), "{found:?} between {low} and {high}");
            }
        }
        // With a limit of 5, two winds a little either side of it are 9 apart as measured.
        let slow = Format { interval: 20.0, ..VELOCITY };
        let sweeps = [(0.5, 4.5), (1.8, 5.5)].map(|(tilt, speed)| even(Moment::Velocity, slow, tilt, NOW, Some(speed)));
        let folded = Slice::cut(site(), &sweeps, &View { unfold: false, ..view(Product::Velocity) });
        let found = over(&folded, middle);
        assert!(close(found, 4.5) || close(found, -4.5), "{found:?}");
    }

    #[test]
    fn storm_motion_comes_off_along_the_beam() {
        let sweeps = [even(Moment::Velocity, VELOCITY, 0.5, NOW, Some(20.0))];
        let moving = |motion| Slice::cut(site(), &sweeps, &View { motion, ..view(Product::StormRelative) });
        assert!(close(over(&moving([12.0, 0.0]), 736.0), 8.0), "due east, all of an eastward motion counts");
        assert!(close(over(&moving([0.0, 12.0]), 736.0), 20.0), "and none of a northward one");
    }

    #[test]
    fn unsmoothed_beams_keep_their_own_values() {
        let slice = Slice::cut(site(), &[rain(0.5, NOW, 20.0), rain(1.8, NOW, 40.0)], &View { smooth: false, ..view(Product::Reflectivity) });
        assert!(close(over(&slice, 1_350.0), 20.0) && close(over(&slice, 1_500.0), 40.0));
    }

    #[test]
    fn scans_too_old_for_the_rest_are_left_out_and_said_to_be() {
        let slice = cut(&[rain(0.5, NOW, 20.0), rain(1.8, NOW - 9 * MINUTE, 40.0), rain(2.4, NOW - 30 * MINUTE, 50.0)]);
        assert_eq!((slice.tilts, slice.left_out, slice.scanned), (2, true, Some([NOW - 9 * MINUTE, NOW])));
        assert_eq!(slice.columns[20].len(), 2);
        assert!(!cut(&[rain(0.5, NOW, 20.0)]).left_out);
        assert_eq!(cut(&[]).scanned, None);
    }

    #[test]
    fn a_past_time_never_borrows_from_later_volumes() {
        let scan = |volume: u64, pass: u8, tilt: f32| {
            let ms = NOW + volume as i64 * 5 * MINUTE + pass as i64 * 20_000;
            Scan { id: (volume, pass), tilt, start_ms: ms, sweeps: [Some(rain(tilt, ms, 30.0)), None, None, None, None] }
        };
        // The past hour at 0.5 degrees, and the newest of the others: 1.8 is a volume behind.
        let scans = [scan(1, 0, 0.5), scan(2, 0, 0.5), scan(2, 5, 1.8), scan(3, 0, 0.5), scan(3, 1, 0.9)];
        let tilts = |shown: Option<&Scan>| {
            let mut tilts: Vec<f32> = choose(&scans, shown, Moment::Reflectivity).iter().map(|s| s.elevation_deg).collect();
            tilts.sort_by(f32::total_cmp);
            tilts
        };
        assert_eq!(tilts(None), [0.5, 0.9, 1.8]);
        assert_eq!(tilts(Some(&scans[1])), [0.5, 1.8]);
        assert_eq!(tilts(Some(&scans[0])), [0.5]);
        assert_eq!(choose(&scans, Some(&scans[1]), Moment::Reflectivity)[0].newest_ms, scans[1].start_ms);
        assert!(choose(&scans, None, Moment::Velocity).is_empty());
    }

    #[test]
    fn the_slice_is_made_again_only_when_what_it_shows_changes() {
        let mut s = State::new();
        (s.site, s.size) = (site(), [1280.0, 820.0]);
        s.radar.scans = example(60_000.0, NOW);
        let View { from, to, .. } = view(Product::Reflectivity);
        s.section = Some(Section::between(from, to));
        let first = s.slice([40, 30]).unwrap();
        assert!(first.echoes && first.tilts == 14);
        assert!(Arc::ptr_eq(&first, &s.slice([40, 30]).unwrap()));
        s.product = Product::Velocity;
        let second = s.slice([40, 30]).unwrap();
        assert!(!Arc::ptr_eq(&first, &second));
        s.radar.scans[3].sweeps[Moment::Velocity as usize] = Some(even(Moment::Velocity, VELOCITY, 1.8, NOW, None));
        assert!(!Arc::ptr_eq(&second, &s.slice([40, 30]).unwrap()), "new radials");
    }

    #[test]
    fn the_section_takes_two_clicks_hides_over_the_country_and_clears_at_another_radar() {
        let mut s = State::new();
        s.size = [1280.0, 820.0];
        s.toggle_measure();
        s.toggle_section();
        assert!(s.measure.is_none());
        let press = |s: &mut State, at: [f32; 2]| {
            s.drag_measure(Phase::Down, at);
            if !s.drag_measure(Phase::Up, at) {
                s.click(at, 1);
            }
        };
        press(&mut s, [500.0, 300.0]);
        assert!(s.slice([40, 30]).is_none());
        press(&mut s, [800.0, 420.0]);
        let [x, y] = s.camera.project(s.section_ends().unwrap().1, s.size);
        assert!((x - 800.0).abs() < 0.5 && (y - 420.0).abs() < 0.5);
        s.national = true;
        assert!(s.sectioning().is_none() && s.section_ends().is_none());
        s.national = false;
        assert!(s.section_ends().is_some());
        s.open_site(geo::site(if s.site.id == "KFWS" { "KTLX" } else { "KFWS" }).unwrap());
        assert!(s.sectioning().is_some_and(|c| c.line.from.is_none()), "still on, for a line here");
        s.toggle_section();
        assert!(s.section.is_none());
    }
}
