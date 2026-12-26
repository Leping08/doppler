//! Where a warned storm was seen, where it's heading, and when it comes near a place.
//!
//! The Weather Service gives one fix, one direction and one speed, so everything here is a straight
//! line from them. No further than the warning lasts: the office doesn't look past that either.

use jiff::Timestamp;
use jiff::tz::TimeZone;

use crate::alerts::Warning;
use crate::geo::{Point, destination, distance_bearing};
use crate::places::Place;
use crate::units::Units;

const MILE_M: f64 = 1609.344;
/// A storm this close has reached a place. Its rain, hail and wind are miles across, and of 119
/// later fixes in warnings from December 2026, 19 in 20 lay within about this far of the path.
pub const REACH_M: f64 = 3.0 * MILE_M;
/// Beyond this a storm isn't near. Offices usually draw warnings 6 to 8 miles to each side of the path.
pub const NEAR_M: f64 = 10.0 * MILE_M;
/// The same fixes were up to about 4 miles ahead or behind: 5 minutes for a typical storm.
const SLACK_SECONDS: i64 = 5 * 60;
/// Storms change course and speed, so an older fix than this is worth pointing out.
const OLD_SECONDS: i64 = 20 * 60;
/// No warning for a storm looks further ahead than this: a time or place must be wrong.
const LONGEST_SECONDS: i64 = 3 * 3600;
const FARTHEST_M: f64 = 300_000.0;
const MARK_SECONDS: i64 = 15 * 60;

/// A storm as last located, and its motion.
#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    pub seen: Timestamp,
    /// One point for a storm; several, in order along it, for a line of them.
    pub points: Vec<Point>,
    metres_per_second: f64,
    /// Degrees it's heading toward.
    bearing: f64,
}

/// How a storm comes closest to a place before its warning ends.
#[derive(Clone, Copy, Debug)]
pub struct Approach {
    pub metres: f64,
    /// Degrees from the place toward the storm.
    pub bearing: f64,
    pub at: Timestamp,
    /// When it comes within [`REACH_M`], and when it was last that close.
    pub reach: Option<(Timestamp, Timestamp)>,
}

impl Track {
    /// Reads the fix from `2026-12-26T07:21:00-00:00...storm...233DEG...32KT...36.69,-87.4`. A line
    /// of storms gives its points with spaces between. One bad point loses them all, since a line
    /// with a gap would be somewhere else.
    pub fn parse(text: &str, [east, north]: [f32; 2]) -> Option<Self> {
        let (seen, rest) = text.split_once("...")?;
        let points: Vec<Point> = rest.rsplit("...").next()?.split_whitespace().map(point).collect::<Option<_>>()?;
        let (east, north) = (east as f64, north as f64);
        let bearing = east.atan2(north).to_degrees().rem_euclid(360.0);
        let track = Self { seen: seen.trim().parse().ok()?, points, metres_per_second: east.hypot(north), bearing };
        (!track.points.is_empty()).then_some(track)
    }

    /// The fix belongs to a warning around `center` that ends at `expires`.
    pub fn fits(&self, center: Point, expires: Timestamp) -> bool {
        (1..=LONGEST_SECONDS).contains(&self.seconds_to(expires)) && self.points.iter().all(|&p| distance_bearing(center, p).0 < FARTHEST_M)
    }

    fn seconds_to(&self, time: Timestamp) -> i64 {
        time.as_second() - self.seen.as_second()
    }

    /// Where the storm is at a time. Before it was seen, that's where it was seen.
    pub fn at(&self, time: Timestamp) -> Vec<Point> {
        let metres = self.metres_per_second * self.seconds_to(time).max(0) as f64;
        self.points.iter().map(|&p| destination(p, metres, self.bearing)).collect()
    }

    /// It moves less in this time than distances are given to.
    pub fn is_still(&self, until: Timestamp) -> bool {
        self.metres_per_second * (self.seconds_to(until) as f64) < MILE_M
    }

    /// The way it's heading on the map: x to the right, y down.
    pub fn direction(&self) -> [f64; 2] {
        let (sin, cos) = self.bearing.to_radians().sin_cos();
        [sin, -cos]
    }

    /// Every quarter of an hour on the clock from when it was seen until `expires`. None when they'd
    /// crowd together at `scale`, in points per Mercator unit.
    pub fn marks(&self, expires: Timestamp, scale: f64) -> Vec<Timestamp> {
        const ROOM: f64 = 20.0;
        let apart = self.metres_per_second * MARK_SECONDS as f64 * self.points[0].per_metre() * scale;
        if self.is_still(expires) || apart < ROOM {
            return Vec::new();
        }
        let first = self.seen.as_second().div_euclid(MARK_SECONDS) + 1;
        let last = expires.as_second().div_euclid(MARK_SECONDS);
        (first..=last).filter_map(|n| Timestamp::from_second(n * MARK_SECONDS).ok()).collect()
    }

    /// `None` once `expires` has come before the fix.
    pub fn closest(&self, place: Point, expires: Timestamp) -> Option<Approach> {
        const STEP: i64 = 10;
        let span = self.seconds_to(expires);
        // On a flat map around the place, in metres east and north, the storm slides in a straight line.
        let flat = |points: Vec<Point>| -> Vec<[f64; 2]> {
            let from_place = |p| {
                let (metres, bearing) = distance_bearing(place, p);
                [metres * bearing.to_radians().sin(), metres * bearing.to_radians().cos()]
            };
            points.into_iter().map(from_place).collect()
        };
        let (first, last) = (flat(self.at(self.seen)), flat(self.at(expires)));
        let nearest = |seconds: i64| {
            let along = seconds as f64 / span as f64;
            let now: Vec<[f64; 2]> = first.iter().zip(&last).map(|(a, b)| [0, 1].map(|i| a[i] + (b[i] - a[i]) * along)).collect();
            nearest_on(&now)
        };
        let steps = || (0..span).step_by(STEP as usize).chain((span > 0).then_some(span));
        let time = |seconds: i64| Timestamp::from_second(self.seen.as_second() + seconds).ok();
        let away = |[x, y]: [f64; 2]| x.hypot(y);
        let (seconds, [x, y]) = steps().map(|s| (s, nearest(s))).min_by(|a, b| away(a.1).total_cmp(&away(b.1)))?;
        let mut within = steps().filter(|&s| away(nearest(s)) <= REACH_M);
        let reach = within.next().and_then(|from| Some((time(from)?, time(within.last().unwrap_or(from))?)));
        Some(Approach { metres: x.hypot(y), bearing: x.atan2(y).to_degrees().rem_euclid(360.0), at: time(seconds)?, reach })
    }
}

fn point(text: &str) -> Option<Point> {
    let (lat, lon) = text.split_once(',')?;
    let (lat, lon) = (lat.parse().ok()?, lon.parse().ok()?);
    ((-85.0..=85.0).contains(&lat) && (-180.0..=180.0).contains(&lon)).then(|| Point::from_lat_lon(lat, lon))
}

/// The point nearest the origin on a line through `points`, or the only one.
fn nearest_on(points: &[[f64; 2]]) -> [f64; 2] {
    let ends = points.iter().zip(points.iter().skip(1).chain(points.last()));
    let nearest = ends.map(|(a, b)| {
        let d = [b[0] - a[0], b[1] - a[1]];
        let length = d[0] * d[0] + d[1] * d[1];
        let t = if length > 0.0 { (-(a[0] * d[0] + a[1] * d[1]) / length).clamp(0.0, 1.0) } else { 0.0 };
        [a[0] + d[0] * t, a[1] + d[1] * t]
    });
    nearest.min_by(|a, b| a[0].hypot(a[1]).total_cmp(&b[0].hypot(b[1]))).unwrap_or([f64::INFINITY; 2])
}

/// Halfway along a line of storms.
pub fn middle(points: &[Point]) -> Point {
    let length = |w: &[Point]| (w[1].x - w[0].x).hypot(w[1].y - w[0].y);
    let mut left = points.windows(2).map(length).sum::<f64>() / 2.0;
    for w in points.windows(2) {
        let t = left / length(w);
        if t <= 1.0 {
            return Point { x: w[0].x + (w[1].x - w[0].x) * t, y: w[0].y + (w[1].y - w[0].y) * t };
        }
        left -= length(w);
    }
    points[0]
}

/// What a warning's storm means for one place.
pub struct Arrival {
    /// Such as "Reaches Home around 6:40 PM".
    pub text: String,
    /// The storm has been, or is heading away.
    pub past: bool,
    /// When it comes near.
    pub at: Timestamp,
}

pub fn arrival_text(warning: &Warning, place: &Place, now: Timestamp, zone: &TimeZone, units: Units) -> Option<String> {
    Some(arrival(warning, place, now, zone, units)?.text)
}

/// `None` when the storm doesn't come near, isn't located, or the warning has ended: never a sign
/// that a place is safe.
pub fn arrival(warning: &Warning, place: &Place, now: Timestamp, zone: &TimeZone, units: Units) -> Option<Arrival> {
    let expires = warning.expires;
    let track = warning.track.as_ref().filter(|_| now < expires)?;
    let near = track.closest(place.at(), expires).filter(|a| a.metres <= NEAR_M)?;
    let name = if place.name == "Your location" { "your location" } else { &place.name };
    let away = format!("about {} {} of {name}", units.rough_distance(near.metres.max(MILE_M)), direction_word(near.bearing));
    let clock = |t: Timestamp| t.to_zoned(zone.clone()).strftime("%-I:%M %p").to_string();
    let (start, end) = near.reach.unwrap_or((near.at, near.at));
    let until = |t: Timestamp| t.as_second() - now.as_second();
    let reaches = near.reach.is_some();
    let mut past = false;
    let mut text = if !reaches && track.is_still(expires) {
        format!("Storm {away}, hardly moving")
    } else if !reaches && track.seconds_to(near.at) <= 0 {
        past = true;
        format!("Storm moving away from {name}, but the warning is still in effect")
    } else if !reaches && near.at.as_second() >= expires.as_second() {
        format!("Still {away} when this warning ends, and getting closer")
    } else if until(start) > 0 {
        let when = if until(start) < SLACK_SECONDS { "within minutes".into() } else { format!("around {}", clock(rounded(start, expires))) };
        if reaches { format!("Reaches {name} {when}") } else { format!("Passes {away} {when}") }
    } else if until(end) > -SLACK_SECONDS {
        if reaches { format!("Probably near {name} now") } else { format!("Probably passing {away} now") }
    } else {
        past = true;
        format!("Has probably passed {name} already, but the warning is still in effect")
    };
    if -until(track.seen) > OLD_SECONDS {
        text += &format!(". Storm last located at {}", clock(track.seen));
    }
    Some(Arrival { text, past, at: start })
}

/// To the nearest 5 minutes that isn't past the warning's end.
fn rounded(time: Timestamp, expires: Timestamp) -> Timestamp {
    const STEP: i64 = 5 * 60;
    let nearest = (time.as_second() + STEP / 2).div_euclid(STEP) * STEP;
    let seconds = if nearest > expires.as_second() { nearest - STEP } else { nearest };
    Timestamp::from_second(seconds).unwrap_or(time)
}

fn direction_word(bearing: f64) -> &'static str {
    const NAMES: [&str; 8] = ["north", "northeast", "east", "southeast", "south", "southwest", "west", "northwest"];
    NAMES[(bearing / 45.0).round() as usize % 8]
}

#[cfg(test)]
mod tests {
    use super::*;

    const SEEN: &str = "2026-12-26T00:03:00Z";
    /// 60 mph, heading east.
    const EAST: [f32; 2] = [26.8224, 0.0];

    fn time(text: &str) -> Timestamp {
        format!("2026-12-26T{text}:00Z").parse().unwrap()
    }

    fn start() -> Point {
        Point::from_lat_lon(36.0, -97.0)
    }

    fn track(motion: [f32; 2]) -> Track {
        Track::parse(&format!("{SEEN}...storm...270DEG...52KT...36.0,-97.0"), motion).unwrap()
    }

    /// A place so many miles east and north of where the storm was seen.
    fn place(east: f64, north: f64) -> Point {
        destination(start(), east.hypot(north) * MILE_M, east.atan2(north).to_degrees())
    }

    fn warning(track: Track, expires: &str) -> Warning {
        let expires = time(expires);
        let json = format!(
            r#"{{"features":[{{"geometry":{{"type":"Polygon","coordinates":[[[-97,36],[-96,36],[-96,37],[-97,36]]]}},
            "properties":{{"id":"a","areaDesc":"X","event":"Tornado Warning","expires":"{expires}"}}}}]}}"#
        );
        Warning { track: Some(track), ..crate::alerts::parse(&json).unwrap().remove(0) }
    }

    /// What's said at `now` about a place so many miles east and north of the storm as seen at 0:03.
    fn said(track: Track, expires: &str, (east, north): (f64, f64), now: &str) -> Option<String> {
        arrival_text(&warning(track, expires), &Place::new("Home", place(east, north)), time(now), &TimeZone::UTC, Units::default())
    }

    #[test]
    fn a_fix_is_a_point_or_a_line_of_them() {
        let one = Track::parse("2026-12-26T07:21:00-00:00...storm...233DEG...32KT...36.69,-87.4", EAST).unwrap();
        assert_eq!(one.seen, "2026-12-26T07:21:00Z".parse().unwrap());
        assert_eq!(one.points, [Point::from_lat_lon(36.69, -87.4)]);
        let line = Track::parse("2026-12-24T12:29:00-00:00...storm...234DEG...40KT...43.29,-78.74 43.08,-78.61 42.75,-78.63", EAST).unwrap();
        assert_eq!(line.points.len(), 3);
        assert_eq!(line.points[2], Point::from_lat_lon(42.75, -78.63));
        for bad in ["", "...", "2026-12-24T12:29:00-00:00", "2026-12-24T12:29:00-00:00...storm...234DEG...40KT...43.29,-78.74 43.08"] {
            assert_eq!(Track::parse(bad, EAST), None, "from {bad:?}");
        }
    }

    #[test]
    fn a_storm_moves_as_far_as_its_speed_says() {
        let t = track(EAST);
        let (metres, bearing) = distance_bearing(start(), t.at(time("00:33"))[0]);
        assert!((metres / MILE_M - 30.0).abs() < 0.01 && (bearing - 90.0).abs() < 0.01, "{metres} {bearing}");
        assert!(distance_bearing(start(), t.at(time("00:00"))[0]).0 < 0.01, "nothing is known from before it was seen");
    }

    #[test]
    fn marks_fall_on_quarter_hours_until_the_warning_ends() {
        let close = 16f64.exp2();
        assert_eq!(track(EAST).marks(time("00:45"), close), ["00:15", "00:30", "00:45"].map(time));
        assert_eq!(track([0.0; 2]).marks(time("00:45"), close), []);
        assert_eq!(track(EAST).marks(time("00:45"), 12f64.exp2()), [], "they'd crowd together from far out");
    }

    #[test]
    fn the_closest_approach_says_how_near_when_and_on_which_side() {
        let end = time("00:48");
        let hit = track(EAST).closest(place(20.0, 0.0), end).unwrap();
        assert!(hit.metres < 300.0, "{hit:?}");
        assert!((hit.at.as_second() - time("00:23").as_second()).abs() <= 10, "{hit:?}");
        assert!((hit.reach.unwrap().0.as_second() - time("00:20").as_second()).abs() <= 10, "its edge comes first: {hit:?}");

        let miss = track(EAST).closest(place(20.0, -6.0), end).unwrap();
        assert!((miss.metres / MILE_M - 6.0).abs() < 0.1 && miss.reach.is_none(), "{miss:?}");
        assert_eq!(direction_word(miss.bearing), "north");

        let away = track(EAST).closest(place(-8.0, 0.0), end).unwrap();
        assert_eq!(away.at, time("00:03"), "it was nearest when it was seen");
        assert!(track(EAST).closest(start(), time("00:00")).is_none());
    }

    #[test]
    fn a_line_of_storms_is_as_near_as_its_nearest_part() {
        let line = Track { points: vec![place(0.0, 20.0), place(0.0, -20.0)], ..track(EAST) };
        let hit = line.closest(place(20.0, 11.0), time("00:48")).unwrap();
        assert!(hit.metres < 300.0, "between its points: {hit:?}");
        let past_the_end = line.closest(place(20.0, 26.0), time("00:48")).unwrap();
        assert!((past_the_end.metres / MILE_M - 6.0).abs() < 0.1, "{past_the_end:?}");
        let off = distance_bearing(middle(&line.points), start()).0;
        assert!(off < 500.0, "halfway on the map is nearly halfway on the ground: {off}");
    }

    #[test]
    fn an_arrival_is_rounded_and_never_more_than_about() {
        let home = |at, now| said(track(EAST), "00:48", at, now).unwrap();
        // Within reach at 0:20, then at 0:22.
        assert_eq!(home((20.0, 0.0), "00:05"), "Reaches Home around 12:20 AM");
        assert_eq!(home((22.0, 0.0), "00:05"), "Reaches Home around 12:20 AM");
        assert_eq!(home((23.0, 0.0), "00:05"), "Reaches Home around 12:25 AM");
        assert_eq!(home((20.0, -6.0), "00:05"), "Passes about 6 mi north of Home around 12:25 AM");
        assert_eq!(home((20.0, 6.0), "00:05"), "Passes about 6 mi south of Home around 12:25 AM");
        assert_eq!(rounded(time("00:43"), time("00:44")), time("00:40"), "never past the warning's end");
    }

    #[test]
    fn a_time_that_has_gone_by_is_not_given_as_if_ahead() {
        let home = |at, now| said(track(EAST), "00:48", at, now).unwrap();
        assert_eq!(home((20.0, 0.0), "00:17"), "Reaches Home within minutes");
        assert_eq!(home((20.0, 0.0), "00:21"), "Probably near Home now");
        assert_eq!(home((20.0, -6.0), "00:23"), "Probably passing about 6 mi north of Home now");
        assert_eq!(home((10.0, 0.0), "00:22"), "Has probably passed Home already, but the warning is still in effect");
        assert_eq!(home((-8.0, 0.0), "00:05"), "Storm moving away from Home, but the warning is still in effect");
    }

    #[test]
    fn an_old_fix_is_pointed_out() {
        assert_eq!(said(track(EAST), "00:48", (40.0, 0.0), "00:25").unwrap(), "Reaches Home around 12:40 AM. Storm last located at 12:03 AM");
    }

    #[test]
    fn nothing_is_said_past_the_warnings_end_or_far_from_the_path() {
        assert_eq!(said(track(EAST), "00:33", (38.0, 0.0), "00:05").unwrap(), "Still about 8 mi west of Home when this warning ends, and getting closer");
        assert_eq!(said(track(EAST), "00:33", (45.0, 0.0), "00:05"), None);
        assert_eq!(said(track(EAST), "00:33", (20.0, 12.0), "00:05"), None);
        assert_eq!(said(track(EAST), "00:33", (20.0, 0.0), "00:33"), None, "the warning has ended");
    }

    #[test]
    fn a_storm_that_hardly_moves_has_no_arrival_time() {
        assert_eq!(said(track([0.0; 2]), "00:48", (6.0, 0.0), "00:05").unwrap(), "Storm about 6 mi west of Home, hardly moving");
        assert_eq!(said(track([0.0; 2]), "00:48", (1.0, 0.0), "00:05").unwrap(), "Probably near Home now");
    }
}
