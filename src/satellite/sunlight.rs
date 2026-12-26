//! How high the sun is, so that a visible picture is as bright in winter or late in the day as at noon
//! in summer, and so that night never passes for clear sky. And how blue the air itself is, which a true
//! colour picture has to take off to show what's under it.

use super::kind::Scale;

/// The sine of the lowest sun a visible picture is any use under: about 3 degrees up. The shader has the same.
pub const LOWEST: f32 = 0.052;
/// Under a sun lower than this, a picture is left to dim. Its haze and noise would only grow. Where there's
/// infrared for the night, it has given way to it entirely by the time the sun is down to the lowest. The
/// shader has the same.
pub const DIMS: f32 = 0.13;
/// How much of the light at each of channels 1, 2 and 3 clear air scatters, looking straight down through
/// all of it: Hansen and Travis's formula, at 0.47, 0.64 and 0.865 micrometres.
const AIR: [f32; 3] = [0.185, 0.054, 0.0156];

/// The sine of the sun's height over a place, in degrees: below zero at night. Good to a tenth of a
/// degree or so.
pub fn height(ms: i64, lat: f64, lon: f64) -> f64 {
    let ([x, y, z], [a, b, c]) = (sun(ms), up(lat, lon));
    x * a + y * b + z * c
}

/// The way up from a place, from the Earth's centre: towards 0 east, 90 east and the north pole.
fn up(lat: f64, lon: f64) -> [f64; 3] {
    let (lat, lon) = (lat.to_radians(), lon.to_radians());
    [lat.cos() * lon.cos(), lat.cos() * lon.sin(), lat.sin()]
}

/// The way to the sun, on the same axes.
pub fn sun(ms: i64) -> [f64; 3] {
    // Days since noon on 1 January 2000. From the Astronomical Almanac's short formula.
    let days = ms as f64 / 86_400_000.0 - 10_957.5;
    let turn = (357.528 + 0.985_600_3 * days).to_radians();
    let along = (280.46 + 0.985_647_4 * days + 1.915 * turn.sin() + 0.02 * (2.0 * turn).sin()).to_radians();
    let tilt = (23.439 - 4e-7 * days).to_radians();
    let (north, east) = ((tilt.sin() * along.sin()).asin(), (tilt.cos() * along.sin()).atan2(along.cos()));
    // Where on Earth it's overhead.
    let lon = east - ((18.697_374_558 + 24.065_709_824_419_08 * days) * 15.0).rem_euclid(360.0).to_radians();
    up(north.to_degrees(), lon.to_degrees())
}

/// The light that clear air alone sends to a satellite, at channels 1, 2 and 3, as a share of what an
/// overhead sun would give. Light scattered more than once is left out, so a little haze stays.
fn air(sun: [f64; 3], place: [f64; 2], bird: f64) -> [f32; 3] {
    /// How far the satellite is from the Earth's centre, in Earth radii.
    const ORBIT: f64 = 6.6107;
    let (up, over) = (up(place[0], place[1]), self::up(0.0, bird));
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let way: [f64; 3] = std::array::from_fn(|i| over[i] * ORBIT - up[i]);
    let way = way.map(|v| v / dot(way, way).sqrt());
    let (sunward, birdward) = (dot(sun, up).max(DIMS as f64), dot(way, up).max(0.1));
    let turned = -dot(sun, way);
    let shape = 0.75 * (1.0 + turned * turned);
    AIR.map(|air| (shape / (4.0 * (sunward + birdward)) * (1.0 - (-air as f64 * (1.0 / sunward + 1.0 / birdward)).exp())) as f32)
}

/// The sun's height over a piece of ground, and what the air there adds to channels 1, 2 and 3, worked out
/// at a few places and blended between them.
pub struct Sunlight(Vec<[f32; 4]>);

const ACROSS: usize = 12;

impl Sunlight {
    /// `ground` gives the latitude and longitude a share of the way across and down, if that's on the Earth.
    pub fn over(ms: i64, ground: impl Fn(f64, f64) -> Option<[f64; 2]>) -> Self {
        Self::nodes(ground, |[lat, lon]| [height(ms, lat, lon) as f32, 0.0, 0.0, 0.0])
    }

    /// The same, with the air's own light as the satellite above a longitude sees it.
    pub fn hazy(ms: i64, bird: f64, ground: impl Fn(f64, f64) -> Option<[f64; 2]>) -> Self {
        let sun = sun(ms);
        Self::nodes(ground, |at| {
            let [blue, red, veggie] = air(sun, at, bird);
            [height(ms, at[0], at[1]) as f32, blue, red, veggie]
        })
    }

    fn nodes(ground: impl Fn(f64, f64) -> Option<[f64; 2]>, at: impl Fn([f64; 2]) -> [f32; 4]) -> Self {
        let share = |i: usize| i as f64 / ACROSS as f64;
        let places = (0..(ACROSS + 1) * (ACROSS + 1)).map(|i| ground(share(i % (ACROSS + 1)), share(i / (ACROSS + 1))));
        Self(places.map(|p| p.map_or([-1.0, 0.0, 0.0, 0.0], &at)).collect())
    }

    /// The lowest and highest the sun is anywhere over it.
    pub fn range(&self) -> [f32; 2] {
        self.0.iter().fold([1.0, -1.0], |[low, high], n| [low.min(n[0]), high.max(n[0])])
    }

    pub fn at(&self, across: f32, down: f32) -> [f32; 4] {
        let split = |share: f32| {
            let at = share.clamp(0.0, 1.0) * ACROSS as f32;
            let low = (at as usize).min(ACROSS - 1);
            (low, at - low as f32)
        };
        let ((c, x), (r, y)) = (split(across), split(down));
        let node = |r: usize, c: usize| self.0[r * (ACROSS + 1) + c];
        let corners = [node(r, c), node(r, c + 1), node(r + 1, c), node(r + 1, c + 1)];
        let shares = [(1.0 - x) * (1.0 - y), x * (1.0 - y), (1.0 - x) * y, x * y];
        std::array::from_fn(|i| corners.iter().zip(shares).map(|(n, share)| n[i] * share).sum())
    }

    /// The code for light sent back from a place, as a share of what an overhead sun would give. `None`
    /// where it's too dark to say.
    pub fn code(&self, light: f32, across: f32, down: f32) -> Option<u16> {
        even(light, self.at(across, down)[0]).map(|light| Scale::Light.code(light))
    }
}

/// What light sent back would be under an overhead sun, or `None` where the sun is too low to say.
pub fn even(light: f32, sun: f32) -> Option<f32> {
    (sun >= LOWEST).then(|| light / sun.max(DIMS))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn degrees(time: &str, lat: f64, lon: f64) -> f64 {
        height(time.parse::<jiff::Timestamp>().unwrap().as_millisecond(), lat, lon).asin().to_degrees()
    }

    #[test]
    fn the_sun_is_where_almanacs_say() {
        // Overhead on the Tropic of Cancer at noon on the June solstice, and on the equator in March.
        assert!((degrees("2026-06-21T12:02:00Z", 23.44, 0.0) - 90.0).abs() < 0.6);
        assert!((degrees("2026-03-20T12:07:30Z", 0.0, 0.0) - 90.0).abs() < 0.6);
        // Noon at Norman, Oklahoma, in late December: 90 - 35.2 - 23.4.
        assert!((degrees("2026-12-26T18:30:00Z", 35.2, -97.4) - 31.4).abs() < 0.4);
        // The sun sets there at 5:23 PM, when its centre is 0.83 degrees down.
        assert!((degrees("2026-12-26T23:23:00Z", 35.2, -97.4) + 0.83).abs() < 0.5);
        assert!(degrees("2026-12-26T06:30:00Z", 35.2, -97.4) < -70.0);
    }

    #[test]
    fn a_cloud_is_as_bright_under_a_low_sun_and_night_is_never_a_measurement() {
        let sun = |height: f32| Sunlight(vec![[height, 0.0, 0.0, 0.0]; (ACROSS + 1) * (ACROSS + 1)]);
        assert_eq!(sun(0.9).code(0.72, 0.5, 0.5), sun(0.3).code(0.24, 0.5, 0.5));
        assert!(sun(0.06).code(0.048, 0.5, 0.5) < sun(0.9).code(0.72, 0.5, 0.5), "it dims at dusk");
        for height in [0.04, 0.0, -0.5] {
            assert_eq!(sun(height).code(0.0, 0.5, 0.5), None);
        }
    }

    #[test]
    fn light_blends_across_a_piece_of_ground() {
        let noon = "2026-12-26T18:00:00Z".parse::<jiff::Timestamp>().unwrap().as_millisecond();
        let light = Sunlight::over(noon, |x, y| Some([40.0 - 3.0 * y, -100.0 + 3.0 * x]));
        for (x, y) in [(0.0, 0.0), (0.33, 0.71), (1.0, 1.0)] {
            let exact = height(noon, 40.0 - 3.0 * y as f64, -100.0 + 3.0 * x as f64) as f32;
            assert!((light.at(x, y)[0] - exact).abs() < 1e-3);
        }
        assert_eq!(Sunlight::over(noon, |_, _| None).code(0.5, 0.5, 0.5), None, "off the edge of the Earth");
    }

    #[test]
    fn clear_air_is_blue_and_thickest_where_the_light_comes_in_low() {
        let at = |time: &str, lat: f64, lon: f64| air(sun(time.parse::<jiff::Timestamp>().unwrap().as_millisecond()), [lat, lon], -75.0);
        let noon = at("2026-06-21T17:00:00Z", 35.0, -85.0);
        assert!(noon[0] > 2.5 * noon[1] && noon[1] > 2.5 * noon[2], "{noon:?}");
        assert!((0.03..0.12).contains(&noon[0]), "{noon:?}");
        assert!(at("2026-06-21T22:30:00Z", 35.0, -85.0)[0] > noon[0]);
    }
}
