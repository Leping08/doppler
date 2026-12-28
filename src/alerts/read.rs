//! Reading the service's answers: what each alert says, and which of them are parts of one warning.

use std::sync::Arc;
use std::time::Duration;

use jiff::Timestamp;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer};
use serde_json::Value;

use super::{List, Warning, drawn, ground, sort};
use crate::geo::Point;
use crate::kinds::Kind;
use crate::net::Result;
use crate::track::Track;
use crate::zones;

/// Real alerts from a stormy December day in the South East, trimmed, for snapshots and tests.
pub const EXAMPLES: &str = include_str!("../../assets/example-alerts.json");

/// Real warnings of many slow kinds from 27 December 2026, trimmed, with a few alerts that aren't warnings.
#[cfg(test)]
pub const WARNINGS: &str = include_str!("../../assets/example-warnings.json");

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
    let (others, storms): (Vec<_>, Vec<_>) = warnings.into_iter().partition(|w| w.kind.is_other());
    let mut warnings = join_parts(storms);
    warnings.extend(join_segments(others));
    sort(&mut warnings);
    Ok(List {
        drawn: drawn(&warnings, Timestamp::now()),
        warnings,
        incomplete: incomplete || collection.pagination.get("next").is_some_and(|next| !next.is_null()),
    })
}

/// The alerts that can be read.
pub fn parse(json: &str) -> Result<Vec<Warning>> {
    Ok(read(json)?.warnings)
}

/// The examples as if they were in force now.
pub fn examples() -> Vec<Warning> {
    let mut warnings = parse(EXAMPLES).unwrap_or_default();
    for (i, w) in warnings.iter_mut().enumerate() {
        w.expires = Timestamp::now() + Duration::from_secs(if w.kind.is_watch() { 4 * 3600 } else { 60 * (18 + 11 * i as u64) });
    }
    warnings
}

#[derive(Deserialize)]
struct Collection {
    features: Vec<Value>,
    /// Says where the rest is, if this isn't all of it.
    #[serde(default)]
    pagination: Value,
}

#[derive(Deserialize)]
struct Feature {
    #[serde(default, deserialize_with = "lenient")]
    geometry: Option<Geometry>,
    properties: Properties,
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
    /// "Actual", unless it's a test.
    status: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    urgency: String,
    sender_name: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    onset: Option<Timestamp>,
    expires: Timestamp,
    ends: Option<Timestamp>,
    description: Option<String>,
    instruction: Option<String>,
    message_type: Option<String>,
    /// Links ending in each zone's code.
    #[serde(default, deserialize_with = "lenient")]
    affected_zones: Vec<String>,
    /// Every earlier message about the same thing.
    #[serde(default, deserialize_with = "lenient")]
    references: Vec<Reference>,
    #[serde(default, deserialize_with = "lenient")]
    geocode: Geocode,
    #[serde(default, deserialize_with = "lenient")]
    parameters: Parameters,
}

#[derive(Deserialize)]
struct Reference {
    identifier: String,
    sent: Timestamp,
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
    snow_squall_impact: Vec<String>,
    waterspout_detection: Vec<String>,
    #[serde(rename = "VTEC")]
    vtec: Vec<String>,
}

impl Properties {
    fn is_test(&self) -> bool {
        self.status.as_ref().is_some_and(|status| status != "Actual") || self.is_every_event(|vtec| vtec.trim_start_matches('/').starts_with("T."))
    }

    /// Word that an alert has ended is itself sent as an alert, and outlasts it.
    fn has_ended(&self) -> bool {
        self.message_type.as_deref() == Some("Cancel") || self.is_every_event(is_over)
    }

    /// Whether this is so of each of its VTEC lines, if it has any.
    fn is_every_event(&self, is_so: impl Fn(&str) -> bool) -> bool {
        let vtec = &self.parameters.vtec;
        !vtec.is_empty() && vtec.iter().all(|line| is_so(line))
    }

    /// The zones it links to, and those it gives only the codes of.
    fn zones(&self) -> Vec<String> {
        let mut zones: Vec<String> = self.affected_zones.iter().filter_map(|link| zones::linked(link)).collect();
        // The codes alone don't say which map they're on, so a fire weather zone's would name other ground.
        let prefix = if self.event == "Red Flag Warning" { zones::FIRE } else { "" };
        let bare = self.geocode.ugc.iter().filter(|code| !zones.iter().any(|z| z.ends_with(code.as_str())));
        let bare: Vec<String> = bare.map(|code| format!("{prefix}{code}")).collect();
        zones.extend(bare);
        zones.sort();
        zones.dedup();
        zones
    }
}

/// Leaves a part that isn't as expected empty, rather than losing the alert it belongs to.
fn lenient<'de, D: Deserializer<'de>, T: DeserializeOwned + Default>(from: D) -> std::result::Result<T, D::Error> {
    Ok(serde_json::from_value(Value::deserialize(from)?).unwrap_or_default())
}

fn warning(feature: Feature) -> Option<Warning> {
    let p = feature.properties;
    let kind = Kind::of(&p.event, &p.urgency)?;
    if p.is_test() || p.has_ended() {
        return None;
    }
    let zones = p.zones();
    let moving = p.parameters.event_motion_description.first();
    let motion = moving.and_then(|m| motion(m));
    // One alert can both end an old event and start another.
    let current = p.parameters.vtec.iter().find(|v| !is_over(v));
    // Those without an event's number go by the first message about it.
    let first = p.references.into_iter().min_by_key(|r| r.sent).map_or(p.id, |r| r.identifier);
    let mut warning = Warning {
        key: current.and_then(|v| event_key(v)).unwrap_or(first),
        kind,
        areas: p.area_desc,
        office: p.sender_name.unwrap_or_default(),
        starts: p.onset.filter(|_| kind.is_other()),
        expires: p.ends.unwrap_or(p.expires),
        open_ended: p.ends.is_none() && current.is_some_and(|v| v.trim_end_matches('/').ends_with("-000000T0000Z")),
        tags: tags(&p.parameters),
        motion,
        track: moving.zip(motion).and_then(|(m, motion)| Track::parse(m, motion)),
        event: p.event,
        body: [p.description, p.instruction].into_iter().flatten().map(|t| unwrap_lines(&t)).collect::<Vec<_>>().join("\n\n"),
        rings: feature.geometry.map_or_else(Vec::new, rings),
        zones,
        area: Arc::default(),
        parts: Vec::new(),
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
/// the part that stays put across updates. A tropical warning's number is the Hurricane Center's, and every office on the
/// coast repeats it, so it goes without the office.
fn event_key(vtec: &str) -> Option<String> {
    let fields: Vec<&str> = vtec.trim_matches('/').split('.').collect();
    let shared = matches!(fields.get(3), Some(&("HU" | "TR" | "TY" | "SS"))) && fields.get(5).is_some_and(|number| *number >= "1000");
    (fields.len() >= 7).then(|| fields[if shared { 3..6 } else { 2..6 }].join("."))
}

fn tags(p: &Parameters) -> Vec<String> {
    let first = |values: &[String]| values.first().map(|v| v.trim().to_lowercase()).filter(|v| !v.is_empty());
    let number =
        |text: &str| text.trim_start_matches(|c: char| !c.is_ascii_digit() && c != '.').split_whitespace().next()?.parse::<f32>().ok().filter(|n| *n > 0.0);
    let mut out = Vec::new();
    for threat in [&p.tornado_damage_threat, &p.thunderstorm_damage_threat, &p.flash_flood_damage_threat, &p.snow_squall_impact] {
        out.extend(first(threat).map(|t| format!("{} threat", capitalize(&t))));
    }
    for (what, how) in [("Tornado", &p.tornado_detection), ("Waterspout", &p.waterspout_detection)] {
        out.extend(first(how).map(|how| if how == "possible" { format!("{what} possible") } else { format!("{what}: {how}") }));
    }
    out.extend(first(&p.flash_flood_detection).map(|source| format!("Flooding: {source}")));
    // Warnings at sea give knots.
    let gust = first(&p.max_wind_gust).and_then(|w| Some((number(&w)?, if w.contains("kn") || w.contains("kt") { "kt" } else { "mph" })));
    out.extend(gust.map(|(n, unit)| format!("{n:.0} {unit} wind")));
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
    let is_product_code = |p: &str| p.len() == 6 && p.bytes().all(|b| b.is_ascii_uppercase());
    let is_table = |p: &str| p.lines().any(|line| cells(line).nth(1).is_some());
    let paragraphs = text
        .split("\n\n")
        .map(|p| if is_table(p) { p.lines().flat_map(cells).collect::<Vec<_>>().join(", ") } else { p.split_whitespace().collect::<Vec<_>>().join(" ") });
    paragraphs.filter(|p| !p.is_empty() && !is_product_code(p)).collect::<Vec<_>>().join("\n\n")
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

/// An office sends a warning as several alerts under one key when its parts start or end at different times, or when it
/// has different things to say about them. Joins them, so that it's listed, counted and told of once.
fn join_segments(mut segments: Vec<Warning>) -> Vec<Warning> {
    segments.sort_by(|a, b| (&a.key, a.starts, a.expires, &a.zones).cmp(&(&b.key, b.starts, b.expires, &b.zones)));
    segments.chunk_by(|a, b| a.key == b.key).map(join).collect()
}

/// One warning of the segments that share its key, with those that differ only in where they are as one part.
fn join(segments: &[Warning]) -> Warning {
    let mut parts: Vec<Warning> = Vec::new();
    for segment in segments {
        let is_same = |p: &&mut Warning| (p.starts, p.expires, &p.body) == (segment.starts, segment.expires, &segment.body);
        match parts.iter_mut().find(is_same) {
            Some(part) => part.absorb(segment),
            None => parts.push(segment.clone()),
        }
    }
    let mut whole = parts[0].clone();
    parts[1..].iter().for_each(|part| whole.absorb(part));
    whole.parts = if parts.len() > 1 { parts } else { Vec::new() };
    whole.area = Arc::new(ground(whole.parts().iter()));
    whole
}

impl Warning {
    /// Adds another part of the same warning. It's in force from the first of them to the last.
    fn absorb(&mut self, part: &Warning) {
        let add = |all: &mut String, more: &str| {
            if !all.split("; ").any(|one| one == more) {
                *all = [all.as_str(), more].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join("; ");
            }
        };
        add(&mut self.areas, &part.areas);
        add(&mut self.office, &part.office);
        self.zones.extend_from_slice(&part.zones);
        self.rings.extend_from_slice(&part.rings);
        self.tags.extend(part.tags.iter().filter(|tag| !self.tags.contains(tag)).cloned().collect::<Vec<_>>());
        (self.starts, self.expires) = (self.starts.min(part.starts), self.expires.max(part.expires));
        self.open_ended |= part.open_ended;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::alerts::tests::{JSON, alert, douglas, list, living, of, when, with};
    use crate::alerts::whole;
    use crate::kinds;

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
        let both =
            alert("Tornado Watch", "null", "NEW.KJAX.TO.A.0741", "").replace(r#""VTEC":["#, r#""VTEC":["/O.CAN.KJAX.TO.A.0740.000000T0000Z-261224T0000Z/","#);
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
        let good =
            alert("Severe Thunderstorm Warning", r#"{"type":"Polygon","coordinates":[[[-88,37],[-87,37],[-87,38],[-88,37]]]}"#, "NEW.KJAX.SV.W.0001", "");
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
    fn zones_come_from_area_codes_when_there_are_no_links() {
        let json = alert("Tornado Watch", "null", "NEW.KJAX.TO.A.0740", r#","geocode":{"UGC":["GAC001"]}"#)
            .replace(r#""affectedZones":["https://api.weather.gov/zones/county/GAC069"],"#, "");
        assert_eq!(list(&[json]).unwrap()[0].zones, ["GAC001"]);
    }

    #[test]
    fn a_warning_sent_in_pieces_is_listed_once_with_the_times_of_each() {
        let w = parse(WARNINGS).unwrap();
        let sent = serde_json::from_str::<Value>(WARNINGS).unwrap()["features"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| kinds::is_warning(f["properties"]["event"].as_str().unwrap()))
            .count();
        assert_eq!((sent, w.len()), (28, 14));
        assert!(w.iter().all(|a| w.iter().filter(|b| b.key == a.key).count() == 1));

        let gale = with(&w, "KMHX.GL.W.0043");
        let first = gale.parts.iter().map(|p| p.starts.unwrap()).min();
        assert_eq!((gale.starts, gale.expires), (first, when("2026-12-29T06:00:00Z")), "from the first of them to the last");
        assert!(gale.parts.len() > 2 && gale.parts.iter().all(|p| p.zones.iter().all(|z| gale.zones.contains(z))));

        let snow = with(&w, "KLWX.WS.W.0004");
        assert_eq!(snow.parts.len(), 2);
        let ends = |zones: &[&str]| snow.at(&[&living(zones)]).expires;
        assert_eq!((ends(&["VAZ025"]), ends(&["VAZ507"])), (when("2026-12-28T14:00:00Z"), when("2026-12-28T17:00:00Z")), "a place gets its own part's");
        assert_eq!(snow.zones, ["VAZ025", "VAZ026", "VAZ029", "VAZ507", "VAZ508"]);
    }

    #[test]
    fn a_warning_keeps_its_key_until_it_is_over() {
        let line = |action: &str| WARNINGS.replace("/O.CON.KLWX.WS.W.0004.", &format!("/O.{action}.KLWX.WS.W.0004."));
        let before = parse(WARNINGS).unwrap();
        for action in ["NEW", "CON", "EXT", "EXA", "EXB", "COR", "ROU"] {
            let after = parse(&line(action)).unwrap();
            assert_eq!(after.iter().map(|w| &w.key).collect::<Vec<_>>(), before.iter().map(|w| &w.key).collect::<Vec<_>>(), "{action}");
        }
        for action in ["CAN", "EXP", "UPG"] {
            let after = parse(&line(action)).unwrap();
            assert!(after.len() == before.len() - 1 && after.iter().all(|w| w.key != "KLWX.WS.W.0004"), "{action}");
        }
        // One of its two parts ends first.
        let part = parse(&WARNINGS.replace("/O.CON.KLWX.WS.W.0004.261227T2300Z-261228T1400Z/", "/O.EXP.KLWX.WS.W.0004.261227T2300Z-261228T1400Z/")).unwrap();
        assert_eq!(with(&part, "KLWX.WS.W.0004").zones, ["VAZ507", "VAZ508"]);
        // An upgrade ends one warning and starts another in the same message.
        let upgrade = |vtec: &str| {
            vtec.replace("Winter Storm Warning", "Blizzard Warning")
                .replace("\"/O.CON.KLWX.WS.W.0004.", "\"/O.UPG.KLWX.WS.W.0004.261227T2300Z-261228T1400Z/\",\"/O.NEW.KLWX.BZ.W.0001.")
        };
        assert_eq!(with(&parse(&upgrade(WARNINGS)).unwrap(), "KLWX.BZ.W.0001").event, "Blizzard Warning");
    }

    #[test]
    fn a_zone_the_map_lacks_is_still_listed_and_matched() {
        let w = parse(&WARNINGS.replace("VAZ025", "VAZ999")).unwrap();
        let snow = with(&w, "KLWX.WS.W.0004");
        assert!(snow.covers(&living(&["VAC015", "VAZ999", "fire/VAZ999"])));
        assert_eq!((snow.area.missing, snow.area.edges.is_empty()), (1, false));
        let lost = parse(&WARNINGS.replace("ANZ", "XXZ")).unwrap();
        assert_eq!(lost.len(), 14);
        assert!(with(&lost, "KAKQ.GL.W.0030").area.edges.is_empty() && with(&lost, "KAKQ.GL.W.0030").bounds().is_none());
    }

    #[test]
    fn the_offices_along_a_coast_share_a_hurricane_warning() {
        let office = |office: &str, zone: &str, number: &str| {
            alert("Hurricane Warning", "null", &format!("CON.{office}.HU.W.{number}"), &format!(r#","senderName":"{office}""#))
                .replace("zones/county/GAC069", &format!("zones/forecast/{zone}"))
        };
        let w = list(&[office("KCHS", "GAZ117", "1014"), office("KJAX", "GAZ154", "1014")]).unwrap();
        assert_eq!(w.iter().map(|w| (w.key.as_str(), w.zones.len(), w.office.as_str())).collect::<Vec<_>>(), [("HU.W.1014", 2, "KCHS; KJAX")]);
        let w = list(&[office("KCHS", "GAZ117", "0003"), office("KJAX", "GAZ154", "0003")]).unwrap();
        assert_eq!(w.len(), 2, "these are the offices' own numbers");
    }

    #[test]
    fn an_alert_without_a_code_keeps_the_key_of_its_first_message() {
        let evacuate = |id: &str, references: &str| {
            format!(
                r#"{{"geometry":null,"properties":{{"id":"{id}","areaDesc":"X","event":"Evacuation Immediate","expires":"2026-12-27T19:00:00Z","references":[{references}]}}}}"#
            )
        };
        let [first, second] = [("a", "17"), ("b", "18")].map(|(id, hour)| format!(r#"{{"identifier":"{id}","sent":"2026-12-27T{hour}:00:00Z"}}"#));
        let key = |json: String| list(&[json]).unwrap()[0].key.clone();
        assert_eq!([key(evacuate("a", "")), key(evacuate("b", &first)), key(evacuate("c", &format!("{second},{first}")))], ["a", "a", "a"]);
    }

    #[test]
    fn an_answer_with_more_to_come_is_incomplete() {
        let more = |pagination: &str| read(&format!(r#"{{"features":[]{pagination}}}"#)).unwrap().incomplete;
        assert!(!more("") && more(r#","pagination":{"next":"https://api.weather.gov/alerts?cursor=x"}"#));
    }
}
