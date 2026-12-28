//! Where the sun is, and when it rises and sets, worked out here with NOAA's solar equations.
//!
//! Rising and setting are when the sun's upper edge meets a flat, clear horizon at sea level, as
//! almanacs have it: its centre is then 0.833 degrees down, for the air's usual bending of light and
//! the sun's own size. Hills, height and unusual air move the real thing by minutes.

use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{Timestamp, Zoned};

use crate::State;
use crate::geo::{self, Camera, Point};
use crate::recovery::now_ms;
use crate::zones;

/// How high the sun's centre is as it rises or sets, in degrees.
pub const HORIZON: f64 = -0.833;
/// How high it is as civil twilight begins or ends: about when it's too dark to read outside.
pub const TWILIGHT: f64 = -6.0;
const HALF_DAY_MS: i64 = 12 * 3600 * 1000;

/// How high the sun's centre is above a level horizon, in degrees, without the air's bending.
pub fn height(at: Point, ms: i64) -> f64 {
    Sun::at(ms).look(at).height
}

/// The sun over the earth at one moment.
#[derive(Clone, Copy, Debug)]
pub struct Sun {
    /// The latitude it's overhead at, in radians.
    pub declination: f64,
    /// The longitude it's due south or north of, in degrees east from -180 to 180.
    pub lon: f64,
}

/// Which way the sun is from somewhere, clockwise from north, and how high, in degrees.
#[derive(Clone, Copy, Debug)]
pub struct Look {
    pub bearing: f64,
    pub height: f64,
}

impl Sun {
    /// NOAA's equations, after Meeus. Good to about a hundredth of a degree this century.
    pub fn at(ms: i64) -> Self {
        const DAY_MS: f64 = 86_400_000.0;
        const J2000_MS: f64 = 946_728_000_000.0;
        let days = (ms as f64 - J2000_MS) / DAY_MS;
        let t = days / 36_525.0;
        let mean_lon = (280.466_46 + t * (36_000.769_83 + t * 0.000_303_2)).rem_euclid(360.0).to_radians();
        let anomaly = (357.529_11 + t * (35_999.050_29 - t * 0.000_153_7)).to_radians();
        let eccentricity = 0.016_708_634 - t * (0.000_042_037 + t * 0.000_000_126_7);
        let center = anomaly.sin() * (1.914_602 - t * (0.004_817 + t * 0.000_014))
            + (2.0 * anomaly).sin() * (0.019_993 - t * 0.000_101)
            + (3.0 * anomaly).sin() * 0.000_289;
        let node = (125.04 - 1934.136 * t).to_radians();
        let lon = mean_lon + (center - 0.005_69 - 0.004_78 * node.sin()).to_radians();
        let tilt = 23.0 + (26.0 + (21.448 - t * (46.815 + t * (0.000_59 - t * 0.001_813))) / 60.0) / 60.0;
        let tilt = (tilt + 0.002_56 * node.cos()).to_radians();
        let declination = (tilt.sin() * lon.sin()).asin();
        // How far a sundial is ahead of a clock, in radians of the earth's turn.
        let y = (tilt / 2.0).tan().powi(2);
        let ahead = y * (2.0 * mean_lon).sin() - 2.0 * eccentricity * anomaly.sin() + 4.0 * eccentricity * y * anomaly.sin() * (2.0 * mean_lon).cos()
            - 0.5 * y * y * (4.0 * mean_lon).sin()
            - 1.25 * eccentricity * eccentricity * (2.0 * anomaly).sin();
        let since_midnight = (ms as f64).rem_euclid(DAY_MS) / DAY_MS;
        Self { declination, lon: turn(180.0 - since_midnight * 360.0 - ahead.to_degrees()) }
    }

    /// Where it's straight overhead.
    pub fn overhead(self) -> Point {
        Point::from_lat_lon(self.declination.to_degrees(), self.lon)
    }

    pub fn look(self, at: Point) -> Look {
        let (lat, past_noon) = (at.lat().to_radians(), (at.lon() - self.lon).to_radians());
        let (sin, cos) = self.declination.sin_cos();
        let up = lat.sin() * sin + lat.cos() * cos * past_noon.cos();
        let east = -cos * past_noon.sin();
        let north = lat.cos() * sin - lat.sin() * cos * past_noon.cos();
        Look { bearing: geo::bearing(east, north), height: up.atan2(east.hypot(north)).to_degrees() }
    }

    /// The longitudes along a latitude where it's rising and where it's setting, if anywhere.
    pub fn edges(self, lat: f64) -> Option<[f64; 2]> {
        let (sin, cos) = lat.to_radians().sin_cos();
        let half = (HORIZON.to_radians().sin() - sin * self.declination.sin()) / (cos * self.declination.cos());
        (half.abs() <= 1.0).then(|| half.acos().to_degrees()).map(|half| [turn(self.lon - half), turn(self.lon + half)])
    }
}

/// An angle as one from -180 up to 180 degrees.
fn turn(degrees: f64) -> f64 {
    (degrees + 180.0).rem_euclid(360.0) - 180.0
}

/// One day of sun somewhere, from the middle of one night to the middle of the next. Times are in Unix
/// milliseconds, and missing where the sun doesn't get that low or that high.
#[derive(Clone, Copy, Debug)]
pub struct Day {
    /// When the sun is highest.
    pub noon: i64,
    pub dawn: Option<i64>,
    pub sunrise: Option<i64>,
    pub sunset: Option<i64>,
    pub dusk: Option<i64>,
    /// Whether the sun is up at noon, which is all that tells a day without night from one without sun.
    pub sunny: bool,
}

impl Day {
    /// The day whose noon is nearest a moment.
    pub fn around(at: Point, ms: i64) -> Self {
        let mut noon = ms;
        for _ in 0..3 {
            noon -= (turn(at.lon() - Sun::at(noon).lon) / 360.0 * 2.0 * HALF_DAY_MS as f64) as i64;
        }
        let height = |ms: i64| height(at, ms);
        let top = height(noon);
        // From noon the sun only sinks, one way in time and the other, until midnight.
        let crossing = |limit: f64, way: i64| {
            let (mut above, mut below) = (0, HALF_DAY_MS);
            if top <= limit || height(noon + way * below) >= limit {
                return None;
            }
            while below - above > 250 {
                let middle = (above + below) / 2;
                if height(noon + way * middle) > limit { above = middle } else { below = middle }
            }
            Some(noon + way * above)
        };
        Self {
            noon,
            dawn: crossing(TWILIGHT, -1),
            sunrise: crossing(HORIZON, -1),
            sunset: crossing(HORIZON, 1),
            dusk: crossing(TWILIGHT, 1),
            sunny: top > HORIZON,
        }
    }

    /// When the sun is up from and until, within this day.
    pub fn sunlit(&self) -> Option<(i64, i64)> {
        self.sunny.then(|| (self.sunrise.unwrap_or(self.noon - HALF_DAY_MS), self.sunset.unwrap_or(self.noon + HALF_DAY_MS)))
    }
}

/// The place the sun is told for.
pub struct Spot {
    pub name: String,
    pub at: Point,
    /// It's only the ground in the middle of the view, not one of the user's places.
    pub middle: bool,
}

/// How to write times for a place.
pub struct Clock {
    zone: TimeZone,
    mac: TimeZone,
    /// Times always say their zone, because this may not be the place's own.
    named: bool,
    /// The place's zone isn't known, so times are in the Mac's.
    pub borrowed: bool,
}

impl Clock {
    pub fn date(&self, ms: i64) -> Date {
        self.zoned(ms).date()
    }

    fn zoned(&self, ms: i64) -> Zoned {
        Timestamp::from_millisecond(ms).unwrap_or_default().to_zoned(self.zone.clone())
    }

    /// To the nearest minute, with the day unless it's `today`, and the zone wherever the Mac's own
    /// clock would say something else.
    pub fn write(&self, ms: i64, today: Date) -> String {
        const HALF_MINUTE: i64 = 30_000;
        let time = self.zoned(ms + HALF_MINUTE);
        let same = time.offset() == self.mac.to_offset(time.timestamp());
        let day = if time.date() == today { "" } else { "%a " };
        time.strftime(&format!("{day}%-I:%M %p{}", if same && !self.named { "" } else { " %Z" })).to_string()
    }
}

/// What the layer knows besides whether it's on.
#[derive(Default)]
pub struct Layer {
    /// For each place asked about.
    zones: Vec<Zone>,
    /// The camera a second ago.
    camera: Option<Camera>,
    /// The time a scene is set at.
    pub staged_ms: Option<i64>,
}

/// What the Weather Service said of the time zone at a place.
struct Zone {
    /// The place, as it was asked about.
    key: String,
    at: Point,
    /// None where it doesn't say.
    zone: Option<TimeZone>,
}

impl State {
    /// The time the sun is shown for: now, or that of a past scan or a forecast while one is on show.
    pub fn sun_ms(&self) -> i64 {
        let past = self.shown_ms().filter(|_| !self.is_at_newest());
        self.sun.staged_ms.or(self.forecast_ms()).or(past).unwrap_or_else(now_ms)
    }

    pub fn sun(&self) -> Option<Sun> {
        self.layers.sun.then(|| Sun::at(self.sun_ms()))
    }

    /// Whichever of the user's places in view is nearest the middle of it, or else the middle itself.
    pub fn sun_spot(&self) -> Option<Spot> {
        const EDGE: f32 = 30.0;
        const TOP: f32 = 60.0;
        const BOTTOM: f32 = 120.0;
        if !self.layers.sun || self.size[0] == 0.0 {
            return None;
        }
        let [w, h] = self.size;
        let from_middle = |p: Point| {
            let [x, y] = self.camera.project(p, self.size);
            let seen = (EDGE..w - EDGE).contains(&x) && (TOP..h - BOTTOM).contains(&y);
            seen.then(|| (x - w / 2.0).hypot(y - h / 2.0))
        };
        let near = self.watched().into_iter().filter_map(|p| Some((from_middle(p.at())?, p))).min_by(|a, b| a.0.total_cmp(&b.0));
        Some(match near {
            Some((_, place)) => Spot { at: place.at(), name: place.name, middle: false },
            None => Spot { name: "Middle of the view".into(), at: self.camera.center, middle: true },
        })
    }

    /// The clock to tell a place's times by.
    pub fn sun_clock(&self, spot: &Spot) -> Clock {
        const AROUND_M: f64 = 300_000.0;
        let mac = TimeZone::system();
        let key = zones::coordinates(spot.at);
        if let Some(zone) = self.sun.zones.iter().find(|z| !spot.middle && z.key == key).and_then(|z| z.zone.clone()) {
            return Clock { zone, mac, named: false, borrowed: false };
        }
        // Near enough to be useful, but it may be over the line, so times name it.
        let away = |p: Point| geo::distance_bearing(p, spot.at).0;
        let near = self.sun.zones.iter().filter(|z| z.zone.is_some() && away(z.at) < AROUND_M).min_by(|a, b| away(a.at).total_cmp(&away(b.at)));
        let zone = near.and_then(|z| z.zone.clone());
        Clock { borrowed: zone.is_none(), zone: zone.unwrap_or_else(|| mac.clone()), mac, named: true }
    }

    /// The day on show at a place, and its date there: today's, unless the sun is still to set on
    /// yesterday's, as it does after midnight in an Alaskan summer.
    pub fn sun_day(&self, spot: &Spot, clock: &Clock) -> (Day, Date) {
        let (ms, today) = (self.sun_ms(), clock.date(self.sun_ms()));
        let noon = today.at(12, 0, 0, 0).to_zoned(clock.zone.clone()).ok().filter(|_| !clock.borrowed);
        let day = Day::around(spot.at, noon.map_or(ms, |noon| noon.timestamp().as_millisecond()));
        let before = Day::around(spot.at, day.noon - 2 * HALF_DAY_MS);
        (if before.sunset.is_some_and(|set| set > ms) { before } else { day }, today)
    }

    /// Has the Weather Service asked for the zone of the place on show, once the map has been still
    /// for a second. Every place nearby then shares the answer, since times name their zone there.
    pub fn find_sun_zone(&mut self) {
        const NEAR_M: f64 = 25_000.0;
        let still = self.sun.camera.replace(self.camera) == Some(self.camera);
        if rune::is_headless() || !still || !self.is_online() {
            return;
        }
        // The line and the night don't need it.
        let Some(spot) = self.sun_spot().filter(|_| self.layers.sun_card || self.layers.sun_ring) else { return };
        let key = if spot.middle { rough(spot.at) } else { zones::coordinates(spot.at) };
        let is_known = |z: &Zone| z.key == key || spot.middle && geo::distance_bearing(z.at, spot.at).0 < NEAR_M;
        if self.sun.zones.iter().any(is_known) {
            return;
        }
        if let Some(finder) = &mut self.zone_finder {
            finder.find(key, std::time::Instant::now());
        }
    }

    /// Takes the time zone found for some coordinates; `None` where the service has no answer to give.
    pub fn hear_time_zone(&mut self, at: &str, name: Option<&str>) {
        let Some((lat, lon)) = at.split_once(',').and_then(|(lat, lon)| Some((lat.parse().ok()?, lon.parse().ok()?))) else { return };
        self.sun.zones.retain(|z| z.key != at);
        let zone = name.and_then(|name| TimeZone::get(name).ok());
        self.sun.zones.push(Zone { key: at.to_owned(), at: Point::from_lat_lon(lat, lon), zone });
    }
}

/// To about a kilometre: finer says more about where the user is looking than a time zone needs.
fn rough(at: Point) -> String {
    format!("{:.2},{:.2}", at.lat(), at.lon())
}

#[cfg(test)]
mod tests {
    use super::*;

    const OKLAHOMA_CITY: (f64, f64) = (35.4676, -97.5164);
    const NEW_YORK: (f64, f64) = (40.7128, -74.0060);
    const ANCHORAGE: (f64, f64) = (61.2181, -149.9003);
    const FAIRBANKS: (f64, f64) = (64.8378, -147.7164);
    const UTQIAGVIK: (f64, f64) = (71.2906, -156.7886);
    const SYDNEY: (f64, f64) = (-33.8688, 151.2093);

    fn point((lat, lon): (f64, f64)) -> Point {
        Point::from_lat_lon(lat, lon)
    }

    fn ms(utc: &str) -> i64 {
        utc.parse::<Timestamp>().unwrap().as_millisecond()
    }

    /// The US Naval Observatory's times for each date in UTC, which are to the nearest minute: from
    /// its "complete sun and moon data for one day" service, asked in December 2026.
    #[test]
    fn times_are_within_a_minute_of_the_naval_observatorys() {
        type Pick = fn(&Day) -> Option<i64>;
        let (dawn, rise, noon, set, dusk): (Pick, Pick, Pick, Pick, Pick) = (|d| d.dawn, |d| d.sunrise, |d| Some(d.noon), |d| d.sunset, |d| d.dusk);
        type On<'a> = ((f64, f64), &'a str, &'a [(Pick, &'a str)]);
        let published: &[On] = &[
            // Sunset in summer falls on the next day in UTC.
            (OKLAHOMA_CITY, "2026-06-21", &[(set, "01:48"), (dusk, "02:18"), (dawn, "10:45"), (rise, "11:15"), (noon, "18:32")]),
            (OKLAHOMA_CITY, "2026-12-21", &[(dawn, "13:07"), (rise, "13:35"), (noon, "18:28"), (set, "23:21"), (dusk, "23:49")]),
            // The days clocks change.
            (NEW_YORK, "2026-03-08", &[(dawn, "10:52"), (rise, "11:19"), (noon, "17:07"), (set, "22:55"), (dusk, "23:23")]),
            (NEW_YORK, "2026-11-01", &[(dawn, "10:58"), (rise, "11:26"), (noon, "16:40"), (set, "21:52"), (dusk, "22:21")]),
            (ANCHORAGE, "2026-06-21", &[(set, "07:42"), (rise, "12:20"), (noon, "22:02")]),
            (ANCHORAGE, "2026-12-21", &[(set, "00:41"), (dusk, "01:43"), (dawn, "18:12"), (rise, "19:14"), (noon, "21:58")]),
            (FAIRBANKS, "2026-06-21", &[(set, "08:47"), (rise, "10:58"), (noon, "21:53")]),
            (FAIRBANKS, "2026-06-22", &[(set, "08:48"), (rise, "10:58"), (noon, "21:53")]),
            (FAIRBANKS, "2026-06-23", &[(set, "08:47"), (rise, "10:59"), (noon, "21:53")]),
            // Soon after the sun comes back, when it only skims the horizon.
            (UTQIAGVIK, "2026-01-26", &[(dusk, "01:55"), (dawn, "19:21"), (rise, "21:21"), (noon, "22:40"), (set, "23:59")]),
            (UTQIAGVIK, "2026-12-21", &[(dawn, "20:56"), (dusk, "23:55")]),
            (UTQIAGVIK, "2026-06-21", &[(noon, "22:29")]),
            ((21.3069, -157.8583), "2026-09-23", &[(set, "04:27"), (dusk, "04:50"), (dawn, "15:58"), (rise, "16:21"), (noon, "22:24")]),
            ((47.6062, -122.3321), "2026-10-15", &[(set, "01:23"), (dusk, "01:54"), (dawn, "13:57"), (rise, "14:28"), (noon, "19:55")]),
            ((18.4655, -66.1057), "2026-04-10", &[(dawn, "09:49"), (rise, "10:11"), (noon, "16:26"), (set, "22:40"), (dusk, "23:02")]),
            ((-0.1807, -78.4678), "2026-06-21", &[(dawn, "10:50"), (rise, "11:12"), (noon, "17:16"), (set, "23:19"), (dusk, "23:42")]),
            (SYDNEY, "2026-01-15", &[(noon, "02:04"), (set, "09:09"), (dusk, "09:37"), (dawn, "18:32"), (rise, "19:00")]),
        ];
        let (mut worst, mut count) = (0, 0);
        for (at, date, events) in published {
            for (pick, time) in *events {
                let want = ms(&format!("{date}T{time}:00Z"));
                let got = pick(&Day::around(point(*at), want)).unwrap_or_else(|| panic!("nothing for {at:?} at {date} {time}"));
                let off = (got - want) / 1000;
                assert!(off.abs() <= 60, "{at:?} {date} {time}: {off} seconds off");
                (worst, count) = (worst.max(off.abs()), count + 1);
            }
        }
        println!("{count} times, the worst {worst} seconds from the published minute");
    }

    #[test]
    fn far_north_the_sun_may_not_set_or_rise() {
        let day = |at, utc| Day::around(point(at), ms(utc));
        let summer = day(UTQIAGVIK, "2026-06-21T22:00:00Z");
        assert!(summer.sunny && summer.sunrise.is_none() && summer.sunset.is_none() && summer.dawn.is_none());
        let (from, until) = summer.sunlit().unwrap();
        assert_eq!(until - from, 2 * HALF_DAY_MS);
        let winter = day(UTQIAGVIK, "2026-12-21T22:00:00Z");
        assert!(!winter.sunny && winter.sunrise.is_none() && winter.sunset.is_none() && winter.sunlit().is_none());
        assert!(winter.dawn.is_some() && winter.dusk.is_some(), "it still gets light");
        let bright = day(FAIRBANKS, "2026-06-21T22:00:00Z");
        assert!(bright.sunrise.is_some() && bright.dawn.is_none(), "it never gets dark");
    }

    /// JPL Horizons' azimuth and elevation, without the air's bending.
    #[test]
    fn directions_and_heights_match_jpls() {
        let published = [
            (OKLAHOMA_CITY, "2026-06-21T00:00:00Z", 285.4046, 19.5129),
            (OKLAHOMA_CITY, "2026-06-21T06:00:00Z", 351.5134, -30.6164),
            (OKLAHOMA_CITY, "2026-06-21T12:00:00Z", 66.3577, 7.3040),
            (OKLAHOMA_CITY, "2026-06-21T18:00:00Z", 147.9132, 76.1179),
            (ANCHORAGE, "2026-12-21T00:00:00Z", 207.8982, 1.8026),
            (ANCHORAGE, "2026-12-21T12:00:00Z", 42.9890, -46.7964),
            (SYDNEY, "2026-01-15T00:00:00Z", 73.2108, 59.7955),
            (SYDNEY, "2026-01-15T06:00:00Z", 267.8166, 36.9424),
        ];
        for (at, utc, bearing, up) in published {
            let look = Sun::at(ms(utc)).look(point(at));
            assert!((look.bearing - bearing).abs() < 0.05 && (look.height - up).abs() < 0.02, "{at:?} {utc}: {look:?}");
            assert_eq!(height(point(at), ms(utc)), look.height);
        }
    }

    #[test]
    fn the_line_is_where_the_sun_is_on_the_horizon() {
        for utc in ["2026-03-20T12:00:00Z", "2026-06-21T01:00:00Z", "2026-12-21T23:00:00Z"] {
            let sun = Sun::at(ms(utc));
            assert!((sun.look(sun.overhead()).height - 90.0).abs() < 1e-3);
            for lat in [-30.0, 0.0, 35.0, 60.0] {
                let [rising, setting] = sun.edges(lat).unwrap();
                for (lon, east) in [(rising, true), (setting, false)] {
                    let look = sun.look(Point::from_lat_lon(lat, lon));
                    assert!((look.height - HORIZON).abs() < 1e-6 && (look.bearing < 180.0) == east, "{utc} {lat}: {look:?}");
                }
            }
        }
        assert!(Sun::at(ms("2026-06-21T12:00:00Z")).edges(75.0).is_none());
    }

    /// The sun at a saved place, whose zone is known.
    fn told(at: (f64, f64), zone: Option<&str>, mac: &str, utc: &str) -> (Day, Date, Clock) {
        let mut s = State::new();
        (s.layers.sun, s.size, s.sun.staged_ms) = (true, [1280.0, 820.0], Some(ms(utc)));
        s.camera = Camera::around(point(at), 90_000.0, s.size);
        s.places = vec![crate::places::Place::new("Home", point(at))];
        if let Some(zone) = zone {
            s.hear_time_zone(&zones::coordinates(point(at)), Some(zone));
        }
        let spot = s.sun_spot().unwrap();
        assert_eq!((spot.name.as_str(), spot.middle), ("Home", false));
        let mut clock = s.sun_clock(&spot);
        if clock.borrowed {
            clock.zone = TimeZone::get(mac).unwrap();
        }
        clock.mac = TimeZone::get(mac).unwrap();
        let (day, today) = s.sun_day(&spot, &clock);
        (day, today, clock)
    }

    #[test]
    fn times_name_their_zone_unless_it_is_the_macs() {
        let chicago = "America/Chicago";
        let written = |at, zone, mac, utc| {
            let (day, today, clock) = told(at, zone, mac, utc);
            [day.sunrise, day.sunset].map(|t| clock.write(t.unwrap(), today))
        };
        let noon = "2026-12-21T18:00:00Z";
        assert_eq!(written(OKLAHOMA_CITY, Some(chicago), chicago, noon), ["7:35 AM", "5:21 PM"]);
        assert_eq!(written(OKLAHOMA_CITY, Some(chicago), "America/New_York", noon), ["7:35 AM CST", "5:21 PM CST"]);
        assert_eq!(written(OKLAHOMA_CITY, None, "America/New_York", noon), ["8:35 AM EST", "6:21 PM EST"], "the Mac\u{2019}s, and it says so");
        assert_eq!(written(ANCHORAGE, Some("America/Anchorage"), chicago, "2026-12-21T20:00:00Z"), ["10:14 AM AKST", "3:41 PM AKST"]);
        // Phoenix keeps Denver's time only in winter.
        let phoenix = (33.4484, -112.0740);
        assert!(!written(phoenix, Some("America/Phoenix"), "America/Denver", noon)[0].contains("MST"));
        assert!(written(phoenix, Some("America/Phoenix"), "America/Denver", "2026-07-01T18:00:00Z")[0].ends_with("MST"));
    }

    #[test]
    fn the_day_is_the_places_own() {
        let chicago = "America/Chicago";
        let told_times = |at, zone, utc| {
            let (day, today, clock) = told(at, Some(zone), zone, utc);
            (today.to_string(), [day.sunrise, day.sunset].map(|t| clock.write(t.unwrap(), today)))
        };
        // It's already the 22nd in UTC.
        let evening = told_times(OKLAHOMA_CITY, chicago, "2026-06-22T01:00:00Z");
        assert_eq!(evening, ("2026-06-21".into(), ["6:15 AM".into(), "8:49 PM".into()]));
        assert_eq!(told_times(OKLAHOMA_CITY, chicago, "2026-06-21T05:10:00Z").1, evening.1, "just after midnight");
        // The clocks go forward, then back, between midnight and dawn.
        let new_york = "America/New_York";
        assert_eq!(told_times(NEW_YORK, new_york, "2026-03-08T06:30:00Z").1, ["7:19 AM", "6:55 PM"]);
        assert_eq!(told_times(NEW_YORK, new_york, "2026-11-01T05:30:00Z").1, ["6:26 AM", "4:52 PM"]);
        // The sun sets after midnight: until it has, that's the sunset to tell of.
        let anchorage = "America/Anchorage";
        assert_eq!(told_times(FAIRBANKS, anchorage, "2026-06-21T20:00:00Z").1, ["2:58 AM", "Mon 12:48 AM"]);
        assert_eq!(told_times(FAIRBANKS, anchorage, "2026-06-22T08:30:00Z").1, ["Sun 2:58 AM", "12:48 AM"]);
        assert!(told_times(FAIRBANKS, anchorage, "2026-06-22T09:00:00Z").1[1].starts_with("Tue 12:4"), "once it has, the next one");
    }

    #[test]
    fn the_sun_is_where_it_was_for_a_past_scan() {
        let mut s = State::new();
        s.layers.sun = true;
        assert!((s.sun_ms() - now_ms()).abs() < 5000);
        let past = now_ms() - 40 * 60_000;
        s.show_example(crate::rotation::example(crate::rotation::Spot { ground_m: 62_000.0, bearing: 228.0 }, past), s.camera);
        assert!((s.sun_ms() - now_ms()).abs() < 5000, "following the newest, it goes by the clock");
        s.playback.at = Some(past);
        assert_eq!(s.sun_ms(), s.shown_ms().unwrap());
        assert!((s.sun_ms() - now_ms()).abs() > 30 * 60_000);
        s.layers.sun = false;
        assert!(s.sun().is_none() && s.sun_spot().is_none());
    }

    #[test]
    fn the_place_told_of_is_the_users_nearest_the_middle_or_the_middle_itself() {
        let mut s = State::new();
        (s.layers.sun, s.size) = (true, [1280.0, 820.0]);
        s.camera = Camera::around(point(OKLAHOMA_CITY), 90_000.0, s.size);
        assert!(s.sun_spot().unwrap().middle);
        s.location.at = Some(Point::from_lat_lon(35.9, -97.0));
        assert_eq!(s.sun_spot().unwrap().name, "Your location");
        s.places = vec![crate::places::Place::new("Work", Point::from_lat_lon(35.5, -97.5)), crate::places::Place::new("Away", point(ANCHORAGE))];
        assert_eq!(s.sun_spot().unwrap().name, "Work");
        // A zone found nearby will do for the middle, which always names it.
        s.camera = Camera::around(point(ANCHORAGE), 20_000.0, s.size);
        s.places.clear();
        s.hear_time_zone("61.50,-149.50", Some("America/Anchorage"));
        s.hear_time_zone("61.22,-149.90", None);
        let clock = s.sun_clock(&s.sun_spot().unwrap());
        assert!(!clock.borrowed && clock.write(ms("2026-12-21T19:14:00Z"), clock.date(ms("2026-12-21T19:14:00Z"))) == "10:14 AM AKST");
    }
}
