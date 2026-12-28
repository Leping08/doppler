//! Where things go on a skew-T log-p diagram: pressure falls upward with its logarithm, as it does with height, and lines of
//! equal temperature lean to the right, so that a profile stays on the page.

use super::profile::{Level, Lift, Profile, dry_c, mixing_c, moist_c};

/// The bottom and top, in hPa.
const BOTTOM: f64 = 1050.0;
const TOP: f64 = 100.0;
/// Degrees that a line of equal temperature moves to the right as the pressure's logarithm falls by one.
const LEAN: f64 = 36.0;
/// Degrees across the bottom, and where that starts, unless a profile needs more room.
const ACROSS: f64 = 82.0;
const LEFT: f64 = -36.0;

/// The pressures that have a line.
pub const PRESSURES: [f64; 7] = [1000.0, 850.0, 700.0, 500.0, 300.0, 200.0, 100.0];

type Line = Vec<[f32; 2]>;

/// A temperature that has a line, and the line's ends.
pub type Isotherm = (i32, [[f32; 2]; 2]);

pub struct Chart {
    size: [f32; 2],
    left: f64,
    across: f64,
}

impl Chart {
    /// One of this size, moved along so that the profile and the air rising through it fit.
    pub fn fit(profile: &Profile, lift: Option<&Lift>, size: [f32; 2]) -> Self {
        let leant = |temp_c: f64, hpa: f64| temp_c + LEAN * (BOTTOM / hpa).ln();
        let temps = profile.levels().iter().filter(|level| level.hpa >= TOP).map(|level| leant(level.temp_c, level.hpa));
        let rising = lift.iter().filter(|lift| lift.free.is_some()).flat_map(|lift| &lift.path).map(|[hpa, temp_c]| leant(*temp_c, *hpa));
        let (least, most) = temps.chain(rising).fold((f64::MAX, f64::MIN), |(least, most), at| (least.min(at), most.max(at)));
        // Room for the dew point to the left, and what's written to the right.
        let (least, most) = (least - 8.0, most + ACROSS / 8.0);
        let across = ACROSS.max(most - least);
        let left = if least < LEFT { least } else { LEFT.max(most - across) };
        Self { size, left, across }
    }

    pub fn y(&self, hpa: f64) -> f32 {
        self.size[1] * ((hpa / TOP).ln() / (BOTTOM / TOP).ln()) as f32
    }

    pub fn at(&self, temp_c: f64, hpa: f64) -> [f32; 2] {
        let across = (temp_c + LEAN * (BOTTOM / hpa).ln() - self.left) / self.across;
        [self.size[0] * across as f32, self.y(hpa)]
    }

    /// The pressure so far down, from 0 at the top to 1 at the bottom.
    pub fn hpa(down: f32) -> f64 {
        TOP * (BOTTOM / TOP).powf(down as f64)
    }

    fn trace(&self, bottom: f64, top: f64, temp_c: impl Fn(f64) -> f64) -> Line {
        const STEPS: usize = 24;
        let hpa = |i: usize| bottom * (top / bottom).powf(i as f64 / STEPS as f64);
        (0..=STEPS).map(|i| self.at(temp_c(hpa(i)), hpa(i))).collect()
    }

    /// Every ten degrees, as far as they're on the page.
    pub fn isotherms(&self) -> Vec<Isotherm> {
        let temps = (-13..=6).map(|tens| tens * 10);
        temps
            .map(|temp| (temp, [self.at(temp as f64, BOTTOM), self.at(temp as f64, TOP)]))
            .filter(|(_, [low, high])| high[0] > 0.0 && low[0] < self.size[0])
            .collect()
    }

    /// How dry air cools as it rises.
    pub fn dry_lines(&self) -> Vec<Line> {
        (-1..=8).map(|n| self.trace(BOTTOM, TOP, |hpa| dry_c(n as f64 * 20.0, 1000.0, hpa))).collect()
    }

    /// How air does whose moisture condenses.
    pub fn moist_lines(&self) -> Vec<Line> {
        [-8.0, 0.0, 8.0, 16.0, 24.0, 32.0].into_iter().map(|start| self.trace(BOTTOM, 200.0, |hpa| moist_c(start, 1000.0, hpa))).collect()
    }

    /// Equal moisture: 1, 2, 4, 8 and 16 grams to the kilogram.
    pub fn mixing_lines(&self) -> Vec<Line> {
        [1.0, 2.0, 4.0, 8.0, 16.0].into_iter().map(|grams| self.trace(BOTTOM, 600.0, |hpa| mixing_c(grams / 1000.0, hpa))).collect()
    }

    pub fn temperature(&self, profile: &Profile) -> Line {
        self.drawn(profile).map(|level| self.at(level.temp_c, level.hpa)).collect()
    }

    /// In pieces, where the air is too dry to have one.
    pub fn dew_point(&self, profile: &Profile) -> Vec<Line> {
        let levels: Vec<&Level> = self.drawn(profile).collect();
        let pieces = levels.split(|level| level.dew_c.is_none()).filter(|piece| piece.len() > 1);
        pieces.map(|piece| piece.iter().filter_map(|level| Some(self.at(level.dew_c?, level.hpa))).collect()).collect()
    }

    fn drawn<'a>(&self, profile: &'a Profile) -> impl Iterator<Item = &'a Level> {
        profile.levels().iter().filter(|level| level.hpa >= TOP)
    }

    /// The way of the rising air, as far as it goes by itself. Air that never does is followed until its moisture condenses, and
    /// may have gone too short a way by then to see.
    pub fn rising(&self, lift: &Lift) -> Option<Line> {
        /// Two dashes, in points.
        const SEEN: f32 = 14.0;
        let end = lift.free.map_or(lift.cloud, |[_, stop]| stop).hpa;
        let line: Line = lift.path.iter().filter(|[hpa, _]| *hpa >= end - 1.0).map(|[hpa, temp_c]| self.at(*temp_c, *hpa)).collect();
        let long: f32 = line.windows(2).map(|pair| (pair[1][0] - pair[0][0]).hypot(pair[1][1] - pair[0][1])).sum();
        (long >= SEEN).then_some(line)
    }

    /// Between the rising air and the air around it: where it's pushed up, and where it's held down. Each has its two sides.
    pub fn pushes(&self, profile: &Profile, lift: &Lift) -> [Vec<[Line; 2]>; 2] {
        let Some([free, stop]) = lift.free else { return Default::default() };
        let mut areas: [Vec<[Line; 2]>; 2] = Default::default();
        for (area, (from, to)) in areas.iter_mut().zip([(free.hpa, stop.hpa), (lift.path[0][0], free.hpa)]) {
            let sides = lift.path.iter().filter(|[hpa, _]| (to..=from).contains(hpa)).map(|[hpa, temp_c]| {
                let around = profile.at(*hpa).temp_c;
                // Only its own side: the lines leave out the lightness of moisture, which the sums count.
                let inner = if from == free.hpa { temp_c.max(around) } else { temp_c.min(around) };
                (self.at(inner, *hpa), self.at(around, *hpa))
            });
            let (inner, outer): (Line, Line) = sides.unzip();
            if inner.len() > 1 {
                area.push([inner, outer]);
            }
        }
        areas
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sounding::example::Example;

    #[test]
    fn pressure_falls_upward_and_equal_temperatures_lean_right() {
        let chart = Chart::fit(&Example::Stormy.profile(), None, [200.0, 300.0]);
        assert!(chart.y(BOTTOM) == 300.0 && chart.y(TOP) == 0.0);
        assert!((chart.y(500.0) / 300.0 - (5f32.ln() / 10.5f32.ln())).abs() < 1e-5);
        let [low, high] = [chart.at(0.0, 1000.0), chart.at(0.0, 300.0)];
        assert!(high[0] > low[0] + 50.0 && high[1] < low[1]);
        assert!((Chart::hpa(chart.y(700.0) / 300.0) - 700.0).abs() < 0.01);
    }

    #[test]
    fn every_profile_stays_on_the_page() {
        let bitter = {
            let icy = Example::Icy.profile();
            let colder: Vec<Level> = icy.levels().iter().map(|level| Level { temp_c: level.temp_c - 40.0, dew_c: None, ..*level }).collect();
            Profile::new(colder[0], colder[1..].to_vec()).unwrap()
        };
        for profile in [Example::Stormy.profile(), Example::Capped.profile(), Example::Icy.profile(), bitter] {
            let lift = profile.most_unstable();
            let chart = Chart::fit(&profile, lift.as_ref(), [200.0, 300.0]);
            let on_page = |line: &Line| line.iter().all(|[x, y]| (0.0..=200.0).contains(x) && (0.0..=300.0).contains(y));
            assert!(on_page(&chart.temperature(&profile)));
            assert!(lift.and_then(|lift| chart.rising(&lift)).is_none_or(|line| on_page(&line)));
        }
    }

    #[test]
    fn a_rise_too_short_to_see_has_no_line() {
        let drawn = |example: Example| {
            let profile = example.profile();
            let lift = profile.most_unstable().unwrap();
            Chart::fit(&profile, Some(&lift), [230.0, 330.0]).rising(&lift).is_some()
        };
        assert!(drawn(Example::Stormy) && drawn(Example::Capped));
        assert!(!drawn(Example::Icy), "its moisture condenses as soon as it's lifted");
    }

    #[test]
    fn the_storm_energy_is_shaded_only_where_there_is_any() {
        let shaded = |example: Example| {
            let profile = example.profile();
            let lift = profile.most_unstable().unwrap();
            Chart::fit(&profile, Some(&lift), [200.0, 300.0]).pushes(&profile, &lift).map(|areas| areas.len())
        };
        assert_eq!((shaded(Example::Stormy), shaded(Example::Icy)), ([1, 1], [0, 0]));
    }
}
