//! How much Doppler keeps and fetches, on a computer and on a phone. A phone has less memory, gives an app less of it, and may be
//! on a plan that's paid for by how much it uses.

use crate::platform;

pub struct Limits {
    /// Map tiles in memory, and on disk.
    pub tiles: usize,
    pub tiles_on_disk: u64,
    /// Forecast pictures in memory, and the parts of their files that others are made from.
    pub forecasts: usize,
    pub forecast_parts: usize,
    /// Squares of the satellites' files in memory. They take about 70 KB each to fetch.
    pub cloud_squares: usize,
    /// How many of them each picture of the clouds' past hour may take, with wider pixels past that, and how many where all that a
    /// satellite sees has no wider ones.
    pub squares_in_loop: usize,
    pub squares_of_disk_in_loop: usize,
    /// How many all of an hour's pictures may take. A view that would take more gets fewer pictures.
    pub squares_in_hour: usize,
    /// How many places' next seven days are kept. They take about 100 KB each.
    pub weeks: usize,
    /// On a network that's paid for by use, the clouds' past hour waits until someone presses play, having seen its size.
    pub saves_mobile_data: bool,
    /// Alerts stop once this is off the screen, so its warnings rest there with everything else. A computer's never do.
    pub rests_warnings: bool,
}

/// No hour of clouds downloads much more than 150 MB.
const COMPUTER: Limits = Limits {
    tiles: 160 << 20,
    tiles_on_disk: 300 << 20,
    forecasts: 128 << 20,
    forecast_parts: 64 << 20,
    cloud_squares: 64 << 20,
    squares_in_loop: 72,
    squares_of_disk_in_loop: 1_000,
    squares_in_hour: 2_200,
    weeks: 24,
    saves_mobile_data: false,
    rests_warnings: false,
};

/// And none here much more than 50 MB.
const PHONE: Limits = Limits {
    tiles: 64 << 20,
    tiles_on_disk: 150 << 20,
    forecasts: 64 << 20,
    forecast_parts: 32 << 20,
    cloud_squares: 32 << 20,
    squares_in_loop: 36,
    squares_of_disk_in_loop: 150,
    squares_in_hour: 700,
    weeks: 12,
    saves_mobile_data: true,
    rests_warnings: true,
};

/// What this machine has.
pub const HERE: Limits = if platform::IS_PHONE { PHONE } else { COMPUTER };

/// What a square of a satellite's file takes to fetch, in bytes.
pub const SQUARE_BYTES: usize = 70_000;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_phone_keeps_and_fetches_less_than_a_computer() {
        const { assert!(PHONE.tiles + PHONE.forecasts + PHONE.forecast_parts + PHONE.cloud_squares <= 200 << 20) };
        const { assert!(PHONE.tiles_on_disk < COMPUTER.tiles_on_disk) };
        const { assert!(PHONE.squares_in_hour * SQUARE_BYTES < 50 << 20) };
        // Even with the fewest pictures, an hour of all that a satellite sees stays within that.
        const { assert!(PHONE.squares_of_disk_in_loop * 4 <= PHONE.squares_in_hour) };
        const { assert!(COMPUTER.squares_in_hour * SQUARE_BYTES < 155_000_000) };
    }
}
