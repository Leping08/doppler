//! What the Hurricane Center says of each storm: its list of the ones active now, and an advisory's forecast, cone and
//! coasts.

use jiff::Timestamp;
use jiff::civil::DateTime;
use jiff::tz::TimeZone;
use serde_json::Value;

use super::shapefile::{Row, shapes, table, unzip};
use super::{Ahead, Coast, Forecast, HOUR_MS, Kind, Was};
use crate::geo::Point;
use crate::net::Result;
use crate::stations::KNOT;

/// The most there have ever been at once is well under this.
const MOST_STORMS: usize = 20;
/// Cones have up to about 2,500 points.
const MOST_POINTS: usize = 6000;
/// Advisories' files are only taken from here, whatever the list says.
const FILES: &str = "https://www.nhc.noaa.gov/gis/";

/// A storm on the list, and where its files are.
#[derive(Clone, Debug, PartialEq)]
pub struct Listed {
    /// The ocean, the storm's number there and the year, such as "al142024".
    pub id: String,
    pub name: String,
    pub kind: Kind,
    pub at: Point,
    /// In metres per second.
    pub wind: f64,
    /// In millibars.
    pub pressure: Option<f64>,
    /// The way it's heading in degrees, and how fast in metres per second.
    pub motion: Option<(f64, f64)>,
    pub advisory: String,
    pub issued_ms: i64,
    /// Where its forecast is. The last word on a storm may come without one.
    pub forecast: Option<Source>,
    /// Where its past track is.
    pub past: Option<Source>,
}

/// Where a file is, and what else changes when the file does.
#[derive(Clone, Debug, PartialEq)]
pub struct Source {
    pub url: String,
    /// Empty for a forecast: each has an address of its own.
    stamp: String,
}

/// Every storm on the list, and how many more there are that can't be read. A list that isn't one is an error, never
/// an empty list.
pub fn list(json: &[u8]) -> Result<(Vec<Listed>, usize)> {
    let json: Value = serde_json::from_slice(json)?;
    let all = json["activeStorms"].as_array().ok_or("the list of storms isn't one")?;
    let mut storms: Vec<Listed> = Vec::new();
    for storm in all.iter().take(MOST_STORMS).filter_map(listed) {
        if storms.iter().all(|s| s.id != storm.id) {
            storms.push(storm);
        }
    }
    let unread = all.len() - storms.len();
    Ok((storms, unread))
}

fn listed(storm: &Value) -> Option<Listed> {
    let id = text(&storm["id"]).to_lowercase();
    if id.len() != 8 || !id.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return None;
    }
    let at = place(number(&storm["latitudeNumeric"], -90.0, 90.0)?, number(&storm["longitudeNumeric"], -360.0, 360.0)?)?;
    let issued = [&storm["publicAdvisory"]["issuance"], &storm["lastUpdate"]].into_iter().find_map(|t| text(t).parse::<Timestamp>().ok())?;
    let motion = number(&storm["movementDir"], 0.0, 360.0).zip(number(&storm["movementSpeed"], 0.0, 150.0));
    let file = |product: &Value| Some(text(&product["zipFile"])).filter(|url| url.starts_with(FILES) && url.ends_with(".zip"));
    let past = &storm["bestTrackGIS"];
    let past_stamp = || text(&past["fileUpdateTime"]) + &text(&past["issuance"]);
    Some(Listed {
        name: plain(&text(&storm["name"])),
        kind: Kind::of(&text(&storm["classification"])),
        at,
        wind: number(&storm["intensity"], 0.0, 250.0)? * KNOT,
        pressure: number(&storm["pressure"], 800.0, 1100.0),
        motion: motion.map(|(bearing, knots)| (bearing, knots * KNOT)),
        advisory: numbered(&text(&storm["publicAdvisory"]["advNum"])),
        issued_ms: issued.as_millisecond(),
        forecast: file(&storm["forecastTrack"]).map(|url| Source { url, stamp: String::new() }),
        past: file(past).map(|url| Source { url, stamp: past_stamp() }),
        id,
    })
}

/// The list has some numbers as text.
fn text(value: &Value) -> String {
    match value {
        Value::String(text) => text.trim().to_owned(),
        Value::Number(number) => number.to_string(),
        _ => String::new(),
    }
}

fn number(value: &Value, least: f64, most: f64) -> Option<f64> {
    text(value).parse::<f64>().ok().filter(|n| (least..=most).contains(n))
}

/// A name fit to show, whatever was in it.
fn plain(name: &str) -> String {
    const LONGEST: usize = 48;
    name.chars().filter(|c| !c.is_control()).take(LONGEST).collect::<String>().replace("Remnants Of", "Remnants of")
}

/// An advisory's number as the Center writes it in words: "10A" for "010A".
fn numbered(advisory: &str) -> String {
    plain(advisory.trim_start_matches('0'))
}

/// A place on the map. The files write the far side of 180 degrees both ways, so it's always made to follow on from the
/// Pacific here: a storm crossing the line keeps going west.
fn place(lat: f64, lon: f64) -> Option<Point> {
    const EAST: f64 = 110.0;
    let on_earth = lat.is_finite() && lon.is_finite() && lat.abs() < 85.0 && lon.abs() <= 360.0;
    if !on_earth {
        return None;
    }
    let turns = if lon > EAST {
        -1.0
    } else if lon <= EAST - 360.0 {
        1.0
    } else {
        0.0
    };
    Some(Point::from_lat_lon(lat, lon + turns * 360.0))
}

/// Reads an advisory's zip of shapefiles.
pub fn forecast(zip: &[u8]) -> Result<Forecast> {
    let rows = table(&unzip(zip, "_5day_pts.dbf")?.ok_or("an advisory without a forecast")?)?;
    let first = rows.first().ok_or("an advisory without a forecast")?;
    let issued_ms = issued(first.text("ADVDATE")).ok_or("an advisory from an unknown time")?;
    let mut points: Vec<Ahead> = rows.iter().take(40).filter_map(|row| ahead(row, issued_ms)).collect();
    points.sort_by_key(|p| p.ms);
    if points.is_empty() {
        return Err("an advisory without a forecast".into());
    }
    let cone = cone(zip)?;
    let flat: Vec<f64> = cone.iter().flat_map(|p| [p.x, p.y]).collect();
    let inside = earcutr::earcut(&flat, &[], 2).unwrap_or_default().into_iter().map(|i| i as u32).collect();
    Ok(Forecast { title: plain(first.text("STORMNAME")), advisory: numbered(first.text("ADVISNUM")), issued_ms, points, cone, inside, coasts: coasts(zip)? })
}

/// Reads one point of a forecast.
fn ahead(row: &Row, issued_ms: i64) -> Option<Ahead> {
    let hours = row.number("TAU").filter(|h| (0.0..=240.0).contains(h))?;
    // The first says where the storm is as the advisory is issued. The hours of the others are only a guide: they
    // count from up to six hours before.
    let ms = if hours == 0.0 { issued_ms } else { valid(row.text("VALIDTIME"), issued_ms + hours as i64 * HOUR_MS)? };
    let wind = row.number("MAXWIND").filter(|w| (0.0..=250.0).contains(w))? * KNOT;
    Some(Ahead { ms, at: position(row)?, wind, tropical: !row.text("STORMSRC").starts_with("Post") })
}

/// The edge of the cone, each point once. It's one area with one edge, and without it there's still a track.
fn cone(zip: &[u8]) -> Result<Vec<Point>> {
    let areas = unzip(zip, "_5day_pgn.shp")?.map(|shp| shapes(&shp)).transpose()?.unwrap_or_default();
    let mut edge = areas.into_iter().flatten().next().map(|ring| line(&ring)).unwrap_or_default();
    if edge.first() == edge.last() {
        edge.pop();
    }
    Ok(edge)
}

/// The stretches of coast under a watch or warning. Most advisories have none, and then no file of them either.
fn coasts(zip: &[u8]) -> Result<Vec<(Coast, Vec<Point>)>> {
    let (Some(rows), Some(lines)) = (unzip(zip, "_ww_wwlin.dbf")?, unzip(zip, "_ww_wwlin.shp")?) else { return Ok(Vec::new()) };
    let mut coasts = Vec::new();
    for (row, parts) in table(&rows)?.iter().zip(shapes(&lines)?) {
        let Some(coast) = Coast::of(row.text("TCWW")) else { continue };
        coasts.extend(parts.iter().map(|part| line(part)).filter(|line| !line.is_empty()).map(|line| (coast, line)));
    }
    // Watches first, so that warnings are drawn over them.
    coasts.sort_by_key(|(coast, _)| std::cmp::Reverse(*coast));
    Ok(coasts)
}

/// Its points on the map, thinned out if there are far more than there should be.
fn line(points: &[[f64; 2]]) -> Vec<Point> {
    let step = points.len().div_ceil(MOST_POINTS).max(1);
    points.iter().step_by(step).filter_map(|&[lon, lat]| place(lat, lon)).collect()
}

/// Reads where a storm has been from its zip of shapefiles, oldest first.
pub fn past(zip: &[u8]) -> Result<Vec<Was>> {
    let rows = table(&unzip(zip, "_pts.dbf")?.ok_or("a past track without points")?)?;
    let mut points: Vec<Was> = rows.iter().take(1000).filter_map(was).collect();
    points.sort_by_key(|p| p.ms);
    Ok(points)
}

/// Reads one point of a past track.
fn was(row: &Row) -> Option<Was> {
    // The year, month, day and hour as one number.
    let time = row.number("DTG").filter(|t| (1.0e9..1.0e10).contains(t))? as i64;
    let part = |over: i64| (time / over % 100) as i8;
    let ms = utc_ms(DateTime::new((time / 1_000_000) as i16, part(10_000), part(100), part(1), 0, 0, 0).ok()?)?;
    Some(Was { ms, at: position(row)?, wind: row.number("INTENSITY").unwrap_or(0.0).clamp(0.0, 250.0) * KNOT })
}

fn position(row: &Row) -> Option<Point> {
    place(row.number("LAT")?, row.number("LON")?)
}

fn utc_ms(at: DateTime) -> Option<i64> {
    Some(at.to_zoned(TimeZone::UTC).ok()?.timestamp().as_millisecond())
}

/// Reads a time such as "1100 AM EDT Mon Sep 23 2024", in Unix milliseconds.
fn issued(date: &str) -> Option<i64> {
    let words: Vec<&str> = date.split_whitespace().collect();
    let &[clock, half, zone, _, month, day, year] = words.as_slice() else { return None };
    let clock: i64 = clock.replace(':', "").parse().ok().filter(|c| (0..=1259).contains(c))?;
    let (hour, minute) = (clock / 100 % 12 + if half == "PM" { 12 } else { 0 }, clock % 100);
    // Every clock the Center goes by, from Guam's side of the Pacific to the Cape Verde islands.
    let behind = match zone {
        "GMT" | "UTC" | "Z" => 0,
        "CVT" => 1,
        "ADT" => 3,
        "AST" | "EDT" => 4,
        "EST" | "CDT" => 5,
        "CST" | "MDT" => 6,
        "MST" | "PDT" => 7,
        "PST" | "AKDT" => 8,
        "HST" => 10,
        "SST" => 11,
        "CHST" => -10,
        _ => return None,
    };
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let month = MONTHS.iter().position(|m| *m == month)? as i8 + 1;
    let at = DateTime::new(year.parse().ok()?, month, day.parse().ok()?, hour as i8, minute as i8, 0, 0).ok()?;
    Some(utc_ms(at)? + behind * HOUR_MS)
}

/// The time nearest `about_ms` that a day of the month and an hour such as "23/1200" can mean, in UTC.
fn valid(day_hour: &str, about_ms: i64) -> Option<i64> {
    const LOOK_HOURS: i64 = 24;
    let (day, hour) = day_hour.split_once('/')?;
    let (day, hour) = (day.parse::<i8>().ok()?, hour.parse::<i16>().ok()? / 100);
    let mut hours = (-LOOK_HOURS..=LOOK_HOURS).map(|away| (about_ms.div_euclid(HOUR_MS) + away) * HOUR_MS);
    hours.find(|ms| {
        let time = Timestamp::from_millisecond(*ms).map(|t| t.to_zoned(TimeZone::UTC));
        time.is_ok_and(|t| t.day() == day && t.hour() as i16 == hour)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(time: &str) -> i64 {
        time.parse::<Timestamp>().unwrap().as_millisecond()
    }

    #[test]
    fn the_centers_own_example_of_its_list_reads() {
        let (storms, unread) = list(include_bytes!("../../assets/example-hurricanes/sample.json")).unwrap();
        let named: Vec<_> = storms.iter().map(|s| (s.id.as_str(), s.name.as_str(), s.kind, s.advisory.as_str())).collect();
        assert_eq!(
            named,
            [
                ("al062023", "Gert", Kind::Depression, "11"),
                ("al082023", "Franklin", Kind::Storm, "6"),
                ("al092023", "Nine", Kind::Depression, "3"),
                ("ep092023", "Hilary", Kind::PostTropical, "22"),
            ]
        );
        assert_eq!(unread, 0);
        let franklin = &storms[1];
        assert_eq!((franklin.wind, franklin.pressure, franklin.motion), (45.0 * KNOT, Some(1002.0), Some((335.0, 5.0 * KNOT))));
        assert_eq!((franklin.at, franklin.issued_ms), (Point::from_lat_lon(14.5, -70.2), ms("2023-08-22T03:00:00Z")));
        assert_eq!(franklin.forecast.as_ref().map(|f| f.url.as_str()), Some("https://www.nhc.noaa.gov/gis/forecast/archive/al082023_5day_006.zip"));
        assert_eq!(storms[3].forecast, None, "the last word on Hilary came without one");
        assert!(storms.iter().all(|s| s.past.is_some()));
    }

    #[test]
    fn only_an_empty_list_says_there_are_no_storms() {
        assert_eq!(list(br#"{"activeStorms": []}"#).unwrap(), (vec![], 0));
        for not_one in ["", "{}", "[]", "null", r#"{"activeStorms": null}"#, r#"{"activeStorms": {}}"#, "<html>Page not found</html>", r#"{"activeStorms": ["#]
        {
            assert!(list(not_one.as_bytes()).is_err(), "{not_one}");
        }
    }

    #[test]
    fn a_storm_that_cant_be_read_is_counted_rather_than_dropped() {
        let (storms, unread) = list(br#"{"activeStorms": [{"id": "al012027", "name": "Ana"}, 7, null]}"#).unwrap();
        assert_eq!((storms.len(), unread), (0, 3));
    }

    #[test]
    fn files_are_only_taken_from_the_center() {
        for url in
            ["http://www.nhc.noaa.gov/gis/a.zip", "https://www.nhc.noaa.gov.example.com/gis/a.zip", "file:///etc/passwd", "https://www.nhc.noaa.gov/gis/a.exe"]
        {
            let json = format!(
                r#"{{"activeStorms": [{{"id": "al012027", "name": "Ana", "classification": "TS", "intensity": 40, "latitudeNumeric": 20, "longitudeNumeric": -60,
                "lastUpdate": "2027-08-22T03:00:00.000Z", "forecastTrack": {{"zipFile": "{url}"}}, "bestTrackGIS": {{"zipFile": "{url}"}}}}]}}"#
            );
            let (storms, _) = list(json.as_bytes()).unwrap();
            assert_eq!((&storms[0].forecast, &storms[0].past), (&None, &None), "{url}");
        }
    }

    #[test]
    fn a_forecast_reads_with_its_cone_and_coasts() {
        let milton = forecast(include_bytes!("../../assets/example-hurricanes/al142024-012.zip")).unwrap();
        assert_eq!((milton.title.as_str(), milton.advisory.as_str(), milton.issued_ms), ("Hurricane Milton", "12", ms("2024-10-08T03:00:00Z")));
        let landfall = milton.points[4];
        assert_eq!((landfall.ms, landfall.at, landfall.wind), (ms("2024-10-10T00:00:00Z"), Point::from_lat_lon(27.1, -83.3), 110.0 * KNOT));
        assert_eq!(milton.points.iter().map(|p| p.tropical).collect::<Vec<_>>(), [true, true, true, true, true, true, true, false, false]);
        assert_eq!(milton.points[8].ms, ms("2024-10-13T00:00:00Z"));
        assert_eq!(milton.alerts(), [Coast::HurricaneWarning, Coast::StormWarning, Coast::HurricaneWatch, Coast::StormWatch]);
        assert!(milton.cone.len() > 100 && milton.inside.len() == 3 * (milton.cone.len() - 2), "{} triangles", milton.inside.len() / 3);
    }

    /// Nothing says it outright, and its first point is marked post-tropical.
    #[test]
    fn a_potential_cyclone_keeps_its_whole_title() {
        let nine = forecast(include_bytes!("../../assets/example-hurricanes/al092024-001.zip")).unwrap();
        assert_eq!((nine.title.as_str(), nine.points.len()), ("Potential Tropical Cyclone Nine", 9));
        assert_eq!(nine.alerts(), [Coast::StormWarning, Coast::HurricaneWatch]);
    }

    #[test]
    fn the_last_word_on_a_storm_reads_without_a_track_ahead() {
        let last = forecast(include_bytes!("../../assets/example-hurricanes/ep192026-010.zip")).unwrap();
        assert_eq!((last.title.as_str(), last.points.len(), last.coasts.len()), ("Remnants of Nineteen-E", 1, 0));
    }

    #[test]
    fn a_storm_crossing_180_degrees_keeps_going_the_same_way() {
        let nolo = forecast(include_bytes!("../../assets/example-hurricanes/ep152026-057.zip")).unwrap();
        assert!(nolo.points.windows(2).all(|w| w[1].at.x < w[0].at.x && w[0].at.x - w[1].at.x < 0.05));
        assert!(nolo.cone.iter().zip(nolo.cone.iter().cycle().skip(1)).all(|(a, b)| (a.x - b.x).abs() < 0.02), "the cone's edge never jumps around the world");
        let past = past(include_bytes!("../../assets/example-hurricanes/ep152026-past.zip")).unwrap();
        assert!(past.windows(2).all(|w| (w[0].at.x - w[1].at.x).abs() < 0.05));
        assert_eq!((past.len(), past[0].ms, past[0].wind), (92, ms("2026-09-10T12:00:00Z"), 15.0 * KNOT));
    }

    #[test]
    fn times_read_in_every_zone_the_center_writes() {
        for (date, utc) in [
            ("1100 AM EDT Mon Sep 23 2024", "2024-09-23T15:00:00Z"),
            ("1000 PM CDT Mon Oct 07 2024", "2024-10-08T03:00:00Z"),
            ("1200 PM CVT Sat Jul 01 2023", "2023-07-01T13:00:00Z"),
            ("1200 AM GMT Sun Aug 24 2025", "2025-08-24T00:00:00Z"),
            ("1100 PM HST Thu Dec 31 2026", "2027-01-01T09:00:00Z"),
        ] {
            assert_eq!(issued(date), Some(ms(utc)), "{date}");
        }
        for wrong in ["", "1100 AM XYZ Mon Sep 23 2024", "9900 AM EDT Mon Sep 23 2024", "1100 AM EDT Mon Sep 99 2024", "x AM EDT Mon Sep 23 2024"] {
            assert_eq!(issued(wrong), None, "{wrong}");
        }
    }

    /// An advisory between the main ones has its "12 hour" point nine hours on.
    #[test]
    fn a_points_own_time_is_believed_over_its_hours() {
        let issued = ms("2026-10-09T06:00:00Z");
        assert_eq!(valid("09/1200", issued + 12 * HOUR_MS), Some(ms("2026-10-09T12:00:00Z")));
        assert_eq!(valid("01/0000", ms("2026-09-30T21:00:00Z")), Some(ms("2026-10-01T00:00:00Z")));
        assert_eq!(valid("20/0000", issued), None);
        assert_eq!(valid("rubbish", issued), None);
    }
}
