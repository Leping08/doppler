//! The air above one spot, from the ground up, and what follows from it: where cloud would form, the energy a storm could
//! draw on and what holds it back, where it freezes, and how the wind changes.
//!
//! Air that rises is followed as forecasters do. It cools as dry air does until its moisture condenses (Bolton 1980, equation
//! 15), then along a pseudoadiabat, whose rain falls out as it forms. Its buoyancy counts the lightness of the moisture in it and
//! in the air around it (Doswell and Rasmussen 1994). Vapour pressure is over liquid water throughout (Bolton 1980, equation 10).

use crate::geo;

const KELVIN: f64 = 273.15;
const GRAVITY: f64 = 9.80665;
/// Dry air's gas constant, and what it takes to warm it and water vapour, in J/kg/K.
const DRY_AIR: f64 = 287.047;
const HEAT: f64 = 1004.67;
const VAPOUR_HEAT: f64 = 1860.0;
/// How much a molecule of water weighs beside one of air.
const WATER_TO_AIR: f64 = 0.621_98;
/// Air this far above the ground may be what feeds a storm, in hPa.
const LOWEST: f64 = 300.0;
/// How finely rising air is followed, in hPa.
const STEP: f64 = 5.0;

/// One height in the profile.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Level {
    pub hpa: f64,
    /// Above the sea.
    pub height_m: f64,
    pub temp_c: f64,
    /// `None` where there's next to no moisture, or the model doesn't say.
    pub dew_c: Option<f64>,
    /// Toward true east and north, in m/s.
    pub wind: Option<[f64; 2]>,
}

impl Level {
    /// How fast the wind blows, in m/s, and the bearing it blows from.
    pub fn wind_from(&self) -> Option<[f64; 2]> {
        self.wind.map(speed_from)
    }

    fn virtual_k(&self) -> f64 {
        virtual_k(self.temp_c, self.dew_c.map_or(0.0, vapour), self.hpa)
    }

    /// The temperature it would have if all its moisture gave up its heat and it came down to 1000 hPa, in kelvins
    /// (Bolton 1980, equation 43). The highest rises most readily.
    fn warmth(&self) -> f64 {
        let Some(dew_c) = self.dew_c else { return 0.0 };
        let ratio = mixing_ratio(vapour(dew_c), self.hpa);
        let condenses = condenses_k(self.temp_c, dew_c);
        let dry = (self.temp_c + KELVIN) * (1000.0 / self.hpa).powf(0.2854 * (1.0 - 0.28 * ratio));
        dry * ((3376.0 / condenses - 2.54) * ratio * (1.0 + 0.81 * ratio)).exp()
    }
}

pub fn speed_from([east, north]: [f64; 2]) -> [f64; 2] {
    [east.hypot(north), geo::bearing(-east, -north)]
}

/// The pressure of water vapour in saturated air, in hPa.
pub fn vapour(temp_c: f64) -> f64 {
    6.112 * (17.67 * temp_c / (temp_c + 243.5)).exp()
}

/// The temperature at which vapour of this pressure would condense, if there's enough to speak of.
pub fn dew_point(vapour_hpa: f64) -> Option<f64> {
    let log = (vapour_hpa / 6.112).ln();
    let dew_c = 243.5 * log / (17.67 - log);
    // Far below any the air has, the formula turns over.
    (vapour_hpa > 1e-6 && dew_c > -120.0).then_some(dew_c)
}

/// From relative humidity over liquid water, in percent.
pub fn dew_from_humidity(temp_c: f64, percent: f64) -> Option<f64> {
    dew_point(vapour(temp_c) * percent.min(100.0) / 100.0)
}

/// From kilograms of vapour in each kilogram of air. Models carry a little more than saturated air holds, or less than none.
pub fn dew_from_moisture(temp_c: f64, share: f64, hpa: f64) -> Option<f64> {
    dew_point(share * hpa / (WATER_TO_AIR + (1.0 - WATER_TO_AIR) * share)).map(|dew_c| dew_c.min(temp_c))
}

/// Kilograms of vapour to each kilogram of dry air.
fn mixing_ratio(vapour_hpa: f64, hpa: f64) -> f64 {
    // High up, water would boil before it's saturated.
    WATER_TO_AIR * vapour_hpa / (hpa - vapour_hpa).max(vapour_hpa)
}

/// The temperature at which dry air would be as light, in kelvins.
fn virtual_k(temp_c: f64, vapour_hpa: f64, hpa: f64) -> f64 {
    let ratio = mixing_ratio(vapour_hpa, hpa);
    (temp_c + KELVIN) * (1.0 + ratio / WATER_TO_AIR) / (1.0 + ratio)
}

/// The temperature at which rising air's moisture condenses, in kelvins.
fn condenses_k(temp_c: f64, dew_c: f64) -> f64 {
    let (temp, dew) = (temp_c + KELVIN, dew_c.min(temp_c) + KELVIN);
    1.0 / (1.0 / (dew - 56.0) + (temp / dew).ln() / 800.0) + 56.0
}

/// The temperature at a pressure of dry air that rose or sank from another.
pub fn dry_c(temp_c: f64, from_hpa: f64, to_hpa: f64) -> f64 {
    (temp_c + KELVIN) * (to_hpa / from_hpa).powf(DRY_AIR / HEAT) - KELVIN
}

/// The same for saturated air, whose rain falls out as it forms (the pseudoadiabatic lapse rate in the AMS's glossary, by
/// pressure instead of height).
pub fn moist_c(temp_c: f64, from_hpa: f64, to_hpa: f64) -> f64 {
    // How fast it warms with the logarithm of the pressure.
    let slope = |log: f64, temp: f64| {
        let ratio = mixing_ratio(vapour(temp - KELVIN), log.exp());
        // The colder water is, the more it takes to turn it to vapour (Bolton 1980, equation 2).
        let latent = 2.501e6 - 2370.0 * (temp - KELVIN);
        let warms = DRY_AIR * temp * (1.0 + ratio / WATER_TO_AIR) * (1.0 + latent * ratio / (DRY_AIR * temp));
        warms / (HEAT + VAPOUR_HEAT * ratio + latent * latent * ratio * (WATER_TO_AIR + ratio) / (DRY_AIR * temp * temp))
    };
    let (from, to) = (from_hpa.ln(), to_hpa.ln());
    let steps = ((to - from).abs() / 0.02).ceil().max(1.0);
    let step = (to - from) / steps;
    let mut temp = temp_c + KELVIN;
    for n in 0..steps as usize {
        let log = from + n as f64 * step;
        let a = slope(log, temp);
        let b = slope(log + step / 2.0, temp + a * step / 2.0);
        let c = slope(log + step / 2.0, temp + b * step / 2.0);
        let d = slope(log + step, temp + c * step);
        temp += (a + 2.0 * b + 2.0 * c + d) * step / 6.0;
    }
    temp - KELVIN
}

/// The dew point along a line of constant moisture, given in kilograms to the kilogram of dry air.
pub fn mixing_c(ratio: f64, hpa: f64) -> f64 {
    dew_point(ratio * hpa / (WATER_TO_AIR + ratio)).unwrap_or(-120.0)
}

/// A height that means something, by both its measures.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mark {
    pub hpa: f64,
    /// Above the ground.
    pub up_m: f64,
}

/// Air lifted from one height, and how it fares.
#[derive(Clone, Debug)]
pub struct Lift {
    pub from: Mark,
    /// Where its moisture condenses: a storm's cloud base.
    pub cloud: Mark,
    /// Where it starts to rise by itself, and where it stops, if it ever does. One that's still rising at the top of the profile
    /// is taken to stop there.
    pub free: Option<[Mark; 2]>,
    /// The energy it gains in between, in J/kg.
    pub energy: f64,
    /// The energy it takes to lift it that far, in J/kg, from nought up.
    pub cap: f64,
    /// Its pressure and temperature on the way.
    pub path: Vec<[f64; 2]>,
}

/// Where the air is above freezing.
#[derive(Clone, Debug, PartialEq)]
pub enum Freezing {
    /// At the ground and everywhere above it.
    Throughout,
    /// Nowhere.
    Never,
    /// Up to this height above the ground, in metres.
    Above(f64),
    /// It's freezing at the ground, or in a layer over it, with warmer air on top: snow melts in it and may freeze again.
    WarmLayer { from_m: f64, to_m: f64, warmest_c: f64, ground_c: f64 },
}

/// The profile itself, from the ground up.
#[derive(Clone, Debug, PartialEq)]
pub struct Profile {
    levels: Vec<Level>,
}

impl Profile {
    /// From the values just above the ground, and those at each pressure. Levels that would be underground are left out: models
    /// make those up.
    pub fn new(ground: Level, mut above: Vec<Level>) -> Option<Self> {
        let sound = |level: &Level| level.temp_c.is_finite() && level.height_m.is_finite() && (0.1..1100.0).contains(&level.hpa);
        above.retain(|level| sound(level) && level.hpa < ground.hpa && level.height_m > ground.height_m);
        above.sort_by(|a, b| b.hpa.total_cmp(&a.hpa));
        // A handful would draw as a line, but say little.
        (sound(&ground) && above.len() >= 5).then(|| Self { levels: std::iter::once(ground).chain(above).collect() })
    }

    /// The ground first. There are always a few.
    pub fn levels(&self) -> &[Level] {
        &self.levels
    }

    pub fn ground(&self) -> &Level {
        &self.levels[0]
    }

    fn top(&self) -> &Level {
        &self.levels[self.levels.len() - 1]
    }

    /// The two levels a height above the ground lies between, and how far it is from the first to the second.
    fn between(&self, up_m: f64) -> Option<([&Level; 2], f64)> {
        let height = self.ground().height_m + up_m;
        let pair = self.levels.windows(2).find(|pair| (pair[0].height_m..=pair[1].height_m).contains(&height))?;
        Some(([&pair[0], &pair[1]], (height - pair[0].height_m) / (pair[1].height_m - pair[0].height_m).max(1e-6)))
    }

    /// The wind at a height above the ground, toward east and north in m/s.
    pub fn wind_at(&self, up_m: f64) -> Option<[f64; 2]> {
        let ([low, high], along) = self.between(up_m)?;
        let (low, high) = (low.wind?, high.wind?);
        Some([0, 1].map(|n| low[n] + (high[n] - low[n]) * along))
    }

    /// The temperature, the vapour's pressure and the height at a pressure. All run evenly with its logarithm, but for the vapour,
    /// whose dew point does.
    pub fn at(&self, hpa: f64) -> Level {
        let above = self.levels.partition_point(|level| level.hpa >= hpa).clamp(1, self.levels.len() - 1);
        let (low, high) = (self.levels[above - 1], self.levels[above]);
        let along = ((low.hpa / hpa).ln() / (low.hpa / high.hpa).ln()).clamp(0.0, 1.0);
        let mix = |a: f64, b: f64| a + (b - a) * along;
        let dew_c = low.dew_c.zip(high.dew_c).map(|(a, b)| mix(a, b)).or(if along < 0.5 { low.dew_c } else { high.dew_c });
        Level { hpa, height_m: mix(low.height_m, high.height_m), temp_c: mix(low.temp_c, high.temp_c), dew_c, wind: None }
    }

    /// The pressure at a height above the ground.
    pub fn hpa_at(&self, up_m: f64) -> Option<f64> {
        let ([low, high], along) = self.between(up_m)?;
        Some(low.hpa * (high.hpa / low.hpa).powf(along))
    }

    fn mark(&self, hpa: f64) -> Mark {
        Mark { hpa, up_m: (self.at(hpa).height_m - self.ground().height_m).max(0.0) }
    }

    /// What becomes of the air that would rise most readily: the warmest and dampest of the lowest 300 hPa. That's at the
    /// ground on most afternoons, and above the chilled air of a night. If none would, it's the air at the ground.
    pub fn most_unstable(&self) -> Option<Lift> {
        let most = self.ground().hpa - LOWEST;
        let from = self.levels.iter().filter(|level| level.hpa >= most && level.dew_c.is_some()).max_by(|a, b| a.warmth().total_cmp(&b.warmth()))?;
        self.lift(*from).filter(|lift| lift.free.is_some()).or_else(|| self.lift(*self.ground()))
    }

    /// Lifts air of this temperature and dew point from this pressure to the top.
    fn lift(&self, from: Level) -> Option<Lift> {
        let dew_c = from.dew_c?.min(from.temp_c);
        let ratio = mixing_ratio(vapour(dew_c), from.hpa);
        let cloud_c = condenses_k(from.temp_c, dew_c) - KELVIN;
        let cloud = from.hpa * ((cloud_c + KELVIN) / (from.temp_c + KELVIN)).powf(HEAT / DRY_AIR);
        let top = self.top().hpa;
        if cloud <= top || from.hpa <= top {
            return None;
        }
        let first = (from.hpa / STEP).ceil() as usize - 1;
        let mut stops: Vec<f64> =
            std::iter::once(from.hpa).chain((1..=first).rev().map(|n| n as f64 * STEP).filter(|hpa| *hpa > top)).chain([top, cloud]).collect();
        stops.sort_by(|a, b| b.total_cmp(a));
        stops.dedup();
        // Each stop's pressure, and how hard the air is pushed up there, in J/kg for each unit of the pressure's logarithm.
        let (mut path, mut pushes) = (Vec::new(), Vec::new());
        let mut temp_c = from.temp_c;
        for (i, hpa) in stops.iter().copied().enumerate() {
            let vapour_hpa = if hpa >= cloud {
                temp_c = dry_c(from.temp_c, from.hpa, hpa);
                ratio * hpa / (WATER_TO_AIR + ratio)
            } else {
                temp_c = moist_c(temp_c, stops[i - 1], hpa);
                vapour(temp_c)
            };
            path.push([hpa, temp_c]);
            pushes.push([hpa, DRY_AIR * (virtual_k(temp_c, vapour_hpa, hpa) - self.at(hpa).virtual_k())]);
        }
        let (free, energy, cap) = free_stretch(&pushes, cloud);
        // Less than a joule is a stir and no rise.
        let free = free.filter(|_| energy >= 1.0).map(|ends| ends.map(|hpa| self.mark(hpa)));
        Some(Lift { from: self.mark(from.hpa), cloud: self.mark(cloud), free, energy, cap, path })
    }

    pub fn freezing(&self) -> Freezing {
        let ground = self.ground();
        let crossings: Vec<f64> = self
            .levels
            .windows(2)
            .filter(|pair| (pair[0].temp_c > 0.0) != (pair[1].temp_c > 0.0))
            .map(|pair| pair[0].height_m + (pair[1].height_m - pair[0].height_m) * pair[0].temp_c / (pair[0].temp_c - pair[1].temp_c) - ground.height_m)
            .collect();
        match crossings[..] {
            [] if ground.temp_c > 0.0 => Freezing::Throughout,
            [] => Freezing::Never,
            [up_m] if ground.temp_c > 0.0 => Freezing::Above(up_m),
            // It never freezes again, which is past belief.
            [_] => Freezing::Throughout,
            [.., from_m, to_m] => {
                let inside = self.levels.iter().filter(|level| (from_m..to_m).contains(&(level.height_m - ground.height_m)));
                let warmest_c = inside.map(|level| level.temp_c).fold(0.0, f64::max);
                Freezing::WarmLayer { from_m, to_m, warmest_c, ground_c: ground.temp_c }
            }
        }
    }

    /// How the wind 6 km up differs from the ground's, toward east and north in m/s.
    pub fn shear(&self) -> Option<[f64; 2]> {
        let (low, high) = (self.ground().wind?, self.wind_at(6000.0)?);
        Some([high[0] - low[0], high[1] - low[1]])
    }

    /// How deep the water would lie if all the moisture overhead fell, in millimetres.
    pub fn water_mm(&self) -> f64 {
        let share = |level: &Level| level.dew_c.map_or(0.0, |dew_c| 1.0 - 1.0 / (1.0 + mixing_ratio(vapour(dew_c), level.hpa)));
        // Kilograms to the square metre are millimetres.
        self.levels.windows(2).map(|pair| (share(&pair[0]) + share(&pair[1])) / 2.0 * (pair[0].hpa - pair[1].hpa) * 100.0 / GRAVITY).sum()
    }
}

/// The stretch above the cloud's base that gives rising air the most energy in all, with that energy and what it takes to get
/// there. A thin lid inside it that the air's own speed would carry it through doesn't end it, and a puff of energy below a
/// strong lid doesn't start it.
fn free_stretch(pushes: &[[f64; 2]], cloud: f64) -> (Option<[f64; 2]>, f64, f64) {
    // Split where the push changes sides, so that each piece is all up or all down.
    let mut pieces: Vec<([f64; 2], f64)> = Vec::new();
    for pair in pushes.windows(2) {
        let ([from, push], [to, next]) = (pair[0], pair[1]);
        let deep = (from / to).ln();
        if push * next < 0.0 {
            let along = push / (push - next);
            let turn = from * (-deep * along).exp();
            pieces.push(([from, turn], push / 2.0 * deep * along));
            pieces.push(([turn, to], next / 2.0 * deep * (1.0 - along)));
        } else {
            pieces.push(([from, to], (push + next) / 2.0 * deep));
        }
    }
    let first = pieces.partition_point(|([from, _], _)| *from > cloud);
    let (mut best, mut sum, mut start) = ((0.0, 0, 0), 0.0, first);
    for (i, (_, work)) in pieces.iter().enumerate().skip(first) {
        if sum <= 0.0 {
            (sum, start) = (0.0, i);
        }
        sum += work;
        if sum > best.0 {
            best = (sum, start, i + 1);
        }
    }
    let (_, start, end) = best;
    if end == 0 {
        return (None, 0.0, 0.0);
    }
    let energy = pieces[start..end].iter().map(|(_, work)| work.max(0.0)).sum();
    let cap = pieces[..start].iter().map(|(_, work)| (-work).max(0.0)).sum();
    (Some([pieces[start].0[0], pieces[end - 1].0[1]]), energy, cap)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sounding::example::Example;

    fn close(a: f64, b: f64, by: f64) -> bool {
        (a - b).abs() <= by
    }

    fn level(hpa: f64, height_m: f64, temp_c: f64, dew_c: f64) -> Level {
        Level { hpa, height_m, temp_c, dew_c: Some(dew_c), wind: None }
    }

    /// Bolton's own table 1, which is from exact sums.
    #[test]
    fn vapour_pressure_and_dew_point_match_the_tables() {
        for (temp_c, hpa) in [(-30.0, 0.5087), (-20.0, 1.2540), (0.0, 6.1121), (20.0, 23.388), (30.0, 42.452)] {
            assert!(close(vapour(temp_c) / hpa, 1.0, 0.004), "{temp_c}: {}", vapour(temp_c));
            assert!(close(dew_point(vapour(temp_c)).unwrap(), temp_c, 1e-9));
        }
        assert!(close(dew_from_humidity(20.0, 50.0).unwrap(), 9.27, 0.02));
        assert_eq!((dew_from_humidity(-60.0, 0.0), dew_from_moisture(-60.0, -1e-6, 200.0)), (None, None), "no moisture has no dew point");
        assert_eq!(dew_from_moisture(10.0, 0.02, 1000.0), Some(10.0), "none is over the temperature");
        assert!(close(dew_from_moisture(25.0, 0.010, 1000.0).unwrap(), 14.01, 0.01));
    }

    #[test]
    fn rising_air_cools_as_the_published_curves_have_it() {
        assert!(close(dry_c(20.0, 1000.0, 500.0), -32.7, 0.1));
        assert!(close(condenses_k(20.0, 20.0) - KELVIN, 20.0, 1e-9), "saturated air condenses where it is");
        // Air as warm by Bolton's equation 43, worked out apart from this.
        for (start, hpa, wanted) in [(10.0, 500.0, -25.81), (20.0, 700.0, 6.18), (20.0, 500.0, -8.72), (28.0, 500.0, 4.19), (28.0, 300.0, -17.21)] {
            let there = moist_c(start, 1000.0, hpa);
            assert!(close(there, wanted, 0.12), "{start} comes to {there} at {hpa}");
            assert!(close(moist_c(there, hpa, 1000.0), start, 1e-3), "and back");
        }
    }

    #[test]
    fn levels_below_the_ground_are_left_out() {
        let ground = level(850.0, 1500.0, 20.0, 5.0);
        let made_up = [level(1000.0, 100.0, 30.0, 6.0), level(850.0, 1500.0, 21.0, 5.0), level(849.9, 1499.0, 21.0, 5.0)];
        let above: Vec<Level> = (2..8).map(|n| level(900.0 - n as f64 * 80.0, n as f64 * 900.0, 20.0 - n as f64 * 6.0, -10.0)).collect();
        let profile = Profile::new(ground, made_up.into_iter().chain(above.iter().rev().copied()).collect()).unwrap();
        assert_eq!(profile.ground(), &ground);
        assert_eq!(&profile.levels()[1..], &above[..], "from the ground up, whatever order they came in");
        assert!(Profile::new(ground, made_up.to_vec()).is_none(), "nothing above the ground");
        assert!(Profile::new(level(850.0, 1500.0, f64::NAN, 5.0), above).is_none());
    }

    /// The numbers are from sums made apart from these, with Bolton's equation 43 at every hPa. MetPy's are within 5% of them.
    #[test]
    fn a_stormy_evening_has_energy_and_a_strong_cap_holds_it_back() {
        for (example, energy, cap, marks) in [(Example::Stormy, 4344.7, 38.7, [863.2, 788.0, 176.0]), (Example::Capped, 3351.7, 165.4, [659.6, 649.0, 183.0])] {
            let lift = example.profile().most_unstable().unwrap();
            let [free, stop] = lift.free.unwrap();
            assert!(close(lift.energy / energy, 1.0, 0.01) && close(lift.cap, cap, 1.0), "{} {}", lift.energy, lift.cap);
            for (mark, hpa) in [lift.cloud, free, stop].iter().zip(marks) {
                assert!(close(mark.hpa, hpa, 1.5), "{mark:?} {hpa}");
            }
            assert_eq!(lift.from.up_m, 0.0, "the ground's air is the warmest and dampest");
        }
        let icy = Example::Icy.profile().most_unstable().unwrap();
        assert!(icy.energy < 1.0 && icy.free.is_none() && icy.from.up_m == 0.0, "nothing rises, so it's the ground's air");
    }

    #[test]
    fn a_thin_lid_neither_ends_the_rise_nor_starts_it() {
        // By the logarithm of the pressure, each step is as deep.
        let steps = |pushes: &[f64]| -> Vec<[f64; 2]> { pushes.iter().enumerate().map(|(i, push)| [1000.0 * (-0.1 * i as f64).exp(), *push]).collect() };
        let hpa = |i: f64| 1000.0 * (-0.1 * i).exp();
        let (free, energy, cap) = free_stretch(&steps(&[-10.0, -10.0, 10.0, 50.0, 50.0, -5.0, 50.0, 50.0, -50.0, -50.0]), 1000.0);
        let [from, to] = free.unwrap();
        assert!(close(from, hpa(1.5), 0.01) && close(to, hpa(7.5), 0.01), "{from} {to}");
        assert!(close(energy, 19.045, 0.001) && close(cap, 1.25, 1e-6), "{energy} {cap}");
        let (free, _, cap) = free_stretch(&steps(&[-10.0, 2.0, -100.0, -100.0, 100.0, 100.0, 100.0, -100.0]), 1000.0);
        assert!(close(free.unwrap()[0], hpa(3.5), 0.01) && cap > 15.0, "a puff below a strong lid isn't the start");
        assert_eq!(free_stretch(&steps(&[-10.0, -5.0, -1.0, -20.0]), 1000.0), (None, 0.0, 0.0));
        // Warm air next to hot ground isn't a cloud yet.
        assert_eq!(free_stretch(&steps(&[40.0, 20.0, -5.0, -20.0]), hpa(2.5)).0, None);
    }

    #[test]
    fn the_freezing_level_minds_a_warm_layer_aloft() {
        assert!(matches!(Example::Stormy.profile().freezing(), Freezing::Above(up_m) if (3600.0..3700.0).contains(&up_m)));
        let Freezing::WarmLayer { from_m, to_m, warmest_c, ground_c } = Example::Icy.profile().freezing() else { panic!("it has one") };
        assert!(from_m < 1000.0 && to_m > 2000.0 && warmest_c == 5.2 && ground_c == -2.8, "{from_m} {to_m}");
        let cold: Vec<Level> = (1..8).map(|n| level(1000.0 - n as f64 * 100.0, n as f64 * 1000.0, -10.0 - n as f64, -20.0)).collect();
        assert_eq!(Profile::new(level(1000.0, 0.0, -5.0, -9.0), cold.clone()).unwrap().freezing(), Freezing::Never);
        assert_eq!(Profile::new(level(1000.0, 0.0, 5.0, -9.0), cold).unwrap().freezing(), Freezing::Above(1000.0 * 5.0 / 16.0));
    }

    #[test]
    fn winds_are_named_for_where_they_come_from() {
        let [speed, from] = speed_from([-3.0, 0.0]);
        assert!(speed == 3.0 && close(from, 90.0, 1e-9), "an east wind blows toward the west");
        let shear = Example::Stormy.profile().shear().unwrap();
        assert!((25.0..35.0).contains(&shear[0].hypot(shear[1])), "{shear:?}");
        let profile = Example::Stormy.profile();
        assert_eq!(profile.wind_at(0.0), profile.ground().wind);
        assert_eq!(profile.wind_at(90_000.0), None, "over the top");
    }
}
