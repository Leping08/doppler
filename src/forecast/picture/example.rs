//! A made-up picture of any field, for snapshots and tests.

use super::Picture;
use crate::forecast::field::{Field, Kind};
use crate::forecast::grid::Grid;
use crate::forecast::{HOUR_MS, Lead, Run};

impl Picture {
    /// A made-up winter storm over the middle of the country, for snapshots: a low, the front that trails from it, and
    /// snow in the cold air behind.
    pub fn example(field: Field, run: Run, lead: Lead) -> Self {
        const COLS: usize = 640;
        const ROWS: usize = 300;
        let grid = Grid::lat_lon(COLS, ROWS, [23.0, -128.0], [52.9, -64.1], false).expect("it's sound");
        let hours = (run.at(lead) - run.ms) as f32 / HOUR_MS as f32;
        let edge = |inside: f32| (inside / 0.8).clamp(0.0, 1.0);
        let bend = |x: f32| -3.0 - 5.0 * (-((x + 4.0) / 7.0).powi(2)).exp() + 4.0 * (-((x - 11.0) / 8.0).powi(2)).exp();
        let (mut bearings, mut heights) = (Vec::new(), Vec::new());
        let codes = (0..COLS * ROWS).map(|i| {
            let (lon, lat) = (-128.0 + (i % COLS) as f32 * 0.1, 23.0 + (i / COLS) as f32 * 0.1);
            let (x, y) = ((lon + 95.0 - hours * 0.15) * 0.77, lat - 39.5);
            let away = x.hypot(y);
            // How far ahead of the front, which bends back to the southwest.
            let ahead = if y < 0.0 { x + y * y * 0.08 } else { x + y * 0.3 };
            let front = (-(ahead / 1.1).powi(2)).exp() * edge(y + 11.0) * edge(1.0 - y);
            let shield = (-((away - 3.5) / 2.2).powi(2)).exp() * edge(y + 1.0 + x * 0.25);
            let ripple = 0.86 + 0.14 * (x * 5.0 + y * 2.0).sin() * (y * 3.0 - x * 1.7).cos();
            let wet = (front.max(shield * 0.7) * ripple).max(0.0);
            let warm = 16.0 - (lat - 30.0) * 1.1 + 9.0 * (ahead / 2.0).tanh();
            let kind = if warm > 2.5 {
                Kind::Rain
            } else if warm > -1.0 {
                Kind::Mix
            } else {
                Kind::Snow
            };
            let deep = (hours / 6.0).min(6.0);
            let value = match field {
                Field::Radar => wet * 62.0 - 6.0,
                Field::Rate => (wet - 0.15).max(0.0) * 14.0,
                Field::Precipitation => (wet - 0.1).max(0.0) * 28.0 * deep,
                Field::Snowfall => {
                    if kind == Kind::Snow {
                        (wet - 0.1).max(0.0) * 330.0 * deep
                    } else {
                        0.0
                    }
                }
                Field::Temperature => warm,
                Field::DewPoint => warm - 3.0 - 9.0 * (1.0 - wet),
                Field::Wind | Field::Gusts => 24.0 * (away / 4.0) * (1.0 - away / 4.0).exp(),
                Field::Pressure => 1024.0 - 38.0 * (-(away / 8.0).powi(2)).exp() + (x * 0.2).sin() * 3.0,
                Field::Cape => {
                    let humid = if ahead > 0.0 { -(y / 6.0).clamp(-1.0, 0.0) } else { 0.0 };
                    2600.0 * (-(ahead / 4.0).powi(2)).exp() * humid
                }
                Field::Helicity => front * 180.0,
                Field::Smoke | Field::SmokeOverhead => {
                    // Off to the east from one fire, spreading and thinning, in a little haze.
                    let (along, high) = (x + 6.0, if field == Field::SmokeOverhead { 1.6 } else { 1.0 });
                    let across = y + 2.0 - (along * 0.5).sin() * 0.8;
                    let wide = (0.12 + along.max(0.0) * 0.16) * high;
                    let plume = if along > 0.0 { (-(across / wide).powi(2)).exp() * (-along / (5.0 * high)).exp() / wide } else { 0.0 };
                    plume * 160.0 + 9.0 * (-(x / 9.0).powi(2) - (y / 6.0).powi(2)).exp()
                }
                // It dips south behind the storm and swings back north ahead of it.
                Field::JetStream => 14.0 + 62.0 * (-((y - bend(x)) / 3.4).powi(2)).exp(),
                Field::Spin => {
                    32.0 * (-((x + 3.0) / 2.2).powi(2) - ((y + 1.0) / 3.5).powi(2)).exp()
                        - 7.0 * (-((x - 10.0) / 5.0).powi(2) - ((y - 2.0) / 6.0).powi(2)).exp()
                }
                Field::TemperatureAloft => warm - 7.0,
                Field::Moisture => 8.0 + (warm + 12.0).max(0.0) * 0.85 + wet * 12.0,
                // Forecasts part over where the storm is, and more the further ahead.
                Field::Spread(spread) => spread.steps()[7] * (0.05 + (0.35 + hours / 160.0) * (-((away - 2.0) / 5.0).powi(2)).exp() + 0.25 * front),
                Field::Chance(_) => ((front.max(shield) * 1.25 - 0.12) * 100.0).clamp(0.0, 100.0),
            };
            if field == Field::Spin {
                heights.push(566.0 - y * 1.3 - 17.0 * (-((x + 3.0) / 7.0).powi(2) - (y / 9.0).powi(2)).exp() + 7.0 * (-((x - 11.0) / 8.0).powi(2)).exp());
            }
            if field == Field::JetStream {
                let rise = (bend(x + 0.5) - bend(x - 0.5)).atan().to_degrees();
                bearings.push(((270.0 - rise).rem_euclid(360.0) / 360.0 * 256.0) as u16 as u8);
            } else if field.has_arrows() {
                // Round the low, against the clock and a little inward.
                let from = (-y).atan2(x).to_degrees() + 160.0;
                bearings.push((from.rem_euclid(360.0) / 360.0 * 256.0) as u16 as u8);
            }
            field.code(value, field.has_kinds().then_some(kind))
        });
        let codes = codes.collect();
        let picture = Self::new(field, run, lead, grid, codes, bearings);
        if heights.is_empty() { picture } else { picture.with_heights(&heights) }
    }
}
