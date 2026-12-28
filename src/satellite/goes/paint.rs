//! Turns the numbers in the satellites' files into sheets of codes: coldness, sunlight, and colour.

use super::{ASKERS, Window};
use crate::feed::parallel;
use crate::net::Result;
use crate::satellite::kind::{DARK, Kind, NO_DATA, Scale};
use crate::satellite::sunlight::{self, even};
use crate::satellite::{Codes, Ground, Layer, Sheet};

/// Raw numbers have 12 bits. Any more marks a gap.
pub const VALUES: u16 = 1 << 12;

/// One channel's numbers over a window, as the file has them.
pub struct Raw {
    pub window: Window,
    pub values: Vec<u16>,
    pub scale: f32,
    pub offset: f32,
}

impl Raw {
    /// The measurement at a pixel, counted from the sector's corner.
    fn at(&self, col: usize, row: usize) -> Option<f32> {
        let (c, r) = (col.checked_sub(self.window.col)?, row.checked_sub(self.window.row)?);
        if c >= self.window.cols || r >= self.window.rows {
            return None;
        }
        let v = self.values[r * self.window.cols + c];
        (v < VALUES).then_some(v as f32 * self.scale + self.offset)
    }
}

/// Temperatures as codes.
pub fn cold(raw: &Raw, scale: Scale, layer: Layer) -> Sheet {
    const KELVIN: f32 = 273.15;
    let codes: Vec<u16> = (0..VALUES).map(|v| scale.code(v as f32 * raw.scale + raw.offset - KELVIN)).collect();
    let codes = raw.values.iter().map(|&v| codes.get(v as usize).copied().unwrap_or(NO_DATA)).collect();
    Sheet::new(layer, Ground::Sky(raw.window), Codes::Deep(codes))
}

/// Red light at a window's own pixels, wherever it comes from.
pub enum Red<'a> {
    Plain(&'a Raw),
    /// Channel 3's detail, and the light in red and in channel 3 at pixels twice as wide.
    Drawn {
        detail: &'a Raw,
        light: Vec<Option<[f32; 2]>>,
    },
}

impl<'a> Red<'a> {
    pub fn of(grain: usize, finest: &'a Raw, red: &Raw) -> Self {
        if grain != 2 {
            return Red::Plain(finest);
        }
        let Window { col, row, cols, rows, .. } = finest.window;
        let light = (0..rows / 2 * (cols / 2)).map(|i| {
            let (c, r) = (col / 2 + i % (cols / 2), row / 2 + i / (cols / 2));
            let mean = mean(2, |x, y| finest.at(c * 2 + x, r * 2 + y));
            Some([red.at(c, r)?, mean?])
        });
        Red::Drawn { detail: finest, light: light.collect() }
    }

    fn at(&self, col: usize, row: usize) -> Option<f32> {
        let (detail, light) = match self {
            Red::Plain(raw) => return raw.at(col, row),
            Red::Drawn { detail, light } => (detail, light),
        };
        let fine = detail.at(col, row)?;
        let w = detail.window;
        // Blended between the four nearest, by how close each one's middle is.
        let near = |at: usize, count: usize| {
            let (own, odd) = (at / 2, at % 2);
            let other = if odd == 1 { (own + 1).min(count - 1) } else { own.saturating_sub(1) };
            [(own, 0.75), (other, 0.25)]
        };
        let (mut red, mut around, mut weight) = (0.0, 0.0, 0.0);
        for (r, down) in near(row - w.row, w.rows / 2) {
            for (c, across) in near(col - w.col, w.cols / 2) {
                if let Some(v) = light[r * (w.cols / 2) + c] {
                    let share = down * across;
                    (red, around, weight) = (red + v[0] * share, around + v[1] * share, weight + share);
                }
            }
        }
        if weight == 0.0 {
            return None;
        }
        let (red, around) = ((red / weight).max(0.0), around / weight);
        // Leaves are far brighter in channel 3 than in red, so there its light and shade are toned down to suit.
        let toned = if around > red { red / around } else { 1.0 };
        Some((red + (fine - around) * toned).max(0.0))
    }
}

/// The mean of a block of pixels, if there's data for them all.
fn mean(across: usize, at: impl Fn(usize, usize) -> Option<f32>) -> Option<f32> {
    let sum = (0..across * across).try_fold(0.0, |sum, i| Some(sum + at(i % across, i / across)?))?;
    Some(sum / (across * across) as f32)
}

/// Works out each pixel of a window from its column and row in the sector and the light there: the sun's
/// height, and what the air sends back at channels 1, 2 and 3.
fn paint<T: Copy + Default + Send>(window: Window, ms: i64, pixel: impl Fn(usize, usize, [f32; 4]) -> T + Sync) -> Result<Vec<T>> {
    let side = window.square();
    let places: Vec<_> = window.places().collect();
    let shares: Vec<_> = places.chunks(places.len().div_ceil(ASKERS).max(1)).collect();
    let painted = parallel(&shares, |share| {
        let square = |&(row, col): &(usize, usize)| {
            let light = window.light(ms, (row, col));
            let middle = |i: usize| (i as f32 + 0.5) / side as f32;
            (
                (row, col),
                (0..side * side).map(|i| pixel(col * side + i % side, row * side + i / side, light.at(middle(i % side), middle(i / side)))).collect::<Vec<T>>(),
            )
        };
        Ok(share.iter().map(square).collect::<Vec<_>>())
    });
    let mut all = vec![T::default(); window.cols * window.rows];
    for share in painted {
        for (at, square) in share? {
            window.lay(&mut all, at, &square);
        }
    }
    Ok(all)
}

/// How much of the air's own light to take off. Bright cloud is above most of it.
fn beneath(red: f32) -> f32 {
    1.0 - ((red - 0.2) / 0.6).clamp(0.0, 1.0)
}

/// Sunlight as codes: as measured, or for a true colour picture without the air's own light.
pub fn bright(red: &Red<'_>, window: Window, ms: i64, kind: Kind) -> Result<Sheet> {
    let codes = paint(window, ms, |col, row, [sun, _, air, _]| {
        if sun < sunlight::LOWEST {
            return DARK as u8;
        }
        let Some(light) = red.at(col, row).and_then(|v| even(v, sun)) else { return NO_DATA as u8 };
        Scale::Light.code(if kind == Kind::TrueColor { light - air * beneath(light) } else { light }) as u8
    })?;
    Ok(Sheet::new(Layer::Main, Ground::Sky(window), Codes::Bytes(codes)))
}

/// How green and how blue the ground is against its red, so that colour at half the detail or less can go
/// on red's own. The satellite has no green, so it's mixed from the light on either side of it, and a
/// little of channel 3's, which is what leaves send back.
pub fn tints(red: &Red<'_>, blue: &Raw, veggie: &Raw, window: Window, ms: i64) -> Result<Sheet> {
    let wide = window.at_grain(window.grain.max(blue.window.grain));
    let across = wide.grain / window.grain;
    let whole = |raw: &Raw, col: usize, row: usize| {
        let across = wide.grain / raw.window.grain;
        mean(across, |x, y| raw.at(col * across + x, row * across + y))
    };
    let codes = paint(wide, ms, |col, row, [sun, blue_air, red_air, veggie_air]| {
        let colors = || {
            let red = even(mean(across, |x, y| red.at(col * across + x, row * across + y))?, sun)?;
            let take = |light: f32, air: f32| (light - air * beneath(red)).max(0.0);
            let [blue, veggie] = [(blue, blue_air), (veggie, veggie_air)].map(|(raw, air)| Some(take(even(whole(raw, col, row)?, sun)?, air)));
            Some([take(red, red_air), blue?, veggie?])
        };
        let Some([red, blue, veggie]) = colors() else { return [NO_DATA as u8; 2] };
        [tint(0.45 * red + 0.1 * veggie + 0.45 * blue, red), tint(blue, red)]
    })?;
    Ok(Sheet::new(Layer::Tint, Ground::Sky(wide), Codes::Pairs(codes)))
}

/// How much brighter one colour is than red, as a code: the logarithm of their ratio, with a little added
/// to both so that dark ground's noise stays grey. The shader undoes it.
fn tint(light: f32, red: f32) -> u8 {
    const LITTLE: f32 = 0.02;
    const MOST: f32 = 1.6;
    let ratio = ((light + LITTLE) / (red + LITTLE)).ln() / MOST;
    (2.0 + (ratio.clamp(-1.0, 1.0) + 1.0) * 126.5).round() as u8
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::satellite::goes::{Bird, COARSE, Sector};

    /// Over Iowa and the Missouri valley, at each size.
    const FINE: Window = Window { bird: Bird::East, sector: Sector::States, grain: 1, row: 1000, col: 5000, cols: 250, rows: 250 };
    const MIDDLE: Window = Window { grain: 2, row: 500, col: 2500, ..FINE };

    /// A made-up channel over a window, the same everywhere or not.
    fn plain(window: Window, value: impl Fn(usize, usize) -> u16) -> Raw {
        let values = (0..window.cols * window.rows).map(|i| value(i % window.cols, i / window.cols)).collect();
        Raw { window, values, scale: 0.000_25, offset: 0.0 }
    }

    fn at(time: &str) -> i64 {
        time.parse::<jiff::Timestamp>().unwrap().as_millisecond()
    }

    const NOON: &str = "2026-12-26T18:30:00Z";

    #[test]
    fn a_visible_square_is_dark_only_where_the_sun_is_down() {
        let window = FINE;
        let codes = |value: u16, time: &str| {
            let raw = plain(window, |_, _| value);
            let sheet = bright(&Red::Plain(&raw), window, at(time), Kind::Visible).unwrap();
            (0..250 * 250).map(|i| sheet.codes.get(i)).collect::<Vec<_>>()
        };
        assert!(codes(1200, NOON).iter().all(|&c| c > DARK));
        assert!(codes(1200, "2026-12-26T06:00:00Z").iter().all(|&c| c == DARK));
        assert!(codes(u16::MAX, NOON).iter().all(|&c| c == NO_DATA), "a gap isn't night");
    }

    /// Between the two sizes red comes in, channel 3 says where its light is, and red how much there is.
    #[test]
    fn the_step_between_keeps_reds_light_and_takes_the_detail() {
        let window = MIDDLE;
        let detail = plain(window, |c, r| 1000 + if (c + r) % 2 == 0 { 100 } else { 0 });
        for (light, swing) in [(1200, 100.0), (105, 10.0)] {
            let coarse = plain(window.at_grain(COARSE), |_, _| light);
            let red = Red::of(2, &detail, &coarse);
            let [bright, dim] = [0, 1].map(|c| red.at(2600 + c, 600).unwrap() / 0.000_25);
            assert!((bright - dim - swing).abs() < 0.05, "the detail is there, toned down where red is darker");
            assert!(((bright + dim) / 2.0 - light as f32).abs() < 0.05, "and the light is red's");
        }
        let red = Red::of(2, &detail, &plain(window.at_grain(COARSE), |_, _| 800));
        assert_eq!(red.at(2499, 600), None, "outside the window");
        let holed = plain(window.at_grain(COARSE), |_, _| u16::MAX);
        assert_eq!(Red::of(2, &detail, &holed).at(2600, 600), None, "a gap in red stays one");
    }

    #[test]
    fn cloud_is_white_and_the_sea_is_blue_in_true_color() {
        let window = MIDDLE;
        let tint_of = |[blue, red, veggie]: [u16; 3]| {
            let [blue, red, veggie] = [blue, red, veggie].map(|v| plain(window, |_, _| v));
            let sheet = tints(&Red::Plain(&red), &blue, &veggie, window, at(NOON)).unwrap();
            let Codes::Pairs(pairs) = sheet.codes else { panic!("a pair for each pixel") };
            pairs[31_000]
        };
        let [green, blue] = tint_of([1500; 3]);
        assert!(green.abs_diff(128) < 6 && blue.abs_diff(128) < 6, "cloud: {green} {blue}");
        let [_, blue] = tint_of([360, 90, 30]);
        assert!(blue > 140, "sea: {blue}");
        let [_, blue] = tint_of([330, 300, 420]);
        assert!(blue < 120, "bare ground: {blue}");
        assert_eq!(tint(0.0, 0.0), 129);
        assert!((tint(0.0, 1.0), tint(1.0, 0.0)) == (2, 255), "never the codes for nothing");
    }
}
