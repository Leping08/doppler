//! Readings from weather stations, nearly all at airports: the newest METAR report from each.
//!
//! The Aviation Weather Center rewrites one file of them every minute or so. Most stations report
//! once an hour, just before the hour, and more often when the weather changes.

use std::collections::HashMap;
use std::io::Read;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use rune::AppHandle;

use crate::State;
use crate::geo::{Camera, MAX_ZOOM, MIN_ZOOM, PLACES, Point};
use crate::mosaic::Show;
use crate::net::{Client, Result};
use crate::recovery::{Watch, Woke, now_ms, retry_after, wait};

const FILE: &str = "https://aviationweather.gov/data/cache/metars.cache.csv.gz";
const POLL: Duration = Duration::from_secs(5 * 60);
/// The file is a quarter of a megabyte, and forty times that would still be read.
const MOST_BYTES: u64 = 40 << 20;
const MINUTE_MS: i64 = 60_000;
/// An hourly report runs a little late at most, so past this one has been missed.
const OLD_MS: i64 = 75 * MINUTE_MS;
/// Weather can have changed altogether by now.
const GONE_MS: i64 = 120 * MINUTE_MS;
/// Reports are stamped with the time they're due, which can be a few minutes ahead.
const EARLY_MS: i64 = 10 * MINUTE_MS;
/// With no answer for this long, new readings may be waiting.
const OVERDUE_MS: i64 = 15 * MINUTE_MS;

/// How much closer the map gets between one step in how many stations show and the next.
const STEP: f64 = 0.25;

pub const KNOT: f64 = 0.514_444;

/// Speeds are in metres per second, and directions in degrees the wind comes from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Wind {
    Calm,
    From { bearing: f64, speed: f64 },
    /// It varies, or the station didn't say.
    NoDirection { speed: f64 },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Reading {
    pub id: String,
    pub at: Point,
    /// The largest town close by.
    pub near: Option<&'static str>,
    /// When it was taken, in Unix milliseconds.
    pub ms: i64,
    /// In Celsius, like the dew point.
    pub temperature: Option<f64>,
    pub dew_point: Option<f64>,
    pub wind: Option<Wind>,
    pub gust: Option<f64>,
    /// In metres, and whether it could be more.
    pub visibility: Option<(f64, bool)>,
    /// Such as "Light rain, mist", or empty.
    pub weather: String,
    /// Smaller is drawn first.
    rank: (bool, bool, u32),
    /// The plot has room from this zoom in.
    from_zoom: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Age {
    /// Taken after the time on show.
    Later,
    Fresh,
    Old,
    Gone,
}

impl Reading {
    /// How this reading stands at a time: now, or the past time a loop shows.
    pub fn age(&self, at_ms: i64) -> Age {
        match at_ms - self.ms {
            ms if ms < -EARLY_MS => Age::Later,
            ms if ms <= OLD_MS => Age::Fresh,
            ms if ms <= GONE_MS => Age::Old,
            _ => Age::Gone,
        }
    }

    pub fn has_room(&self, camera: Camera) -> bool {
        camera.zoom >= self.from_zoom
    }
}

/// The room each plot has to itself, in points across and down. It's more far out, to leave the
/// radar in view.
fn room(zoom: f64) -> [f64; 2] {
    const FAR: f64 = 13.0;
    const NEAR: f64 = 15.0;
    let more = 1.0 + 0.5 * ((NEAR - zoom) / (NEAR - FAR)).clamp(0.0, 1.0);
    [84.0 * more, 60.0 * more]
}

#[derive(Default)]
pub struct Stations {
    pub readings: Vec<Reading>,
    /// When the file last answered, in Unix milliseconds.
    heard_ms: Option<i64>,
    /// The last try failed.
    failed: bool,
    /// A snapshot's made-up readings stand in for the feed's.
    staged: bool,
    feed: Option<Sender<Show>>,
}

impl Stations {
    /// Shows made-up readings, for a scene.
    pub fn stage(&mut self, csv: &str) {
        let now = now_ms();
        self.readings = parse(csv, now).expect("made-up readings are well formed");
        (self.heard_ms, self.staged) = (Some(now), true);
    }

    /// There are readings, or there won't be soon.
    pub fn settled(&self) -> bool {
        self.heard_ms.is_some() || self.failed
    }

    /// What's wrong with the feed, if anything the user should know.
    pub fn trouble(&self, now_ms: i64) -> Option<(&'static str, bool)> {
        match self.heard_ms {
            None if self.failed => Some(("Weather stations unavailable. Trying again.", true)),
            None => Some(("Loading weather stations", false)),
            Some(_) => self.overdue(now_ms).then_some(("Weather station readings aren\u{2019}t updating", true)),
        }
    }

    fn overdue(&self, now_ms: i64) -> bool {
        self.heard_ms.is_some_and(|at| (now_ms - at).abs() > OVERDUE_MS)
    }

    pub fn tell(&mut self, show: Show) {
        // Silence while no one was asking isn't trouble.
        if matches!(show, Show::On | Show::Again) && self.overdue(now_ms()) {
            (self.heard_ms, self.failed) = (None, false);
        }
        if let Some(feed) = &self.feed {
            feed.send(show).ok();
        }
    }

    fn hear(&mut self, update: Update) {
        if self.staged {
            return;
        }
        self.failed = matches!(update, Update::Offline);
        if !self.failed {
            self.heard_ms = Some(now_ms());
        }
        if let Update::Readings(readings) = update {
            self.readings = readings;
        }
    }
}

impl State {
    pub fn toggle_stations(&mut self) {
        self.layers.stations = !self.layers.stations;
        self.tend_stations();
    }
}

enum Update {
    Readings(Vec<Reading>),
    /// The file hasn't changed.
    Same,
    Offline,
}

pub fn start(app: &AppHandle<State>) {
    let (tx, asks) = mpsc::channel();
    let heard = app.clone();
    let publish = move |update| heard.update(move |s, _| s.stations.hear(update));
    std::thread::Builder::new().name("stations".into()).spawn(move || run(&asks, publish)).expect("spawn the stations thread");
    app.update(move |s, _| {
        s.stations.feed = Some(tx);
        s.tend_stations();
    });
}

fn run(asks: &Receiver<Show>, publish: impl Fn(Update)) {
    let (mut client, mut watch, mut failures) = (Client::new(), Watch::new(), 0);
    let (mut show, mut tag) = (Show::Off, None);
    let mut answered: Option<Instant> = None;
    loop {
        // Turning the layer off and on again doesn't fetch the file any sooner.
        let left = answered.map_or(Duration::ZERO, |at| POLL.saturating_sub(at.elapsed()));
        if show == Show::On && left.is_zero() {
            match fetch(&client, FILE, &mut tag) {
                Ok(update) => {
                    (answered, failures) = (Some(Instant::now()), 0);
                    publish(update);
                }
                Err(error) => {
                    eprintln!("stations: {error}");
                    failures += 1;
                    publish(Update::Offline);
                }
            }
        }
        let pause = match show {
            // Nothing here is as pressing as the warnings.
            Show::On if failures > 0 => retry_after(failures) * 4,
            Show::On if left.is_zero() => POLL,
            Show::On => left,
            _ => POLL,
        };
        match wait(asks, &mut watch, pause) {
            Woke::Asked(ask) => {
                for ask in std::iter::once(ask).chain(asks.try_iter()) {
                    if ask == Show::Again {
                        client = Client::new();
                    }
                    show.hear(ask);
                }
                failures = 0;
            }
            Woke::Slept => (client, failures, answered) = (Client::new(), 0, None),
            Woke::Due => {}
            Woke::Quit => return,
        }
    }
}

/// Fetches the file unless it's still the one tagged, and reads it.
fn fetch(client: &Client, url: &str, tag: &mut Option<String>) -> Result<Update> {
    let Some((bytes, new_tag)) = client.bytes_unless(url, tag.as_deref())? else { return Ok(Update::Same) };
    let mut csv = Vec::new();
    match bytes.starts_with(&[0x1f, 0x8b]) {
        true => flate2::read::GzDecoder::new(&bytes[..]).take(MOST_BYTES).read_to_end(&mut csv)?,
        false => bytes.as_slice().read_to_end(&mut csv)?,
    };
    let readings = parse(&String::from_utf8_lossy(&csv), now_ms())?;
    // Only now: a file that can't be read must be fetched again.
    *tag = new_tag;
    Ok(Update::Readings(readings))
}

// ---- reading the file

/// The newest usable reading from each station on the map, spaced out for drawing.
fn parse(csv: &str, now_ms: i64) -> Result<Vec<Reading>> {
    let mut lines = csv.lines();
    let header = lines.by_ref().map(fields).find(|f| ["station_id", "latitude", "longitude", "observation_time"].iter().all(|name| f.iter().any(|f| f.trim() == *name)));
    let header = header.ok_or("the station file has no header this can read")?;
    let columns: HashMap<&str, usize> = header.iter().enumerate().rev().map(|(i, name)| (name.trim(), i)).collect();

    let (mut newest, mut read) = (HashMap::<String, Reading>::new(), 0);
    for line in lines {
        let row = fields(line);
        // A row cut short may end in half a number.
        if row.len() != header.len() {
            continue;
        }
        let Some(reading) = reading(|name| columns.get(name).map_or("", |&i| row[i].trim())) else { continue };
        read += 1;
        let usable = on_map(reading.at) && !matches!(reading.age(now_ms), Age::Later | Age::Gone);
        if usable && newest.get(&reading.id).is_none_or(|held| held.ms < reading.ms) {
            newest.insert(reading.id.clone(), reading);
        }
    }
    if read == 0 {
        return Err("the station file has no readings this can read".into());
    }
    let mut readings: Vec<Reading> = newest.into_values().collect();
    for r in &mut readings {
        let town = town(r.at);
        r.near = town.map(|t| t.0);
        r.rank = (r.age(now_ms) == Age::Old, r.rank.1, u32::MAX - town.map_or(0, |t| t.1));
    }
    space_out(&mut readings);
    Ok(readings)
}

/// Splits a line of CSV. A quote inside a quoted field is doubled.
fn fields(line: &str) -> Vec<String> {
    let (mut out, mut quoted) = (vec![String::new()], false);
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        let field = out.last_mut().expect("there is always a field");
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => field.extend(chars.next()),
            '"' => quoted = !quoted,
            ',' if !quoted => out.push(String::new()),
            c => field.push(c),
        }
    }
    out
}

/// Reads one row. Values that can't be true are left out, and so is a row with nothing to draw.
fn reading<'a>(field: impl Fn(&str) -> &'a str) -> Option<Reading> {
    let number = |name: &str, least: f64, most: f64| field(name).parse::<f64>().ok().filter(|v| (least..=most).contains(v));
    let id = field("station_id");
    if !(3..=5).contains(&id.len()) || !id.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return None;
    }
    let at = Point::from_lat_lon(number("latitude", -85.0, 85.0)?, number("longitude", -180.0, 180.0)?);
    let ms = field("observation_time").parse::<jiff::Timestamp>().ok()?.as_millisecond();

    let temperature = number("temp_c", -90.0, 60.0);
    // Air can't hold more than its fill. Rounding puts the two a degree out at times.
    let dew_point = number("dewpoint_c", -100.0, 40.0).filter(|d| temperature.is_none_or(|t| *d <= t + 1.5));
    let speed = number("wind_speed_kt", 0.0, 220.0);
    let wind = speed.map(|knots| match number("wind_dir_degrees", 0.0, 360.0) {
        _ if knots == 0.0 => Wind::Calm,
        // The file writes a wind that varies as 0. North is 360.
        Some(bearing) if bearing > 0.0 => Wind::From { bearing, speed: knots * KNOT },
        _ => Wind::NoDirection { speed: knots * KNOT },
    });
    let gust = number("wind_gust_kt", 0.0, 250.0).filter(|g| speed.is_some_and(|s| *g > s)).map(|g| g * KNOT);
    if temperature.is_none() && wind.is_none() {
        return None;
    }
    let seen = field("visibility_statute_mi");
    let visibility = seen.trim_end_matches('+').parse::<f64>().ok().filter(|v| (0.0..=100.0).contains(v)).map(|v| (v * 1609.344, seen.ends_with('+')));
    // Someone checks the reports at the larger airports. The rest are marked as automatic.
    let automatic = field("auto").eq_ignore_ascii_case("true");
    Some(Reading {
        id: id.to_owned(),
        at,
        near: None,
        ms,
        temperature,
        dew_point,
        wind,
        gust,
        visibility,
        weather: weather(field("wx_string")),
        rank: (false, automatic, 0),
        from_zoom: f64::INFINITY,
    })
}

/// The part of the world the map can show.
fn on_map(p: Point) -> bool {
    (-180.0..=-50.0).contains(&p.lon()) && (5.0..=75.0).contains(&p.lat())
}

/// The largest town within a short drive, and how many live there.
fn town(at: Point) -> Option<(&'static str, u32)> {
    let reach = 35_000.0 * at.per_metre();
    PLACES.iter().find(|p| (p.at.x - at.x).hypot(p.at.y - at.y) < reach).map(|p| (p.name, p.population))
}

/// Sorts the stations by rank, then finds the zoom from which each has room: from the furthest out,
/// each step keeps the stations already there and adds as many as fit.
///
/// This depends on nothing the user does, so panning never swaps one station for another, and
/// zooming in only ever adds them.
fn space_out(readings: &mut [Reading]) {
    readings.sort_by(|a, b| a.rank.cmp(&b.rank).then_with(|| a.id.cmp(&b.id)));
    let steps = ((MAX_ZOOM - MIN_ZOOM) / STEP) as usize;
    for zoom in (0..=steps).map(|i| MIN_ZOOM + i as f64 * STEP) {
        let [wide, tall] = room(zoom).map(|points| points / zoom.exp2());
        // Only the stations in the cells around one can be too close to it.
        let cell = |p: Point| [(p.x / wide) as i64, (p.y / tall) as i64];
        let mut placed: HashMap<[i64; 2], Vec<Point>> = HashMap::new();
        for r in readings.iter().filter(|r| r.from_zoom < zoom) {
            placed.entry(cell(r.at)).or_default().push(r.at);
        }
        for r in readings.iter_mut().filter(|r| r.from_zoom > zoom) {
            let [col, row] = cell(r.at);
            let mut around = (-1..=1).flat_map(|dx| (-1..=1).map(move |dy| [col + dx, row + dy])).filter_map(|c| placed.get(&c)).flatten();
            if !around.any(|p| (p.x - r.at.x).abs() < wide && (p.y - r.at.y).abs() < tall) {
                r.from_zoom = zoom;
                placed.entry([col, row]).or_default().push(r.at);
            }
        }
    }
}

// ---- present weather

/// Puts a report's codes for the weather into words.
fn weather(codes: &str) -> String {
    let words: Vec<String> = codes.split_whitespace().map(|code| in_words(code).unwrap_or_else(|| code.to_owned())).collect();
    let words = words.join(", ");
    let mut chars = words.chars();
    chars.next().map_or_else(String::new, |first| first.to_uppercase().chain(chars).collect())
}

/// One group of codes: how strong, what kind, then what's falling or in the air.
fn in_words(code: &str) -> Option<String> {
    if code == "+FC" {
        return Some("tornado or waterspout".to_owned());
    }
    let (strength, rest) = match code.as_bytes().first()? {
        b'-' => ("light ", &code[1..]),
        b'+' => ("heavy ", &code[1..]),
        _ => ("", code),
    };
    let (nearby, rest) = rest.strip_prefix("VC").map_or(("", rest), |rest| (" nearby", rest));
    if rest.is_empty() || rest.len() % 2 != 0 || !rest.is_ascii() {
        return None;
    }
    let (mut before, mut after, mut storm) = ("", "", false);
    let mut things: Vec<&str> = Vec::new();
    for pair in rest.as_bytes().chunks(2) {
        match pair {
            b"TS" => storm = true,
            b"SH" => after = " showers",
            b"FZ" => before = "freezing ",
            b"BL" => before = "blowing ",
            b"DR" => before = "drifting ",
            b"MI" => before = "shallow ",
            b"BC" => before = "patches of ",
            b"PR" => before = "partial ",
            _ => things.push(match pair {
                b"RA" => "rain",
                b"SN" => "snow",
                b"DZ" => "drizzle",
                b"PL" => "ice pellets",
                b"GR" => "hail",
                b"GS" => "small hail",
                b"SG" => "snow grains",
                b"IC" => "ice crystals",
                b"UP" => "unknown precipitation",
                b"BR" => "mist",
                b"FG" => "fog",
                b"HZ" => "haze",
                b"FU" => "smoke",
                b"DU" => "dust",
                b"SA" => "sand",
                b"VA" => "volcanic ash",
                b"PY" => "spray",
                b"SQ" => "squalls",
                b"PO" => "dust whirls",
                b"FC" => "funnel cloud",
                b"SS" => "sandstorm",
                b"DS" => "dust storm",
                _ => return None,
            }),
        }
    }
    let things = things.join(" and ");
    Some(match (storm, things.is_empty()) {
        (true, true) => format!("{strength}thunderstorm{nearby}"),
        (true, false) => format!("thunderstorm with {strength}{before}{things}{nearby}"),
        (false, true) if after.is_empty() => return None,
        (false, true) => format!("{strength}showers{nearby}"),
        (false, false) => format!("{strength}{before}{things}{after}{nearby}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    /// Nine rows of the real file from 15:00 UTC on 26 December 2026.
    const SAMPLE: &str = include_str!("../assets/example-metars.csv");

    fn ms(time: &str) -> i64 {
        time.parse::<jiff::Timestamp>().unwrap().as_millisecond()
    }

    fn at_three() -> i64 {
        ms("2026-12-26T15:01:00Z")
    }

    fn find<'a>(readings: &'a [Reading], id: &str) -> &'a Reading {
        readings.iter().find(|r| r.id == id).unwrap_or_else(|| panic!("no {id}"))
    }

    const HEADER: &str = "station_id,observation_time,latitude,longitude,temp_c,dewpoint_c,wind_dir_degrees,wind_speed_kt,wind_gust_kt,auto";

    fn made_up(rows: &[&str]) -> Vec<Reading> {
        parse(&format!("{HEADER}\n{}", rows.join("\n")), at_three()).unwrap()
    }

    #[test]
    fn the_real_file_reads() {
        let readings = parse(SAMPLE, at_three()).unwrap();
        let mut ids: Vec<&str> = readings.iter().map(|r| r.id.as_str()).collect();
        ids.sort();
        assert_eq!(ids, ["CWRA", "K0J4", "KCVO", "KMWN", "KOKC", "KPAO", "PHNL"], "one has no position, and one is in Brazil");

        let okc = find(&readings, "KOKC");
        assert_eq!((okc.temperature, okc.dew_point, okc.gust), (Some(6.1), Some(-5.6), None));
        assert_eq!(okc.wind, Some(Wind::From { bearing: 180.0, speed: 11.0 * KNOT }));
        assert_eq!((okc.ms, okc.near), (ms("2026-12-26T14:52:00Z"), Some("Oklahoma City")));
        assert_eq!(okc.visibility, Some((16093.44, true)));

        let washington = find(&readings, "KMWN");
        assert_eq!((washington.gust, washington.weather.as_str()), (Some(68.0 * KNOT), "Freezing fog"));
        assert_eq!(find(&readings, "K0J4").wind, Some(Wind::Calm));
        assert_eq!(find(&readings, "KCVO").dew_point, None);
        assert_eq!(find(&readings, "PHNL").wind, Some(Wind::NoDirection { speed: 5.0 * KNOT }), "its report says VRB05KT");
        assert_eq!(find(&readings, "CWRA").wind, Some(Wind::NoDirection { speed: 25.0 * KNOT }), "its report says 00025KT");
    }

    #[test]
    fn columns_are_found_by_name_after_any_preamble() {
        let csv = "No errors\nNo warnings\n2 results\n\nlongitude,remarks,latitude,new_column,station_id,temp_c,observation_time\r\n\
                   -97.6,\"wet, \"\"very\"\" wet\",35.4,x,KOKC,6.1,2026-12-26T14:52:00Z\r\n";
        let readings = parse(csv, at_three()).unwrap();
        assert_eq!((readings.len(), readings[0].temperature, readings[0].wind), (1, Some(6.1), None));
        assert!((readings[0].at.lat() - 35.4).abs() < 1e-6);
    }

    #[test]
    fn a_file_that_makes_no_sense_is_an_error_rather_than_no_stations() {
        for csv in ["", "<html>Down for maintenance</html>", HEADER, &format!("{HEADER}\nKOKC,yesterday,35.4,-97.6,6,1,180,11,,")] {
            assert!(parse(csv, at_three()).is_err(), "{csv:?}");
        }
        assert!(parse(&format!("{HEADER}\nSBSP,2026-12-26T15:00:00Z,-23.6,-46.6,34,19,310,14,,"), at_three()).unwrap().is_empty());
    }

    #[test]
    fn values_that_cannot_be_true_are_left_out() {
        let r = made_up(&[
            "KAAA,2026-12-26T14:52:00Z,35,-97,612,5,180,11,9,",
            "KBBB,2026-12-26T14:52:00Z,36,-97,10,25,720,NaN,40,",
            "KCCC,2026-12-26T14:52:00Z,37,-97,10,11,360,999,,",
            "KDDD,2026-12-26T14:52:00Z,38,-97,,,,,,",
            "KEEE,2026-12-26T14:52:00Z,95,-97,10,5,180,11,,",
            "<b>,2026-12-26T14:52:00Z,38,-97,10,5,180,11,,",
            "KFFF,2026-12-26T14:52:00Z,38,-97,10,5,180,1",
        ]);
        assert_eq!(r.len(), 3, "{r:?}");
        assert_eq!((find(&r, "KAAA").temperature, find(&r, "KAAA").gust), (None, None), "a gust is more than the wind");
        assert_eq!((find(&r, "KBBB").dew_point, find(&r, "KBBB").wind), (None, None));
        assert_eq!((find(&r, "KCCC").dew_point, find(&r, "KCCC").wind), (Some(11.0), None));
    }

    #[test]
    fn a_station_listed_twice_keeps_its_newest_reading_that_can_be_true() {
        let r = made_up(&[
            "KOKC,2026-12-26T14:52:00Z,35,-97,2,1,180,11,,",
            "KOKC,2026-12-26T13:52:00Z,35,-97,1,1,180,11,,",
            "KOKC,2026-12-27T14:52:00Z,35,-97,3,1,180,11,,",
            "KTUL,2026-12-26T12:52:00Z,36,-96,3,1,180,11,,",
        ]);
        assert_eq!(r.iter().map(|r| (r.id.as_str(), r.temperature)).collect::<Vec<_>>(), [("KOKC", Some(2.0))], "one was too old");
    }

    #[test]
    fn readings_dim_then_go_and_never_show_before_they_were_taken() {
        let r = &made_up(&["KOKC,2026-12-26T14:52:00Z,35,-97,2,1,180,11,,"])[0];
        let after = |minutes: i64| r.age(r.ms + minutes * MINUTE_MS);
        assert_eq!([-60, -11, -10, 0, 75, 76, 120, 121].map(after), [Age::Later, Age::Later, Age::Fresh, Age::Fresh, Age::Fresh, Age::Old, Age::Old, Age::Gone]);
    }

    /// Stations scattered over the country, always the same way.
    fn scattered(count: usize) -> Vec<Reading> {
        let rows: Vec<String> = (0..count)
            .map(|i| {
                let (lat, lon) = (26.0 + (i * 7919 % 2200) as f64 / 100.0, -122.0 + (i * 6151 % 5200) as f64 / 100.0);
                format!("K{i:03},2026-12-26T14:52:00Z,{lat},{lon},10,5,180,11,,{}", if i % 4 == 0 { "" } else { "TRUE" })
            })
            .collect();
        made_up(&rows.iter().map(String::as_str).collect::<Vec<_>>())
    }

    #[test]
    fn plots_never_crowd_or_leave_gaps_and_zooming_in_only_adds_them() {
        let readings = scattered(600);
        let mut before = 0;
        for step in 0..30 {
            let camera = Camera { center: readings[0].at, zoom: MIN_ZOOM + step as f64 * STEP };
            let shown: Vec<&Reading> = readings.iter().filter(|r| r.has_room(camera)).collect();
            assert!(shown.len() >= before, "{} at {}", shown.len(), camera.zoom);
            before = shown.len();
            // At a step, whatever is left out has no room.
            let clear = |a: &Reading, b: &Reading, [wide, tall]: [f64; 2]| {
                let apart = [a.at.x - b.at.x, a.at.y - b.at.y].map(|d| d.abs() * camera.scale());
                (apart[0] - wide).max(apart[1] - tall)
            };
            for r in readings.iter().filter(|r| !r.has_room(camera)) {
                let nearest = shown.iter().map(|s| clear(r, s, room(camera.zoom))).fold(f64::INFINITY, f64::min);
                assert!(nearest < 0.01, "{} is left out at {} with {nearest} to spare", r.id, camera.zoom);
            }
            for (i, a) in shown.iter().enumerate() {
                for b in &shown[..i] {
                    assert!(clear(a, b, [84.0, 60.0]) > -0.01, "{} and {} at {}", a.id, b.id, camera.zoom);
                }
            }
        }
        assert!(before > 500, "nearly all show close up: {before}");
    }

    #[test]
    fn larger_airports_and_fresher_readings_come_first() {
        let first = |rows: &[&str]| made_up(rows)[0].id.clone();
        let staffed = "KZZZ,2026-12-26T14:52:00Z,35.39,-97.60,2,1,180,11,,";
        let automatic = "KAAA,2026-12-26T14:52:00Z,35.41,-97.61,2,1,180,11,,TRUE";
        let old = "KBBB,2026-12-26T13:30:00Z,35.41,-97.61,2,1,180,11,,";
        let remote = "KCCC,2026-12-26T14:52:00Z,41.9,-117.6,2,1,180,11,,";
        assert_eq!(first(&[automatic, staffed, old, remote]), "KZZZ");
        assert_eq!(first(&[old, automatic]), "KAAA");
    }

    #[test]
    fn weather_codes_read_as_words() {
        for (codes, words) in [
            ("", ""),
            ("-RA BR", "Light rain, mist"),
            ("+TSRA", "Thunderstorm with heavy rain"),
            ("VCTS", "Thunderstorm nearby"),
            ("VCSH", "Showers nearby"),
            ("-SHSN", "Light snow showers"),
            ("FZFG", "Freezing fog"),
            ("RASN", "Rain and snow"),
            ("+FC", "Tornado or waterspout"),
            ("DRS XXYY", "DRS, XXYY"),
        ] {
            assert_eq!(weather(codes), words);
        }
    }

    /// Answers one request on this machine, and says what was asked.
    fn answer(reply: Vec<u8>) -> (String, std::thread::JoinHandle<String>) {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/", server.local_addr().unwrap());
        let asked = std::thread::spawn(move || {
            let (mut stream, _) = server.accept().unwrap();
            let (mut asked, mut buffer) = (Vec::new(), [0; 1024]);
            while !asked.ends_with(b"\r\n\r\n") {
                let read = stream.read(&mut buffer).unwrap();
                asked.extend(&buffer[..read]);
            }
            stream.write_all(&reply).unwrap();
            String::from_utf8(asked).unwrap().to_lowercase()
        });
        (url, asked)
    }

    #[test]
    fn a_file_that_has_not_changed_is_not_sent_again() {
        let row = format!("{HEADER}\nKOKC,{},35.4,-97.6,6,1,180,11,,", jiff::Timestamp::now());
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gz.write_all(row.as_bytes()).unwrap();
        let body = gz.finish().unwrap();
        let mut reply = format!("HTTP/1.1 200 OK\r\nETag: \"abc\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).into_bytes();
        reply.extend(body);
        let (client, mut tag) = (Client::new(), None);

        let (url, asked) = answer(reply);
        assert!(matches!(fetch(&client, &url, &mut tag), Ok(Update::Readings(r)) if r.len() == 1));
        assert!(!asked.join().unwrap().contains("if-none-match"));

        let (url, asked) = answer(b"HTTP/1.1 304 Not Modified\r\nETag: \"abc\"\r\nConnection: close\r\n\r\n".to_vec());
        assert!(matches!(fetch(&client, &url, &mut tag), Ok(Update::Same)));
        assert!(asked.join().unwrap().contains("if-none-match: \"abc\""));

        let (url, _) = answer(b"HTTP/1.1 200 OK\r\nETag: \"new\"\r\nContent-Length: 4\r\nConnection: close\r\n\r\nOops".to_vec());
        assert!(fetch(&client, &url, &mut tag).is_err());
        assert_eq!(tag.as_deref(), Some("\"abc\""), "the bad file is asked for again");
    }

    #[test]
    fn a_feed_that_fails_or_goes_quiet_says_so() {
        let mut s = Stations::default();
        assert_eq!(s.trouble(now_ms()), Some(("Loading weather stations", false)));
        s.hear(Update::Offline);
        assert_eq!(s.trouble(now_ms()), Some(("Weather stations unavailable. Trying again.", true)));
        s.hear(Update::Same);
        assert_eq!(s.trouble(now_ms()), None);
        s.hear(Update::Offline);
        assert_eq!(s.trouble(now_ms()), None, "one failure costs nothing");
        assert!(s.trouble(now_ms() + 16 * MINUTE_MS).is_some());
        s.heard_ms = Some(now_ms() - 60 * MINUTE_MS);
        s.tell(Show::On);
        assert_eq!(s.trouble(now_ms()), Some(("Loading weather stations", false)), "it has only just been asked again");
    }

    #[test]
    fn the_feed_runs_only_while_the_layer_is_on_and_the_window_in_sight() {
        let mut s = State::new();
        let (tx, asks) = mpsc::channel();
        s.stations.feed = Some(tx);
        s.layers.stations = false;
        s.toggle_stations();
        assert_eq!(asks.try_recv(), Ok(Show::On));
        s.keep_up(false);
        s.count_hidden(now_ms() + 6 * MINUTE_MS);
        assert_eq!(asks.try_recv(), Ok(Show::Paused));
        s.keep_up(true);
        assert_eq!(asks.try_recv(), Ok(Show::On));
        s.toggle_stations();
        assert_eq!(asks.try_recv(), Ok(Show::Off));
        assert!(asks.try_recv().is_err());
    }
}
