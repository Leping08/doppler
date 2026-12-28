//! Made-up profiles for scenes and tests: a stormy spring evening, one held back by a strong cap, and freezing rain.

use super::block::Column;
use super::profile::{Level, Profile};
use super::source::{Choice, Maker, Older, Other, Want};
use crate::forecast::Run;
use crate::geo::{Point, destination};
use crate::stations::KNOT;

/// Pressure in hPa, temperature and dew point in degrees Celsius, and the wind's bearing and knots.
type Row = [f64; 5];

const STORMY: [Row; 19] = [
    [966.0, 27.5, 19.8, 160.0, 14.0],
    [950.0, 25.8, 19.0, 163.0, 20.0],
    [925.0, 23.5, 18.2, 168.0, 28.0],
    [900.0, 21.6, 17.0, 175.0, 34.0],
    [875.0, 20.4, 14.6, 184.0, 37.0],
    [850.0, 20.4, 11.0, 193.0, 38.0],
    [800.0, 17.2, 2.0, 207.0, 39.0],
    [750.0, 12.6, -2.5, 217.0, 41.0],
    [700.0, 7.6, -7.0, 225.0, 44.0],
    [650.0, 2.2, -11.0, 230.0, 47.0],
    [600.0, -2.8, -16.0, 235.0, 51.0],
    [500.0, -12.8, -29.0, 240.0, 60.0],
    [450.0, -18.8, -35.0, 242.0, 66.0],
    [400.0, -26.0, -41.0, 244.0, 73.0],
    [350.0, -34.2, -48.0, 246.0, 82.0],
    [300.0, -43.8, -56.0, 248.0, 91.0],
    [250.0, -54.0, -65.0, 250.0, 98.0],
    [200.0, -60.0, -73.0, 252.0, 84.0],
    [100.0, -63.0, -82.0, 256.0, 40.0],
];

const CAPPED: [Row; 18] = [
    [905.0, 34.0, 12.2, 185.0, 16.0],
    [900.0, 33.0, 11.8, 186.0, 19.0],
    [875.0, 30.2, 11.2, 189.0, 24.0],
    [850.0, 28.8, 10.2, 193.0, 28.0],
    [825.0, 29.4, 3.0, 201.0, 27.0],
    [800.0, 27.8, -2.0, 209.0, 26.0],
    [750.0, 21.8, -5.0, 221.0, 26.0],
    [700.0, 15.2, -8.0, 231.0, 28.0],
    [650.0, 8.2, -11.0, 238.0, 31.0],
    [600.0, 1.4, -14.5, 243.0, 34.0],
    [500.0, -12.2, -27.0, 250.0, 41.0],
    [450.0, -18.6, -35.0, 252.0, 45.0],
    [400.0, -25.6, -43.0, 254.0, 50.0],
    [350.0, -33.6, -50.0, 256.0, 56.0],
    [300.0, -42.8, -58.0, 258.0, 62.0],
    [250.0, -52.8, -67.0, 259.0, 66.0],
    [200.0, -58.4, -74.0, 260.0, 58.0],
    [100.0, -66.0, -84.0, 262.0, 25.0],
];

const ICY: [Row; 19] = [
    [1002.0, -2.8, -3.6, 40.0, 14.0],
    [975.0, -4.6, -5.0, 45.0, 22.0],
    [950.0, -5.4, -5.8, 55.0, 26.0],
    [925.0, -3.0, -3.3, 85.0, 21.0],
    [900.0, 1.6, 1.3, 140.0, 22.0],
    [875.0, 4.4, 4.0, 170.0, 34.0],
    [850.0, 5.2, 4.8, 188.0, 43.0],
    [800.0, 3.6, 3.2, 203.0, 49.0],
    [750.0, 1.0, 0.6, 212.0, 52.0],
    [700.0, -2.2, -2.7, 218.0, 55.0],
    [650.0, -5.6, -6.3, 222.0, 59.0],
    [600.0, -9.2, -10.2, 225.0, 64.0],
    [500.0, -18.0, -20.0, 229.0, 75.0],
    [400.0, -30.2, -34.0, 233.0, 90.0],
    [350.0, -38.0, -43.0, 235.0, 99.0],
    [300.0, -47.0, -53.0, 237.0, 107.0],
    [250.0, -54.0, -63.0, 239.0, 101.0],
    [200.0, -56.0, -70.0, 241.0, 82.0],
    [100.0, -60.0, -81.0, 245.0, 38.0],
];

#[derive(Clone, Copy)]
pub enum Example {
    Stormy,
    Capped,
    Icy,
}

impl Example {
    pub fn profile(self) -> Profile {
        let (rows, ground_m): (&[Row], f64) = match self {
            Example::Stormy => (&STORMY, 360.0),
            Example::Capped => (&CAPPED, 980.0),
            Example::Icy => (&ICY, 180.0),
        };
        // Each level is as far over the last as the weight of air between them says, near enough for a picture.
        let mut height_m = ground_m;
        let mut below: Option<Row> = None;
        let mut levels = rows.iter().map(|row| {
            let [hpa, temp_c, dew_c, bearing, knots] = *row;
            if let Some(last) = below {
                height_m += 29.27 * ((last[1] + temp_c) / 2.0 + 274.0) * (last[0] / hpa).ln();
            }
            below = Some(*row);
            let (east, north) = (-bearing.to_radians().sin(), -bearing.to_radians().cos());
            Level { hpa, height_m, temp_c, dew_c: Some(dew_c), wind: Some([east, north].map(|part| part * knots * KNOT)) }
        });
        let ground = levels.next().expect("it has levels");
        Profile::new(ground, levels.collect()).expect("it's sound")
    }

    /// The profile as if a model had it near a place.
    pub fn column(self, at: Point) -> Column {
        let away_m = 5_200.0;
        Column { profile: self.profile(), cell: destination(at, away_m, 70.0), away_m }
    }
}

/// As if it were from the RAP for the HRRR's run on the map.
pub fn choice(run: Run, hour: u16) -> Choice {
    Choice { want: Want { maker: Maker::Rap, run, hour, corner: [0, 0] }, other: Other::Parent, older: Older::No }
}
