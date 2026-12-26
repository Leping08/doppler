//! How distances, heights, winds and temperatures are written.

const MILE_M: f64 = 1609.344;
const FEET_PER_M: f64 = 3.280_84;
const KNOTS_PER_MPS: f64 = 1.943_844;

/// The units the user reads.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Units {}

impl Units {
    /// Such as "3.2 mi", or "48 mi" from ten up.
    pub fn distance(self, metres: f64) -> String {
        match metres / MILE_M {
            near @ ..10.0 => format!("{near:.1} mi"),
            far => format!("{} mi", thousands(far.round() as i64)),
        }
    }

    /// A distance that's only known roughly, such as "48 mi".
    pub fn rough_distance(self, metres: f64) -> String {
        format!("{} mi", thousands((metres / MILE_M).round() as i64))
    }

    /// To the nearest hundred feet, such as "12,300 ft".
    pub fn height(self, metres: f64) -> String {
        format!("{} ft", thousands((metres * FEET_PER_M / 100.0).round() as i64 * 100))
    }

    pub fn wind(self, metres_per_second: f64) -> String {
        format!("{:.0} kt", metres_per_second * KNOTS_PER_MPS)
    }

    pub fn temperature(self, celsius: f64) -> String {
        format!("{:.0}\u{b0}", celsius * 1.8 + 32.0)
    }
}

pub fn thousands(n: i64) -> String {
    if n >= 1000 { format!("{},{:03}", n / 1000, n % 1000) } else { n.to_string() }
}
