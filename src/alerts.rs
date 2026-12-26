//! Active National Weather Service tornado, severe thunderstorm and flash flood warnings, and tornado
//! and severe thunderstorm watches.

use std::sync::Arc;
use std::sync::mpsc::{self, Sender};
use std::time::Duration;

use jiff::Timestamp;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer};
use serde_json::Value;

use crate::geo::{self, Camera, Point};
use crate::net::Result;
use crate::places::Place;
use crate::recovery::{Connection, Woke, now_ms};
use crate::track::Track;
use crate::{Link, State, panel, ui};

const POLL: Duration = Duration::from_secs(20);
/// A request gives up after 20 seconds and the next follows 20 later, so slow answers can be 60 apart.
const OVERDUE_MS: i64 = 70_000;

/// Most urgent first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Tornado,
    Severe,
    FlashFlood,
    TornadoWatch,
    SevereWatch,
}

impl Kind {
    const EVENTS: [(&str, Kind); 5] = [
        ("Tornado Warning", Kind::Tornado),
        ("Severe Thunderstorm Warning", Kind::Severe),
        ("Flash Flood Warning", Kind::FlashFlood),
        ("Tornado Watch", Kind::TornadoWatch),
        ("Severe Thunderstorm Watch", Kind::SevereWatch),
    ];

    fn of(event: &str) -> Option<Self> {
        Self::EVENTS.iter().find(|e| e.0 == event).map(|e| e.1)
    }

    /// Its name mid-sentence, such as "tornado watch".
    pub fn name(self) -> String {
        Self::EVENTS.iter().find(|e| e.1 == self).map_or_else(String::new, |e| e.0.to_lowercase())
    }

    /// Conditions are right for it over a wide area, rather than it happening or about to.
    pub fn is_watch(self) -> bool {
        matches!(self, Kind::TornadoWatch | Kind::SevereWatch)
    }

    /// sRGB, 0..=255. The service's own yellow for tornado watches and dark red for flash floods are
    /// lost beside the other warnings and the echoes, so those two differ.
    pub fn color(self) -> [u8; 3] {
        match self {
            Kind::Tornado => [255, 69, 84],
            Kind::Severe => [255, 196, 66],
            Kind::FlashFlood => [84, 224, 92],
            Kind::TornadoWatch => [168, 120, 255],
            Kind::SevereWatch => [226, 116, 156],
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Warning {
    /// Stays the same as the office updates the warning.
    pub key: String,
    pub kind: Kind,
    pub event: String,
    pub areas: String,
    pub office: String,
    pub expires: Timestamp,
    /// Hazard details worth reading first, such as "60 mph wind".
    pub tags: Vec<String>,
    /// The storm's motion in metres per second toward the east and north.
    pub motion: Option<[f32; 2]>,
    /// Where the storm was seen and is heading, when the office says.
    pub track: Option<Track>,
    pub body: String,
    /// Empty for most watches, which name `zones` instead.
    pub rings: Vec<Vec<Point>>,
    /// The counties, or the forecast zones over water, it's in force for, such as `OKC109`.
    pub zones: Vec<String>,
}

impl Warning {
    /// The corners of the box around its shape, if it has one.
    pub fn bounds(&self) -> Option<(Point, Point)> {
        self.rings.iter().flatten().fold(None, |found, p| {
            let (lo, hi) = found.unwrap_or((*p, *p));
            Some((Point { x: lo.x.min(p.x), y: lo.y.min(p.y) }, Point { x: hi.x.max(p.x), y: hi.y.max(p.y) }))
        })
    }

    pub fn center(&self) -> Option<Point> {
        self.bounds().map(|(min, max)| Point { x: (min.x + max.x) / 2.0, y: (min.y + max.y) / 2.0 })
    }

    /// A watch's national number, which every office it reaches repeats.
    pub fn number(&self) -> Option<u32> {
        watch_number(&self.key)
    }

    /// The key shared by every part of a watch. Which parts have keys of their own changes as some
    /// of them end.
    pub fn whole(&self) -> &str {
        whole(&self.key)
    }

    /// What to call it, such as "Tornado Watch 740".
    pub fn title(&self) -> String {
        self.number().map_or_else(|| self.event.clone(), |n| format!("{} {n}", self.event))
    }

    pub fn contains(&self, p: Point) -> bool {
        self.rings.iter().any(|ring| {
            let mut inside = false;
            for (a, b) in ring.iter().zip(ring.iter().cycle().skip(1)) {
                if (a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x {
                    inside = !inside;
                }
            }
            inside
        })
    }

    /// The alert is in force at a saved place. Its shape decides, since a county is far bigger than
    /// the part of it warned; one without a shape goes by zones, once the place's are known.
    pub fn covers(&self, place: &Place) -> bool {
        if self.rings.is_empty() { self.zones.iter().any(|z| place.zones.contains(z)) } else { self.contains(place.at()) }
    }

    /// Whether it covers a place can't be told until the place's zones have been looked up.
    pub fn may_cover(&self, place: &Place) -> bool {
        self.rings.is_empty() && place.zones.is_empty() && !place.outside
    }
}

fn watch_number(key: &str) -> Option<u32> {
    let mut fields = key.split('.').skip(1);
    let watch = matches!(fields.next(), Some("TO" | "SV")) && fields.next() == Some("A");
    fields.next().filter(|_| watch)?.parse().ok()
}

/// The key of the whole watch that `key` is a part of, or `key` itself.
pub fn whole(key: &str) -> &str {
    let end = key.match_indices('.').nth(3).filter(|_| watch_number(key).is_some());
    end.map_or(key, |(at, _)| &key[..at])
}

/// Polls for warnings, publishing each new list with when it was asked for, in Unix milliseconds;
/// `None` when the service can't be reached. Send to have it poll at once. Nothing pauses it.
pub fn start(publish: impl Fn(i64, Option<List>) + Send + 'static) -> Sender<()> {
    let events: Vec<String> = Kind::EVENTS.iter().map(|e| e.0.replace(' ', "%20")).collect();
    let url = format!("https://api.weather.gov/alerts/active?status=actual&event={}", events.join(","));
    let (tx, asks) = mpsc::channel();
    // Held by the thread too, so that it polls on whatever becomes of the other end.
    let held = tx.clone();
    let poll = move || {
        let _held = held;
        let mut connection = Connection::new();
        loop {
            let asked_ms = now_ms();
            let answer = connection.client.text(&url);
            let (list, pause) = hear(answer, &mut connection);
            publish(asked_ms, list);
            if connection.wait(&asks, pause) != Woke::Due {
                asks.try_iter().for_each(drop);
                connection.reconnect();
            }
        }
    };
    std::thread::Builder::new().name("warning-feed".into()).spawn(poll).expect("spawn the warning thread");
    tx
}

/// The list in an answer, or `None` when there is none to go by, and how long to wait before the next try.
fn hear(answer: Result<String>, connection: &mut Connection) -> (Option<List>, Duration) {
    match answer.and_then(|json| read(&json)) {
        Ok(list) => {
            connection.worked();
            (Some(list), POLL)
        }
        Err(error) => {
            eprintln!("warnings: {error}");
            (None, connection.failed().min(POLL))
        }
    }
}

#[derive(Deserialize)]
struct Collection {
    features: Vec<Value>,
}

#[derive(Deserialize)]
struct Feature {
    #[serde(default, deserialize_with = "lenient")]
    geometry: Option<Geometry>,
    properties: Properties,
}

/// Leaves a part that isn't as expected empty, rather than losing the alert it belongs to.
fn lenient<'de, D: Deserializer<'de>, T: DeserializeOwned + Default>(from: D) -> std::result::Result<T, D::Error> {
    Ok(serde_json::from_value(Value::deserialize(from)?).unwrap_or_default())
}

#[derive(Deserialize)]
#[serde(tag = "type", content = "coordinates")]
enum Geometry {
    Polygon(Vec<Vec<[f64; 2]>>),
    MultiPolygon(Vec<Vec<Vec<[f64; 2]>>>),
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Properties {
    id: String,
    #[serde(default, deserialize_with = "lenient")]
    area_desc: String,
    event: String,
    sender_name: Option<String>,
    expires: Timestamp,
    ends: Option<Timestamp>,
    description: Option<String>,
    instruction: Option<String>,
    message_type: Option<String>,
    /// Links ending in each zone's code.
    #[serde(default, deserialize_with = "lenient")]
    affected_zones: Vec<String>,
    #[serde(default, deserialize_with = "lenient")]
    geocode: Geocode,
    #[serde(default, deserialize_with = "lenient")]
    parameters: Parameters,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Geocode {
    #[serde(rename = "UGC")]
    ugc: Vec<String>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Parameters {
    event_motion_description: Vec<String>,
    max_hail_size: Vec<String>,
    max_wind_gust: Vec<String>,
    tornado_detection: Vec<String>,
    tornado_damage_threat: Vec<String>,
    thunderstorm_damage_threat: Vec<String>,
    flash_flood_damage_threat: Vec<String>,
    flash_flood_detection: Vec<String>,
    #[serde(rename = "VTEC")]
    vtec: Vec<String>,
}

/// The alerts in force, most urgent first.
#[derive(Debug)]
pub struct List {
    pub warnings: Vec<Warning>,
    /// Some alerts couldn't be read, so finding none somewhere is not an all-clear.
    pub incomplete: bool,
}

/// The alerts as they were last heard, and how far they can be trusted.
#[derive(Default)]
pub struct Warnings {
    pub list: Arc<Vec<Warning>>,
    pub link: Link,
    /// Some of the alerts in the last list couldn't be read.
    pub incomplete: bool,
    /// When the last list was asked for, in Unix milliseconds.
    pub heard_ms: Option<i64>,
    /// Has the feed ask again.
    pub feed: Option<Sender<()>>,
}

impl Warnings {
    /// Takes the answer to what was asked at `asked_ms`. The last list stays while a new one can't be had.
    pub fn hear(&mut self, asked_ms: i64, answer: Option<List>) {
        let Some(List { warnings, incomplete }) = answer else {
            self.link = Link::Offline;
            return;
        };
        (self.link, self.incomplete, self.heard_ms) = (Link::Live, incomplete, Some(asked_ms));
        if warnings != *self.list {
            self.list = Arc::new(warnings);
        }
    }

    /// Stops calling them live once they're overdue, whatever has become of their feed.
    pub fn doubt(&mut self, now_ms: i64) {
        if self.link == Link::Live && self.heard_ms.is_some_and(|at| is_overdue(at, now_ms)) {
            self.link = Link::Offline;
        }
    }

    pub fn ask_again(&self) {
        if let Some(feed) = &self.feed {
            feed.send(()).ok();
        }
    }
}

impl State {
    pub fn selected_warning(&self) -> Option<&Warning> {
        self.warnings.list.iter().find(|w| Some(&w.key) == self.selected.as_ref())
    }

    pub fn select(&mut self, key: &str) {
        let Some(warning) = self.warnings.list.iter().find(|w| w.key == key) else { return };
        let shape = warning.bounds().zip(warning.center());
        (self.selected, self.cells.selected) = (Some(key.into()), None);
        self.list_open = true;
        // Without a shape there's nowhere to go: its details open where the map is.
        let Some(((min, max), center)) = shape else { return };
        let radius = ((max.x - min.x).max(max.y - min.y) / center.per_metre()).max(70_000.0);
        // Watch it from a radar that sees it well.
        if geo::distance_bearing(self.site.at, center).0 > self.site.reach_m().min(150_000.0) {
            self.follow(geo::nearest_site(center));
        }
        let mut to = Camera::around(center, radius, self.size);
        // Centre it in the part of the map the list leaves clear. Halves make room for the list.
        if !self.is_split() {
            to.pan(-ui::PANEL_W / 2.0, 0.0);
        }
        self.fly(to);
    }

    /// Shows or hides the watches that cover none of the user's places, closing any that's open.
    pub fn show_elsewhere(&mut self, open: bool) {
        self.elsewhere_open = open;
        let watched = self.watched();
        if !open && panel::sections(&self.warnings.list, &watched).watches.iter().any(|w| Some(&w.key) == self.selected.as_ref()) {
            self.selected = None;
        }
    }

    /// Takes the alerts asked for at `asked_ms`, or that they couldn't be had. An answer that sat through a
    /// sleep is dropped: it's old, and the feed asks again on waking.
    pub fn hear_alerts(&mut self, asked_ms: i64, answer: Option<List>) {
        if is_overdue(asked_ms, now_ms()) {
            return;
        }
        self.warnings.hear(asked_ms, answer);
        if self.selected_warning().is_none() {
            self.selected = None;
        }
        self.alert_places();
        self.open_clicked();
        // The user can turn alerts on or off in System Settings at any time.
        self.check_alerts();
        // The window's clock may stop while it's hidden, but these keep coming.
        self.find_zones();
        self.count_hidden(now_ms());
    }

    /// Takes a list that was asked for just now, with nothing missing.
    pub fn hear_warnings(&mut self, warnings: Option<Vec<Warning>>) {
        self.hear_alerts(now_ms(), warnings.map(|warnings| List { warnings, incomplete: false }));
    }
}

/// Whether what was asked for then is too old to go by.
fn is_overdue(asked_ms: i64, now_ms: i64) -> bool {
    (now_ms - asked_ms).abs() > OVERDUE_MS
}

/// Reads the service's GeoJSON.
pub fn read(json: &str) -> Result<List> {
    let collection: Collection = serde_json::from_str(json)?;
    let mut warnings: Vec<Warning> = Vec::new();
    let (mut unreadable, mut incomplete) = (None, false);
    for feature in collection.features {
        match serde_json::from_value(feature) {
            Ok(feature) => warnings.extend(warning(feature)),
            Err(error) => unreadable = Some(error),
        }
    }
    if let Some(error) = unreadable {
        // With nothing else to show, an alert that can't be read must not pass for an all-clear.
        if warnings.is_empty() {
            return Err(error.into());
        }
        eprintln!("warnings: skipped one: {error}");
        incomplete = true;
    }
    let mut warnings = join_parts(warnings);
    warnings.sort_by(|a, b| (a.kind, a.expires, &a.key).cmp(&(b.kind, b.expires, &b.key)));
    Ok(List { warnings, incomplete })
}

/// The alerts that can be read.
pub fn parse(json: &str) -> Result<Vec<Warning>> {
    Ok(read(json)?.warnings)
}

/// An office sends the land and water parts of one watch as separate alerts under the same key.
/// Joins them, unless they end at different times: then the later-ending part gets a key of its own.
fn join_parts(mut warnings: Vec<Warning>) -> Vec<Warning> {
    // Counties are more use than waters to whoever reads the start of the list.
    let water = |w: &Warning| w.zones.first().is_some_and(|z| z.get(2..3) == Some("Z"));
    warnings.sort_by(|a, b| (&a.key, a.expires, water(a), &a.zones).cmp(&(&b.key, b.expires, water(b), &b.zones)));
    let mut joined: Vec<Warning> = Vec::new();
    let mut key = String::new();
    for mut part in warnings {
        let again = part.rings.is_empty() && part.key == key;
        key.clone_from(&part.key);
        match joined.last_mut().filter(|last| again && last.rings.is_empty()) {
            Some(last) if last.expires == part.expires => {
                last.areas = format!("{}; {}", last.areas, part.areas);
                last.zones.append(&mut part.zones);
                if !last.body.contains(&part.body) {
                    last.body = format!("{}\n\n{}", last.body, part.body);
                }
            }
            Some(_) => {
                part.key = format!("{key}.{}", part.expires.as_second());
                joined.push(part);
            }
            None => joined.push(part),
        }
    }
    joined
}

fn warning(feature: Feature) -> Option<Warning> {
    let p = feature.properties;
    let kind = Kind::of(&p.event)?;
    let vtec = &p.parameters.vtec;
    // Word that an alert has ended is itself sent as an alert, and outlasts it.
    if p.message_type.as_deref() == Some("Cancel") || (!vtec.is_empty() && vtec.iter().all(|v| is_over(v))) {
        return None;
    }
    let mut zones: Vec<String> = p.affected_zones.iter().filter_map(|z| Some(z.rsplit('/').next()?.to_owned())).chain(p.geocode.ugc).collect();
    zones.sort();
    zones.dedup();
    let moving = p.parameters.event_motion_description.first();
    let motion = moving.and_then(|m| motion(m));
    let mut warning = Warning {
        // One alert can both end an old event and start another.
        key: vtec.iter().find(|v| !is_over(v)).and_then(|v| event_key(v)).unwrap_or(p.id),
        kind,
        areas: p.area_desc,
        office: p.sender_name.unwrap_or_default(),
        expires: p.ends.unwrap_or(p.expires),
        tags: tags(&p.parameters),
        motion,
        track: moving.zip(motion).and_then(|(m, motion)| Track::parse(m, motion)),
        event: p.event,
        body: [p.description, p.instruction].into_iter().flatten().map(|t| unwrap_lines(&t)).collect::<Vec<_>>().join("\n\n"),
        rings: feature.geometry.map_or_else(Vec::new, rings),
        zones,
    };
    let center = warning.center();
    warning.track = warning.track.filter(|t| center.is_some_and(|c| t.fits(c, warning.expires)));
    Some(warning)
}

/// The outline of each part, left open where it meets its own start.
fn rings(geometry: Geometry) -> Vec<Vec<Point>> {
    let polygons = match geometry {
        Geometry::Polygon(rings) => vec![rings],
        Geometry::MultiPolygon(polygons) => polygons,
    };
    let ring = |outline: Vec<[f64; 2]>| {
        let mut ring: Vec<Point> = outline.into_iter().map(|[lon, lat]| Point::from_lat_lon(lat, lon)).collect();
        ring.dedup();
        if ring.len() > 1 && ring.first() == ring.last() {
            ring.pop();
        }
        ring
    };
    polygons.into_iter().filter_map(|p| p.into_iter().next()).map(ring).filter(|ring| ring.len() > 2).collect()
}

/// Whether a VTEC line says its event has ended.
fn is_over(vtec: &str) -> bool {
    matches!(vtec.split('.').nth(1), Some("CAN" | "EXP" | "UPG"))
}

/// Reads `…storm...233DEG...32KT...36.69,-87.4`, which names the direction the storm comes from.
fn motion(text: &str) -> Option<[f32; 2]> {
    // Faster than any storm, so a slip of the keys.
    const FASTEST_KT: f32 = 150.0;
    let part = |unit: &str, most: f32| text.split("...").find_map(|p| p.strip_suffix(unit)?.parse().ok()).filter(|n| (0.0..=most).contains(n));
    let (from, speed) = (part("DEG", 360.0)?.to_radians(), part("KT", FASTEST_KT)? / 1.943_844);
    Some([-speed * from.sin(), -speed * from.cos()])
}

/// The office, phenomenon, significance and number from a VTEC line, such as `KPAH.TO.W.0108`:
/// the part that stays put across updates.
fn event_key(vtec: &str) -> Option<String> {
    let fields: Vec<&str> = vtec.trim_matches('/').split('.').collect();
    (fields.len() >= 7).then(|| fields[2..6].join("."))
}

fn tags(p: &Parameters) -> Vec<String> {
    let first = |values: &[String]| values.first().map(|v| v.trim().to_lowercase()).filter(|v| !v.is_empty());
    let number = |text: &str| text.trim_start_matches(|c: char| !c.is_ascii_digit() && c != '.').split_whitespace().next()?.parse::<f32>().ok().filter(|n| *n > 0.0);
    let mut out = Vec::new();
    for threat in [&p.tornado_damage_threat, &p.thunderstorm_damage_threat, &p.flash_flood_damage_threat] {
        out.extend(first(threat).map(|t| format!("{} threat", capitalize(&t))));
    }
    if let Some(tornado) = first(&p.tornado_detection) {
        out.push(if tornado == "possible" { "Tornado possible".into() } else { format!("Tornado: {tornado}") });
    }
    out.extend(first(&p.flash_flood_detection).map(|source| format!("Flooding: {source}")));
    out.extend(first(&p.max_wind_gust).and_then(|w| number(&w)).map(|n| format!("{n:.0} mph wind")));
    out.extend(first(&p.max_hail_size).and_then(|h| number(&h)).map(|n| format!("{n}\u{2033} hail")));
    out
}

fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |c| c.to_uppercase().chain(chars).collect())
}

/// The columns of a line: watches list their counties in a table.
fn cells(line: &str) -> impl Iterator<Item = &str> {
    line.split("   ").map(str::trim).filter(|cell| !cell.is_empty())
}

/// The service hard-wraps text at about 70 columns. Joins those lines, keeping paragraphs, and
/// drops the product code some offices lead with, such as `TORPAH`.
fn unwrap_lines(text: &str) -> String {
    let code = |p: &str| p.len() == 6 && p.bytes().all(|b| b.is_ascii_uppercase());
    let paragraphs = text.split("\n\n").map(|p| match p.lines().any(|line| cells(line).nth(1).is_some()) {
        true => p.lines().flat_map(cells).collect::<Vec<_>>().join(", "),
        false => p.split_whitespace().collect::<Vec<_>>().join(" "),
    });
    paragraphs.filter(|p| !p.is_empty() && !code(p)).collect::<Vec<_>>().join("\n\n")
}

/// Real alerts from a stormy December day in the South East, trimmed, for snapshots and tests.
const EXAMPLES: &str = include_str!("../assets/example-alerts.json");

/// The examples as if they were in force now.
pub fn examples() -> Vec<Warning> {
    let mut warnings = parse(EXAMPLES).unwrap_or_default();
    for (i, w) in warnings.iter_mut().enumerate() {
        w.expires = Timestamp::now() + Duration::from_secs(if w.kind.is_watch() { 4 * 3600 } else { 60 * (18 + 11 * i as u64) });
    }
    warnings
}

#[cfg(test)]
mod tests {
    use super::*;

    const JSON: &str = r#"{"features":[
      {"geometry":null,"properties":{"id":"z","areaDesc":"X","event":"Wind Advisory","expires":"2026-12-23T14:00:00-06:00"}},
      {"geometry":{"type":"Polygon","coordinates":[[[-88,37],[-87,37],[-87,38],[-88,37]]]},
       "properties":{"id":"a","areaDesc":"Ware, GA","event":"Severe Thunderstorm Warning","expires":"2026-12-23T15:30:00-05:00",
        "parameters":{"maxWindGust":["60 MPH"],"maxHailSize":["0.00"],"tornadoDetection":["POSSIBLE"],"eventMotionDescription":["2026-12-23T20:27:00-00:00...storm...270DEG...35KT...36.69,-87.4"],"VTEC":["/O.NEW.KJAX.SV.W.0278.261223T1939Z-261223T2030Z/"]}}},
      {"geometry":{"type":"Polygon","coordinates":[[[-88,37],[-87,37],[-87,38],[-88,37]]]},
       "properties":{"id":"b","areaDesc":"Hopkins, KY","event":"Tornado Warning","expires":"2026-12-23T14:00:00-06:00","ends":"2026-12-23T14:05:00-06:00",
        "description":"TORPAH\n\nAt 141 PM CST, a storm\nwas located.\n\nHAZARD...Tornado."}}]}"#;

    #[test]
    fn reads_polygons_most_urgent_first() {
        let w = parse(JSON).unwrap();
        assert_eq!(w.iter().map(|w| w.kind).collect::<Vec<_>>(), [Kind::Tornado, Kind::Severe]);
        assert_eq!(w[0].body, "At 141 PM CST, a storm was located.\n\nHAZARD...Tornado.");
        assert_eq!(w[0].expires, "2026-12-23T20:05:00Z".parse().unwrap());
        assert_eq!(w[1].key, "KJAX.SV.W.0278");
        assert_eq!(w[1].tags, ["Tornado possible", "60 mph wind"], "a zero hail size is not a hazard");
        let [east, north] = w[1].motion.unwrap();
        assert!((east - 18.0).abs() < 0.1 && north.abs() < 0.1, "a storm from the west moves east: {east} {north}");
    }

    #[test]
    fn a_bad_storm_track_never_loses_the_warning() {
        const REAL: &str = "2026-12-23T20:27:00-00:00...storm...270DEG...35KT...36.69,-87.4";
        let read = |text: &str| {
            let w = parse(&JSON.replace(REAL, text)).unwrap();
            assert_eq!(w.len(), 2, "from {text:?}");
            (w[1].motion.is_some(), w[1].track.is_some())
        };
        assert_eq!(read(REAL), (true, true));
        assert_eq!(read("2026-12-23T20:27:00-00:00...storm...0DEG...0KT...36.69,-87.4"), (true, true));
        for lost in ["36.69", "91,-87.4", "NaN,-87.4", "36.69,87.4", "0,0", "", "36.69,-87.4 36.5"] {
            assert_eq!(read(&REAL.replace("36.69,-87.4", lost)), (true, false), "at {lost:?}, the motion still holds");
        }
        for time in ["yesterday", "", "2026-12-22T20:27:00-00:00", "2026-12-23T21:27:00-00:00"] {
            assert_eq!(read(&REAL.replace("2026-12-23T20:27:00-00:00", time)), (true, false), "at {time:?}");
        }
        for (part, bad) in [("35KT", "NaNKT"), ("35KT", "-35KT"), ("35KT", "infKT"), ("35KT", "3500KT"), ("270DEG", "999DEG"), ("270DEG...", "")] {
            assert_eq!(read(&REAL.replace(part, bad)), (false, false), "from {bad:?}");
        }
        assert_eq!(read(""), (false, false));
    }

    #[test]
    fn hail_under_an_inch_keeps_its_decimal_point() {
        for size in [".75", "0.75", "Up to .75"] {
            let w = parse(&JSON.replace("0.00", size)).unwrap();
            assert_eq!(w[1].tags.last().unwrap(), "0.75\u{2033} hail", "from {size:?}");
        }
    }

    #[test]
    fn a_point_is_inside_only_its_side_of_the_hypotenuse() {
        let w = &parse(JSON).unwrap()[0];
        assert!(w.contains(Point::from_lat_lon(37.2, -87.2)));
        assert!(!w.contains(Point::from_lat_lon(37.8, -87.8)));
    }

    /// Douglas, Georgia: in Coffee County, and in the examples' flash flood and thunderstorm warnings.
    fn douglas(zones: &[&str]) -> Place {
        Place { zones: zones.iter().map(|z| z.to_string()).collect(), ..Place::new("Douglas", Point::from_lat_lon(31.45, -82.885)) }
    }

    fn of(warnings: &[Warning], kind: Kind) -> &Warning {
        warnings.iter().find(|w| w.kind == kind).unwrap()
    }

    /// One alert, given the fields that vary.
    fn alert(event: &str, geometry: &str, vtec: &str, more: &str) -> String {
        format!(r#"{{"geometry":{geometry},"properties":{{"id":"urn:oid:{vtec}","areaDesc":"Coffee, GA","event":"{event}","expires":"2026-12-23T19:00:00-05:00",
            "affectedZones":["https://api.weather.gov/zones/county/GAC069"],"parameters":{{"VTEC":["/O.{vtec}.000000T0000Z-261224T0000Z/"]}}{more}}}}}"#)
    }

    fn list(alerts: &[String]) -> Result<Vec<Warning>> {
        parse(&format!(r#"{{"features":[{}]}}"#, alerts.join(",")))
    }

    #[test]
    fn every_kind_is_kept_most_urgent_first() {
        let w = parse(EXAMPLES).unwrap();
        let kinds = [Kind::Tornado, Kind::Severe, Kind::FlashFlood, Kind::TornadoWatch, Kind::TornadoWatch, Kind::SevereWatch];
        assert_eq!(w.iter().map(|w| w.kind).collect::<Vec<_>>(), kinds);
        assert_eq!(w.iter().map(|w| w.rings.is_empty()).collect::<Vec<_>>(), [false, false, false, true, true, true]);
        assert_eq!(w.iter().map(|w| w.kind.is_watch()).collect::<Vec<_>>(), [false, false, false, true, true, true]);
    }

    #[test]
    fn a_flash_flood_says_how_bad_it_is_and_how_that_is_known() {
        let w = parse(EXAMPLES).unwrap();
        let flood = of(&w, Kind::FlashFlood);
        assert_eq!(flood.tags, ["Considerable threat", "Flooding: observed"]);
        assert_eq!((flood.title().as_str(), flood.motion), ("Flash Flood Warning", None));
    }

    #[test]
    fn a_watch_is_named_by_its_number_and_lists_its_counties() {
        let w = parse(EXAMPLES).unwrap();
        let watch = of(&w, Kind::TornadoWatch);
        assert_eq!(watch.title(), "Tornado Watch 740");
        let severe = of(&w, Kind::SevereWatch);
        assert_eq!(severe.title(), "Severe Thunderstorm Watch 737");
        assert!(w.iter().any(|w| w.body.contains("BAKER, CLAY, DUVAL, NASSAU, ST. JOHNS")), "a table's columns stay apart");
    }

    #[test]
    fn a_watchs_land_and_water_parts_are_one() {
        let w = parse(EXAMPLES).unwrap();
        let lake: Vec<_> = w.iter().filter(|w| w.key == "KLCH.SV.A.0737").collect();
        assert_eq!(lake.len(), 1);
        assert!(lake[0].areas.starts_with("Allen, LA") && lake[0].areas.ends_with("Calcasieu Lake"), "{}", lake[0].areas);
        assert!(lake[0].zones.contains(&"LAC003".into()) && lake[0].zones.contains(&"GMZ432".into()));
    }

    #[test]
    fn parts_that_end_at_different_times_stay_apart() {
        let early = alert("Tornado Watch", "null", "EXT.KJAX.TO.A.0740", "");
        let late = early.replace("19:00:00", "21:00:00").replace("GAC069", "GAC001");
        let w = list(&[late, early]).unwrap();
        assert_eq!(w.iter().map(|w| w.zones[0].as_str()).collect::<Vec<_>>(), ["GAC069", "GAC001"]);
        assert_ne!(w[0].key, w[1].key);
        assert_eq!(w[0].key, "KJAX.TO.A.0740");
        assert_eq!((w[0].number(), w[1].number()), (Some(740), Some(740)));
        assert_eq!((w[0].whole(), w[1].whole()), ("KJAX.TO.A.0740", "KJAX.TO.A.0740"));
        assert_eq!(whole("urn:oid:2.49.0.1.840.0.abc.001.1"), "urn:oid:2.49.0.1.840.0.abc.001.1");
    }

    #[test]
    fn a_watch_that_replaces_another_goes_by_its_own_number() {
        let both = alert("Tornado Watch", "null", "NEW.KJAX.TO.A.0741", "").replace(r#""VTEC":["#, r#""VTEC":["/O.CAN.KJAX.TO.A.0740.000000T0000Z-261224T0000Z/","#);
        assert_eq!(list(&[both]).unwrap()[0].number(), Some(741));
    }

    #[test]
    fn word_that_an_alert_has_ended_is_not_an_alert() {
        let gone = |vtec: &str, more: &str| list(&[alert("Tornado Watch", "null", vtec, more)]).unwrap().is_empty();
        assert!(gone("EXP.KFFC.TO.A.0740", "") && gone("CAN.KFFC.TO.A.0740", "") && gone("CON.KFFC.TO.A.0740", r#","messageType":"Cancel""#));
        assert!(!gone("CON.KFFC.TO.A.0740", r#","messageType":"Update""#));
        assert!(!parse(EXAMPLES).unwrap().iter().any(|w| w.key.starts_with("KFFC")), "it expired, but was still being sent");
    }

    #[test]
    fn an_odd_shape_costs_neither_its_alert_nor_the_others() {
        let good = alert("Severe Thunderstorm Warning", r#"{"type":"Polygon","coordinates":[[[-88,37],[-87,37],[-87,38],[-88,37]]]}"#, "NEW.KJAX.SV.W.0001", "");
        for odd in [
            r#"{"type":"GeometryCollection","geometries":[]}"#,
            r#"{"type":"Polygon","coordinates":[]}"#,
            r#"{"type":"Polygon","coordinates":[[[-88,37],[-88,37]]]}"#,
            r#"{"type":"Point","coordinates":[-88,37]}"#,
            r#"{"type":"Polygon"}"#,
            "[]",
            "null",
        ] {
            let w = list(&[alert("Tornado Warning", odd, "NEW.KJAX.TO.W.0002", ""), good.clone()]).unwrap();
            assert_eq!(w.iter().map(|w| w.kind).collect::<Vec<_>>(), [Kind::Tornado, Kind::Severe], "{odd}");
            assert_eq!((w[0].bounds(), w[0].center()), (None, None), "{odd}");
            assert!(!w[0].contains(Point::default()));
            assert!(w[0].covers(&douglas(&["GAC069"])), "without a shape, its county decides: {odd}");
        }
    }

    #[test]
    fn a_failure_is_never_an_empty_list_and_is_tried_again_within_a_poll() {
        let mut connection = Connection::new();
        let mut hear = |answer: Result<&str>| {
            let (list, pause) = hear(answer.map(str::to_owned), &mut connection);
            (list.map(|list| list.warnings.len()), pause.as_secs())
        };
        let lost = [(); 6].map(|()| hear(Err("no way through".into())));
        assert_eq!(lost, [2, 4, 8, 16, 20, 20].map(|seconds| (None, seconds)));
        assert_eq!(hear(Ok("<html>Down for maintenance</html>")), (None, 20), "an answer that isn't a list is no better");
        assert_eq!(hear(Ok(r#"{"features":[]}"#)), (Some(0), 20));
        assert_eq!(hear(Err("no way through".into())), (None, 2), "an answer starts the count again");
    }

    #[test]
    fn an_unreadable_alert_is_skipped_but_never_passes_for_an_all_clear() {
        let bad = r#"{"geometry":null,"properties":{"event":"Tornado Warning"}}"#.to_owned();
        let good = alert("Tornado Watch", "null", "NEW.KJAX.TO.A.0740", "");
        assert_eq!(list(&[bad.clone(), good.clone()]).unwrap().len(), 1);
        let incomplete = |alerts: &[String]| read(&format!(r#"{{"features":[{}]}}"#, alerts.join(","))).unwrap().incomplete;
        assert!(incomplete(&[bad.clone(), good.clone()]) && !incomplete(&[good]));
        assert!(list(&[bad]).is_err());
        assert!(list(&[]).unwrap().is_empty());
    }

    #[test]
    fn a_watch_covers_the_places_in_its_zones() {
        let w = parse(EXAMPLES).unwrap();
        let watches = |place: &Place| w.iter().filter(|w| w.kind.is_watch() && w.covers(place)).map(|w| w.key.clone()).collect::<Vec<_>>();
        assert_eq!(watches(&douglas(&["GAC069", "GAZ134"])), ["KJAX.TO.A.0740"]);
        assert_eq!(watches(&douglas(&["GMZ432"])), ["KLCH.SV.A.0737"], "at sea a watch names forecast zones");
        assert!(watches(&douglas(&["OKC109", "OKZ025"])).is_empty());

        let unknown = douglas(&[]);
        assert!(watches(&unknown).is_empty());
        assert!(of(&w, Kind::TornadoWatch).may_cover(&unknown) && !of(&w, Kind::Severe).may_cover(&unknown));
    }

    #[test]
    fn a_warning_with_a_shape_covers_only_what_is_inside_it() {
        let w = parse(EXAMPLES).unwrap();
        assert!(of(&w, Kind::FlashFlood).covers(&douglas(&[])));
        let across_the_county = Place { zones: vec!["GAC069".into()], ..Place::new("Broxton", Point::from_lat_lon(31.62, -82.88)) };
        assert!(!of(&w, Kind::FlashFlood).covers(&across_the_county));
    }

    #[test]
    fn zones_come_from_area_codes_when_there_are_no_links() {
        let json = alert("Tornado Watch", "null", "NEW.KJAX.TO.A.0740", r#","geocode":{"UGC":["GAC001"]}"#).replace(r#""affectedZones":["https://api.weather.gov/zones/county/GAC069"],"#, "");
        assert_eq!(list(&[json]).unwrap()[0].zones, ["GAC001"]);
    }

    #[test]
    fn an_alert_without_a_shape_opens_without_moving_the_map() {
        let mut s = State::new();
        s.size = [1280.0, 820.0];
        s.warnings.list = Arc::new(examples());
        s.site = geo::site("KJAX").unwrap();
        s.camera = Camera::around(Point::from_lat_lon(30.0, -80.0), 60_000.0, s.size);
        let site = s.site;
        let watch = s.warnings.list.iter().find(|w| w.kind.is_watch()).unwrap().key.clone();
        s.select(&watch);
        assert_eq!(s.selected, Some(watch));
        assert!(s.list_open && s.moving.flight.is_none() && std::ptr::eq(s.site, site));
        s.click([640.0, 410.0], 1);
        assert_eq!(s.selected, None, "nowhere on the map belongs to it");
    }

    #[test]
    fn hiding_the_other_watches_closes_the_one_being_read() {
        let mut s = State::new();
        s.places.clear();
        s.warnings.list = Arc::new(examples());
        s.selected = Some("KCHS.TO.A.0740".into());
        s.show_elsewhere(false);
        assert_eq!(s.selected, None);
        s.selected = Some(s.warnings.list[0].key.clone());
        s.show_elsewhere(false);
        assert!(s.selected.is_some(), "a warning isn't among them");
    }
}
