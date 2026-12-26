//! How high the sun is, so that a visible picture is as bright in winter or late in the day as at noon
//! in summer, and so that night never passes for clear sky.

use super::kind::Kind;

/// The sine of the lowest sun a visible picture is any use under: about 3 degrees up.
const LOWEST: f32 = 0.052;
/// Under a sun lower than this, a picture is left to dim. Its haze and noise would only grow.
const DIMS: f32 = 0.13;

/// The sine of the sun's height over a place, in degrees: below zero at night. Good to a tenth of a
/// degree or so.
pub fn height(ms: i64, lat: f64, lon: f64) -> f64 {
    // Days since noon on 1 January 2000. From the Astronomical Almanac's short formula.
    let days = ms as f64 / 86_400_000.0 - 10_957.5;
    let turn = (357.528 + 0.985_600_3 * days).to_radians();
    let along = (280.46 + 0.985_647_4 * days + 1.915 * turn.sin() + 0.02 * (2.0 * turn).sin()).to_radians();
    let tilt = (23.439 - 4e-7 * days).to_radians();
    let (north, east) = ((tilt.sin() * along.sin()).asin(), (tilt.cos() * along.sin()).atan2(along.cos()));
    let hour = ((18.697_374_558 + 24.065_709_824_419_08 * days) * 15.0 + lon).to_radians() - east;
    let lat = lat.to_radians();
    lat.sin() * north.sin() + lat.cos() * north.cos() * hour.cos()
}

/// The sun's height over a piece of ground, worked out at a few places and blended between them.
pub struct Sunlight(Vec<f32>);

const ACROSS: usize = 12;

impl Sunlight {
    /// `ground` gives the latitude and longitude a share of the way across and down, if that's on the Earth.
    pub fn over(ms: i64, ground: impl Fn(f64, f64) -> Option<[f64; 2]>) -> Self {
        let share = |i: usize| i as f64 / ACROSS as f64;
        let places = (0..(ACROSS + 1) * (ACROSS + 1)).map(|i| ground(share(i % (ACROSS + 1)), share(i / (ACROSS + 1))));
        Self(places.map(|p| p.map_or(-1.0, |[lat, lon]| height(ms, lat, lon) as f32)).collect())
    }

    fn at(&self, across: f32, down: f32) -> f32 {
        let split = |share: f32| {
            let at = share.clamp(0.0, 1.0) * ACROSS as f32;
            let low = (at as usize).min(ACROSS - 1);
            (low, at - low as f32)
        };
        let ((c, x), (r, y)) = (split(across), split(down));
        let row = |r: usize| self.0[r * (ACROSS + 1) + c] * (1.0 - x) + self.0[r * (ACROSS + 1) + c + 1] * x;
        row(r) * (1.0 - y) + row(r + 1) * y
    }

    /// The code for light sent back from a place, as a share of what an overhead sun would give. `None`
    /// where it's too dark to say.
    pub fn code(&self, light: f32, across: f32, down: f32) -> Option<u8> {
        let sun = self.at(across, down);
        (sun >= LOWEST).then(|| Kind::Visible.code(light / sun.max(DIMS)))
    }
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
        let sun = |height: f32| Sunlight(vec![height; (ACROSS + 1) * (ACROSS + 1)]);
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
            assert!((light.at(x, y) - exact).abs() < 1e-3);
        }
        assert_eq!(Sunlight::over(noon, |_, _| None).code(0.5, 0.5, 0.5), None, "off the edge of the Earth");
    }
}
