//! Wildfires burning now in the US, and the ground each has burned, as agencies report them to the National Interagency
//! Fire Center.
//!
//! Its map service lists every incident on its books, and many stay there long after the last flame. [`current`] says which
//! count as burning.

use std::collections::HashSet;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use rune::AppHandle;
use serde_json::Value;

use crate::State;
use crate::geo::{Camera, ORIGIN, Point, on_map};
use crate::mosaic::Show;
use crate::net::{Client, Result};
use crate::recovery::{Connection, Woke, now_ms};

const SERVICE: &str = "https://services3.arcgis.com/T4QMspbfLg3qTGWY/arcgis/rest/services";
/// Wildfires and groups of them that no one has called out, contained or controlled, largest first.
const INCIDENTS: &str = "WFIGS_Incident_Locations_Current/FeatureServer/0/query?where=IncidentTypeCategory+IN+(%27WF%27,%27CX%27)\
    +AND+FireOutDateTime+IS+NULL+AND+ContainmentDateTime+IS+NULL+AND+ControlDateTime+IS+NULL\
    &outFields=IrwinID,IncidentName,IncidentTypeCategory,IncidentSize,DiscoveryAcres,FinalAcres,PercentContained,\
    FireDiscoveryDateTime,ICS209ReportDateTime,POOCounty,POOState,CpxID\
    &orderByFields=IncidentSize+DESC,OBJECTID&outSR=4326&geometryPrecision=5&f=geojson";
/// The ground they've burned, to about 20 metres. In full, one large fire can be megabytes.
const OUTLINES: &str = "WFIGS_Interagency_Perimeters_Current/FeatureServer/0/query?where=attr_IncidentTypeCategory+IN+(%27WF%27,%27CX%27)\
    +AND+attr_FireOutDateTime+IS+NULL&outFields=poly_IRWINID,attr_IrwinID,poly_PolygonDateTime,poly_DateCurrent\
    &orderByFields=attr_IncidentSize+DESC,OBJECTID&outSR=4326&maxAllowableOffset=0.0002&geometryPrecision=5&f=geojson";

/// The service takes in changes every five minutes, but few fires are reported on more than once a day.
const POLL: Duration = Duration::from_secs(15 * 60);
/// Outlines are larger, and most are mapped once a night at best.
const OUTLINES_EVERY: Duration = Duration::from_secs(60 * 60);
/// With no answer for this long, there may be fires it doesn't know of.
const OVERDUE_MS: i64 = 40 * 60_000;

const DAY_MS: i64 = 24 * 60 * 60_000;
/// A fire no one has reported on for this long isn't counted as burning. The service gives large fires as long.
const SILENT_MS: i64 = 14 * DAY_MS;
/// Clocks differ a little.
const EARLY_MS: i64 = 60 * 60_000;
/// Dispatchers open a record at a hundredth of an acre before anyone has seen a fire.
const LEAST_ACRES: f64 = 0.1;

// A busy August has a few hundred of each, and none of these is ever near.
const MOST_BYTES: u64 = 12 << 20;
const MOST_FIRES: usize = 3000;
const MOST_POINTS: usize = 200_000;
/// Past this, an area is outlined but not filled.
const MOST_IN_ONE: usize = 30_000;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Size {
    Unknown,
    /// In acres, when it was found. No one has said since.
    WhenFound(f64),
    Now(f64),
}

impl Size {
    pub fn acres(self) -> Option<f64> {
        match self {
            Size::Unknown => None,
            Size::WhenFound(acres) | Size::Now(acres) => Some(acres),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Fire {
    pub id: String,
    pub name: String,
    pub at: Point,
    pub size: Size,
    /// How much of its edge is behind a line that's expected to hold, in percent.
    pub contained: Option<f64>,
    /// Such as "Custer County, CO", or empty.
    pub place: String,
    pub found_ms: Option<i64>,
    /// When those fighting it last filed a report. Small fires have none.
    pub report_ms: Option<i64>,
    /// The group it's one of.
    group: Option<String>,
    is_group: bool,
}

impl Fire {
    /// The zoom its mark shows from, so that the whole country isn't covered in small fires.
    pub fn least_zoom(&self) -> f64 {
        match self.size.acres() {
            Some(1000.0..) => 0.0,
            Some(100.0..) => 14.2,
            Some(10.0..) => 15.2,
            _ => 16.0,
        }
    }

    fn last_word_ms(&self) -> Option<i64> {
        self.found_ms.max(self.report_ms)
    }
}

/// The ground a fire has burned, ready to draw.
pub struct Burned {
    pub id: String,
    /// When it was mapped.
    pub ms: Option<i64>,
    /// Its northwest and southeast corners.
    pub bounds: [Point; 2],
    /// Three points for each triangle, and two ends for each edge, as [`Point::local`] has them.
    pub fill: Vec<[f32; 2]>,
    pub edges: Vec<[f32; 4]>,
}

impl Burned {
    pub fn contains(&self, at: Point) -> bool {
        let [least, most] = self.bounds;
        if !(least.x..=most.x).contains(&at.x) || !(least.y..=most.y).contains(&at.y) {
            return false;
        }
        let [x, y] = at.local();
        // Unburned islands have edges too, so counting the edges to one side leaves them out.
        self.edges.iter().filter(|[ax, ay, bx, by]| (*ay > y) != (*by > y) && x < (bx - ax) * (y - ay) / (by - ay) + ax).count() % 2 == 1
    }
}

#[derive(Default)]
pub struct Fires {
    /// Largest first, so that those with marks at any zoom are the first so many.
    pub list: Arc<Vec<Fire>>,
    pub burned: Arc<Vec<Burned>>,
    pub selected: Option<String>,
    /// When the service last answered, in Unix milliseconds.
    pub heard_ms: Option<i64>,
    /// The last try failed.
    failed: bool,
    pub outlines: Outlines,
    /// A snapshot's made-up fires stand in for the feed's.
    staged: bool,
    feed: Option<Sender<Show>>,
}

/// How the last try for the burned areas went. Without them a fire mustn't pass for one that has none.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Outlines {
    #[default]
    Loading,
    Here,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Trouble {
    Loading,
    /// There's nothing to show, which doesn't mean there are no fires.
    Unavailable,
    /// What shows is from this long ago.
    OldSince(i64),
}

impl Fires {
    pub fn settled(&self) -> bool {
        self.failed || self.heard_ms.is_some() && self.outlines != Outlines::Loading
    }

    pub fn trouble(&self, now_ms: i64) -> Option<Trouble> {
        match self.heard_ms {
            None => Some(if self.failed { Trouble::Unavailable } else { Trouble::Loading }),
            Some(ms) => ((now_ms - ms).abs() > OVERDUE_MS).then_some(Trouble::OldSince(ms)),
        }
    }

    pub fn tell(&mut self, show: Show) {
        if let Some(feed) = &self.feed {
            feed.send(show).ok();
        }
    }

    /// The fires with a mark at this zoom. The one selected always has one.
    pub fn marked(&self, camera: Camera) -> &[Fire] {
        &self.list[..self.list.partition_point(|fire| fire.least_zoom() <= camera.zoom)]
    }

    pub fn selected(&self) -> Option<&Fire> {
        let id = self.selected.as_ref()?;
        self.list.iter().find(|fire| fire.id == *id)
    }

    pub fn burned_by(&self, fire: &Fire) -> Option<&Burned> {
        self.burned.iter().find(|burned| burned.id == fire.id)
    }

    fn hear(&mut self, update: Update) {
        if self.staged {
            return;
        }
        match update {
            Update::Fires(list) => {
                self.list = Arc::new(list);
                (self.heard_ms, self.failed) = (Some(now_ms()), false);
            }
            Update::Same => (self.heard_ms, self.failed) = (Some(now_ms()), false),
            Update::Offline => self.failed = true,
            Update::Burned(burned) => (self.burned, self.outlines) = (Arc::new(burned), Outlines::Here),
            Update::NoOutlines => self.outlines = Outlines::Failed,
        }
    }

    /// Shows made-up fires, for a scene, as if it were now the time they were made up for.
    pub fn stage(&mut self) {
        const THEN_MS: i64 = 1_798_300_800_000;
        let example: Value = serde_json::from_str(include_str!("../assets/example-fires.json")).expect("it's sound");
        let mut list = current(read_fires(&example["incidents"]).expect("it's sound"), THEN_MS);
        let mut burned = Vec::new();
        read_outlines(&example["outlines"], &ids(&list), &mut burned).expect("it's sound");
        let later = |ms: &mut Option<i64>| *ms = ms.map(|ms| ms + now_ms() - THEN_MS);
        list.iter_mut().for_each(|fire| [&mut fire.found_ms, &mut fire.report_ms].into_iter().for_each(later));
        burned.iter_mut().for_each(|burned| later(&mut burned.ms));
        (self.list, self.burned, self.staged) = (Arc::new(list), Arc::new(burned), true);
        (self.heard_ms, self.failed, self.outlines) = (Some(now_ms()), false, Outlines::Here);
    }

    /// The service has answered, and has none that count.
    #[cfg(test)]
    pub fn stage_none(&mut self) {
        (self.list, self.burned) = Default::default();
        (self.heard_ms, self.failed, self.outlines, self.staged) = (Some(now_ms()), false, Outlines::Here, true);
    }

    /// The service answered so long ago, or never has, and doesn't now.
    pub fn stage_lost(&mut self, minutes_ago: Option<i64>) {
        if minutes_ago.is_none() {
            (self.list, self.burned) = Default::default();
        }
        (self.heard_ms, self.failed, self.staged) = (minutes_ago.map(|minutes| now_ms() - minutes * 60_000), true, true);
    }
}

enum Update {
    Fires(Vec<Fire>),
    /// Nothing has changed.
    Same,
    Offline,
    Burned(Vec<Burned>),
    NoOutlines,
}

pub fn start(app: &AppHandle<State>) {
    let (tx, asks) = mpsc::channel();
    let heard = app.clone();
    let publish = move |update| heard.update(move |s, _| s.fires.hear(update));
    std::thread::Builder::new().name("fires".into()).spawn(move || run(&asks, publish)).expect("spawn the fires thread");
    app.update(move |s, _| {
        s.fires.feed = Some(tx);
        s.tend_fires();
    });
}

fn run(asks: &Receiver<Show>, publish: impl Fn(Update)) {
    let mut connection = Connection::unnamed();
    let mut show = Show::Off;
    let mut known = Known::default();
    loop {
        // Turning the layer off and on again doesn't ask any sooner.
        let left = known.answered.map_or(Duration::ZERO, |at| POLL.saturating_sub(at.elapsed()));
        let pause = match show {
            Show::On if left.is_zero() => match known.renew(&connection.client, &publish) {
                Ok(()) => {
                    connection.worked();
                    POLL
                }
                Err(error) => {
                    eprintln!("fires: {error}");
                    // From twenty seconds to five minutes. Nothing here is as pressing as the warnings.
                    connection.failed() * 10
                }
            },
            Show::On => left,
            _ => POLL,
        };
        match connection.wait(asks, pause) {
            Woke::Asked(asked) => {
                for ask in asked {
                    if ask == Show::Again {
                        connection.reconnect();
                        known.answered = None;
                    }
                    show.hear(ask);
                }
            }
            Woke::Slept => known.answered = None,
            Woke::Due => {}
            Woke::Quit => return,
        }
    }
}

/// What the feed has from the service so far.
#[derive(Default)]
struct Known {
    /// When it last had an answer to everything it asked.
    answered: Option<Instant>,
    outlined: Option<Instant>,
    tag: Option<String>,
    fires: Vec<Fire>,
}

impl Known {
    fn renew(&mut self, client: &Client, publish: &impl Fn(Update)) -> Result<()> {
        let before = ids(&self.fires);
        match fetch_fires(client, &mut self.tag) {
            Ok(Some(all)) => self.fires = all,
            Ok(None) => {}
            Err(error) => {
                publish(Update::Offline);
                return Err(error);
            }
        }
        // Even one that's unchanged grows old.
        let count = self.fires.len();
        self.fires = current(std::mem::take(&mut self.fires), now_ms());
        let ids = ids(&self.fires);
        publish(if ids == before && count == ids.len() && self.outlined.is_some() { Update::Same } else { Update::Fires(self.fires.clone()) });
        if !ids.is_subset(&before) || self.outlined.is_none_or(|at| at.elapsed() >= OUTLINES_EVERY) {
            self.outlined = None;
            match fetch_outlines(client, &ids) {
                Ok(burned) => publish(Update::Burned(burned)),
                Err(error) => {
                    publish(Update::NoOutlines);
                    return Err(error);
                }
            }
            self.outlined = Some(Instant::now());
        }
        self.answered = Some(Instant::now());
        Ok(())
    }
}

fn ids(fires: &[Fire]) -> HashSet<String> {
    fires.iter().map(|fire| fire.id.clone()).collect()
}

/// Every incident on the service's books, or `None` if none has changed since the one tagged.
fn fetch_fires(client: &Client, tag: &mut Option<String>) -> Result<Option<Vec<Fire>>> {
    const PAGE: usize = 1000;
    let mut fires = Vec::new();
    let mut new_tag = None;
    for from in (0..MOST_FIRES).step_by(PAGE) {
        let url = format!("{SERVICE}/{INCIDENTS}&resultRecordCount={PAGE}&resultOffset={from}");
        let answer = client.fetch_at_most(&url, if from == 0 { tag.as_deref() } else { None }, MOST_BYTES)?;
        let Some(bytes) = answer.bytes else { return Ok(None) };
        if from == 0 {
            new_tag = answer.tag;
        }
        let page: Value = serde_json::from_slice(&bytes)?;
        fires.extend(read_fires(&page)?);
        if !has_more(&page) {
            break;
        }
    }
    // Only now: a list that can't be read must be fetched again.
    *tag = new_tag;
    Ok(Some(fires))
}

fn fetch_outlines(client: &Client, fires: &HashSet<String>) -> Result<Vec<Burned>> {
    const PAGE: usize = 100;
    let mut burned = Vec::new();
    if fires.is_empty() {
        return Ok(burned);
    }
    for from in (0..MOST_FIRES).step_by(PAGE) {
        let bytes = client.fetch_at_most(&format!("{SERVICE}/{OUTLINES}&resultRecordCount={PAGE}&resultOffset={from}"), None, MOST_BYTES)?.bytes;
        let page: Value = serde_json::from_slice(&bytes.unwrap_or_default())?;
        if !read_outlines(&page, fires, &mut burned)? || !has_more(&page) {
            break;
        }
    }
    Ok(burned)
}

// ---- reading the answers

/// The service sends its errors as if all were well, and one mustn't read as an empty list.
fn features(page: &Value) -> Result<&Vec<Value>> {
    if let Some(error) = page.get("error") {
        return Err(format!("the fire service answered {}", error["message"].as_str().unwrap_or("with an error")).into());
    }
    page["features"].as_array().ok_or_else(|| "the fire service sent something else than a list".into())
}

fn has_more(page: &Value) -> bool {
    page["exceededTransferLimit"] == true || page["properties"]["exceededTransferLimit"] == true
}

fn read_fires(page: &Value) -> Result<Vec<Fire>> {
    let features = features(page)?;
    let fires: Vec<Fire> = features.iter().filter_map(read_fire).collect();
    // Some lack a place or a name. If they all do, it's this that can't read them.
    if fires.is_empty() && !features.is_empty() && features.iter().all(|feature| id(&feature["properties"]["IrwinID"]).is_none()) {
        return Err("the fire service's list has nothing this can read".into());
    }
    Ok(fires)
}

fn read_fire(feature: &Value) -> Option<Fire> {
    let said = &feature["properties"];
    let number = |name: &str, most: f64| said[name].as_f64().filter(|n| (0.0..=most).contains(n));
    let contained = number("PercentContained", 100.0);
    if !said["FinalAcres"].is_null() || contained == Some(100.0) {
        return None;
    }
    let size = match (number("IncidentSize", 1e8), number("DiscoveryAcres", 1e8)) {
        (Some(acres), _) => Size::Now(acres),
        (None, Some(acres)) => Size::WhenFound(acres),
        (None, None) => Size::Unknown,
    };
    let state = said["POOState"].as_str().and_then(|state| state.strip_prefix("US-")).filter(|state| state.len() == 2 && state.is_ascii());
    let county = said["POOCounty"].as_str().map(tidy).filter(|county| !county.is_empty());
    let place = match (county, state) {
        // Louisiana has parishes and Alaska boroughs.
        (Some(county), Some(state)) if matches!(state, "LA" | "AK") => format!("{county}, {state}"),
        (Some(county), Some(state)) => format!("{county} County, {state}"),
        (_, state) => state.unwrap_or_default().to_owned(),
    };
    Some(Fire {
        id: id(&said["IrwinID"])?,
        name: said["IncidentName"].as_str().map(tidy).filter(|name| !name.is_empty())?,
        at: point(&feature["geometry"]["coordinates"])?,
        size,
        contained,
        place,
        found_ms: said["FireDiscoveryDateTime"].as_i64(),
        report_ms: said["ICS209ReportDateTime"].as_i64(),
        group: id(&said["CpxID"]),
        is_group: said["IncidentTypeCategory"] == "CX",
    })
}

/// The fires that count as burning now, largest first: those heard of in the past two weeks, by a report or by being found,
/// and larger than a dispatcher's placeholder. A group is left out when its fires are listed themselves.
fn current(mut fires: Vec<Fire>, now_ms: i64) -> Vec<Fire> {
    fires.retain(|fire| {
        let heard = fire.last_word_ms().is_some_and(|ms| (now_ms - SILENT_MS..=now_ms + EARLY_MS).contains(&ms));
        heard && fire.size.acres().is_none_or(|acres| acres >= LEAST_ACRES)
    });
    let groups: HashSet<String> = fires.iter().filter_map(|fire| fire.group.clone()).collect();
    fires.retain(|fire| !fire.is_group || !groups.contains(&fire.id));
    let acres = |fire: &Fire| fire.size.acres().unwrap_or(0.0);
    fires.sort_by(|a, b| acres(b).total_cmp(&acres(a)).then_with(|| a.id.cmp(&b.id)));
    let mut seen = HashSet::new();
    fires.retain(|fire| seen.insert(fire.id.clone()));
    fires
}

/// An ID the way every list has it: with no braces, in capitals.
fn id(value: &Value) -> Option<String> {
    let id = value.as_str()?.trim_matches(['{', '}']);
    (id.len() == 36 && id.is_ascii()).then(|| id.to_ascii_uppercase())
}

/// A name fit to show: no longer than one, and not shouted.
fn tidy(name: &str) -> String {
    const LONGEST: usize = 40;
    let clean: String = name.chars().map(|c| if c.is_control() { ' ' } else { c }).take(LONGEST).collect();
    let shouted = !clean.contains(char::is_lowercase);
    let word = |word: &str| {
        // A dispatcher's number, or initials.
        if !shouted || word.contains(|c: char| c.is_ascii_digit()) || word.chars().count() <= 2 {
            return word.to_owned();
        }
        let mut letters = word.chars();
        letters.next().map_or_else(String::new, |first| first.to_uppercase().chain(letters.flat_map(char::to_lowercase)).collect())
    };
    clean.split_whitespace().map(word).collect::<Vec<_>>().join(" ")
}

fn point(value: &Value) -> Option<Point> {
    let (lon, lat) = (value.get(0)?.as_f64()?, value.get(1)?.as_f64()?);
    // Out of bounds first: a latitude past the pole has no place at all.
    if !(-180.0..=180.0).contains(&lon) || !(-85.0..=85.0).contains(&lat) {
        return None;
    }
    Some(Point::from_lat_lon(lat, lon)).filter(|at| on_map(*at))
}

/// Adds the burned areas of these fires, and says whether there's room for more.
fn read_outlines(page: &Value, fires: &HashSet<String>, burned: &mut Vec<Burned>) -> Result<bool> {
    let mut points: usize = burned.iter().map(|burned| burned.edges.len()).sum();
    for feature in features(page)? {
        let said = &feature["properties"];
        let Some(id) = id(&said["attr_IrwinID"]).or_else(|| id(&said["poly_IRWINID"])).filter(|id| fires.contains(id)) else { continue };
        let ms = said["poly_PolygonDateTime"].as_i64().or(said["poly_DateCurrent"].as_i64());
        let Some(new) = read_area(&feature["geometry"], id, ms) else { continue };
        points += new.edges.len();
        if points > MOST_POINTS {
            eprintln!("fires: more burned areas than there's room for");
            return Ok(false);
        }
        // Some have several, each mapped later than the last.
        match burned.iter_mut().find(|held| held.id == new.id) {
            Some(held) if held.ms < new.ms => *held = new,
            Some(_) => {}
            None => burned.push(new),
        }
    }
    Ok(true)
}

fn read_area(geometry: &Value, id: String, ms: Option<i64>) -> Option<Burned> {
    let coordinates = geometry["coordinates"].as_array()?;
    let polygons: Vec<&Vec<Value>> = match geometry["type"].as_str()? {
        "Polygon" => vec![coordinates],
        "MultiPolygon" => coordinates.iter().filter_map(Value::as_array).collect(),
        _ => return None,
    };
    let mut burned = Burned { id, ms, bounds: [Point { x: 1.0, y: 1.0 }, Point { x: 0.0, y: 0.0 }], fill: Vec::new(), edges: Vec::new() };
    for polygon in polygons {
        let mut rings = polygon.iter().map(ring);
        // Without its outer ring there's nothing for the others to be holes in.
        let Some(Some(outer)) = rings.next() else { continue };
        burned.add(outer, rings.flatten().collect());
    }
    (!burned.edges.is_empty()).then_some(burned)
}

/// A ring's points, each once, or `None` if it isn't one.
fn ring(value: &Value) -> Option<Vec<Point>> {
    let mut points: Vec<Point> = value.as_array()?.iter().map(point).collect::<Option<_>>()?;
    points.dedup();
    if points.first() == points.last() {
        points.pop();
    }
    (points.len() >= 3).then_some(points)
}

impl Burned {
    fn add(&mut self, outer: Vec<Point>, holes: Vec<Vec<Point>>) {
        let mut starts = Vec::new();
        let mut points = outer;
        let mut add_edges = |ring: &[Point]| {
            let ends = ring.iter().zip(ring.iter().cycle().skip(1)).map(|(a, b)| (a.local(), b.local()));
            self.edges.extend(ends.map(|([ax, ay], [bx, by])| [ax, ay, bx, by]));
        };
        add_edges(&points);
        for hole in holes {
            add_edges(&hole);
            starts.push(points.len());
            points.extend(hole);
        }
        for p in &points {
            let [least, most] = &mut self.bounds;
            (least.x, least.y) = (least.x.min(p.x), least.y.min(p.y));
            (most.x, most.y) = (most.x.max(p.x), most.y.max(p.y));
        }
        if points.len() > MOST_IN_ONE {
            return;
        }
        let flat: Vec<f64> = points.iter().flat_map(|p| [p.x - ORIGIN.x, p.y - ORIGIN.y]).collect();
        self.fill.extend(earcutr::earcut(&flat, &starts, 2).unwrap_or_default().into_iter().map(|i| points[i].local()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// 26 December 2026, 16:00 UTC.
    const NOW: i64 = 1_798_300_800_000;

    fn uuid(n: u32) -> String {
        format!("{{0000{n:04}-0000-0000-0000-000000000ABC}}")
    }

    fn incident(n: u32, more: Value) -> Value {
        let mut said = json!({"IrwinID": uuid(n), "IncidentName": "Bear Creek", "IncidentTypeCategory": "WF", "IncidentSize": 120.0, "PercentContained": 20,
            "FireDiscoveryDateTime": NOW - 2 * DAY_MS, "POOCounty": "Custer", "POOState": "US-CO"});
        said.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        json!({"type": "Feature", "geometry": {"type": "Point", "coordinates": [-105.1, 38.0]}, "properties": said})
    }

    fn listed(incidents: Vec<Value>) -> Vec<Fire> {
        current(read_fires(&json!({"type": "FeatureCollection", "features": incidents})).unwrap(), NOW)
    }

    fn square(west: f64, north: f64, side: f64) -> Value {
        json!([[west, north], [west, north - side], [west + side, north - side], [west + side, north], [west, north]])
    }

    fn outlines(areas: Value) -> Vec<Burned> {
        let mut burned = Vec::new();
        read_outlines(&json!({"features": areas}), &[id(&json!(uuid(1))).unwrap()].into(), &mut burned).unwrap();
        burned
    }

    #[test]
    fn a_fire_is_read_with_all_that_is_known_of_it() {
        let fires = listed(vec![incident(1, json!({"ICS209ReportDateTime": NOW - 3_600_000}))]);
        let fire = &fires[0];
        assert_eq!((fire.name.as_str(), fire.place.as_str(), fire.size, fire.contained), ("Bear Creek", "Custer County, CO", Size::Now(120.0), Some(20.0)));
        assert_eq!((fire.found_ms, fire.report_ms), (Some(NOW - 2 * DAY_MS), Some(NOW - 3_600_000)));
        let fires = listed(vec![incident(1, json!({"IncidentSize": null, "DiscoveryAcres": 3, "PercentContained": null, "POOCounty": null}))]);
        assert_eq!((fires[0].size, fires[0].contained, fires[0].place.as_str()), (Size::WhenFound(3.0), None, "CO"));
    }

    #[test]
    fn an_old_record_is_not_a_current_fire() {
        let count = |more| listed(vec![incident(1, more)]).len();
        assert_eq!(count(json!({})), 1);
        assert_eq!(count(json!({"FireDiscoveryDateTime": NOW - 100 * DAY_MS, "ICS209ReportDateTime": NOW - 13 * DAY_MS})), 1, "long, but still reported on");
        for gone in [
            json!({"PercentContained": 100}),
            json!({"FinalAcres": 120}),
            json!({"FireDiscoveryDateTime": NOW - 15 * DAY_MS}),
            json!({"FireDiscoveryDateTime": NOW - 100 * DAY_MS, "ICS209ReportDateTime": NOW - 15 * DAY_MS}),
            json!({"FireDiscoveryDateTime": null}),
            json!({"FireDiscoveryDateTime": NOW + DAY_MS}),
            json!({"IncidentSize": 0.01}),
        ] {
            assert_eq!(count(gone.clone()), 0, "{gone}");
        }
    }

    #[test]
    fn a_group_and_its_fires_are_not_both_counted() {
        let group = || incident(1, json!({"IncidentTypeCategory": "CX", "IncidentSize": 900}));
        assert_eq!(listed(vec![group()]).len(), 1);
        let fires = listed(vec![group(), incident(2, json!({"CpxID": uuid(1)})), incident(2, json!({"CpxID": uuid(1)}))]);
        assert_eq!(fires.iter().map(|fire| fire.size).collect::<Vec<_>>(), [Size::Now(120.0)], "nor is one that's listed twice");
    }

    #[test]
    fn an_error_never_reads_as_no_fires() {
        let read = |text: &str| read_fires(&serde_json::from_str(text).unwrap());
        assert!(read(r#"{"type":"FeatureCollection","features":[]}"#).unwrap().is_empty());
        for wrong in [r#"{"error":{"code":500,"message":"Service unavailable"}}"#, "{}", "[]", "null", r#"{"features":null}"#, r#"{"features":[{"name":"x"}]}"#] {
            assert!(read(wrong).is_err(), "{wrong}");
        }
        let mut fires = Fires::default();
        assert_eq!(fires.trouble(NOW), Some(Trouble::Loading));
        fires.hear(Update::Offline);
        assert_eq!(fires.trouble(NOW), Some(Trouble::Unavailable));
        fires.hear(Update::Fires(Vec::new()));
        let heard = fires.heard_ms.unwrap();
        fires.hear(Update::Offline);
        assert_eq!(fires.trouble(heard + 60_000), None, "one missed answer isn't old");
        assert_eq!(fires.trouble(heard + OVERDUE_MS + 1), Some(Trouble::OldSince(heard)));
    }

    #[test]
    fn a_name_is_not_shouted_or_endless() {
        assert_eq!(["BEE HAVEN", "Aspen Acres", "5-3", "LAC-441207", "MTZ", " a\n b "].map(tidy), ["Bee Haven", "Aspen Acres", "5-3", "LAC-441207", "Mtz", "a b"]);
        assert_eq!(tidy(&"x".repeat(10_000)).len(), 40);
    }

    #[test]
    fn the_smallest_fires_wait_for_the_map_to_come_close() {
        let sizes = [json!(null), json!(5), json!(40), json!(400), json!(40_000)];
        let fires = Fires { list: Arc::new(listed(sizes.into_iter().zip(1..).map(|(size, n)| incident(n, json!({"IncidentSize": size}))).collect())), ..Default::default() };
        let count = |zoom| fires.marked(Camera { center: *ORIGIN, zoom }).len();
        assert_eq!([13.0, 14.5, 15.5, 17.0].map(count), [1, 2, 3, 5]);
    }

    #[test]
    fn a_burned_area_leaves_out_its_islands() {
        let area = |west: f64| json!([square(west, 38.0, 0.1), square(west + 0.03, 37.97, 0.04)]);
        let burned = outlines(json!([{"geometry": {"type": "MultiPolygon", "coordinates": [area(-105.0), area(-104.5)]}, "properties": {"attr_IrwinID": uuid(1), "poly_DateCurrent": NOW}}]));
        let [burned] = &burned[..] else { panic!("one fire has one area") };
        let inside = |lat, lon| burned.contains(Point::from_lat_lon(lat, lon));
        assert!(inside(37.99, -104.99) && inside(37.99, -104.49), "both parts");
        assert!(!inside(37.95, -104.95) && !inside(37.95, -104.7) && !inside(39.0, -104.95), "an island, the gap and outside");
        let area = |t: &[[f32; 2]]| ((t[1][0] - t[0][0]) * (t[2][1] - t[0][1]) - (t[2][0] - t[0][0]) * (t[1][1] - t[0][1])).abs() as f64 / 2.0;
        let [least, most] = [Point::from_lat_lon(38.0, -105.0), Point::from_lat_lon(37.9, -104.9)];
        let whole = (most.x - least.x) * (most.y - least.y);
        let filled = burned.fill.chunks(3).map(area).sum::<f64>() / whole / 2.0;
        assert!((filled - 0.84).abs() < 0.005, "{filled}");
    }

    #[test]
    fn of_several_outlines_the_newest_is_kept_and_only_for_fires_on_the_list() {
        let area = |n, ms, side: f64| json!({"geometry": {"type": "Polygon", "coordinates": [square(-105.0, 38.0, side)]}, "properties": {"poly_IRWINID": uuid(n), "poly_PolygonDateTime": ms}});
        let burned = outlines(json!([area(1, NOW - DAY_MS, 0.1), area(1, NOW, 0.2), area(1, NOW - 2 * DAY_MS, 0.3), area(2, NOW, 0.1)]));
        assert_eq!(burned.iter().map(|burned| burned.ms).collect::<Vec<_>>(), [Some(NOW)]);
    }

    #[test]
    fn a_malformed_answer_is_left_out_and_never_crashes() {
        let broken = [json!(null), json!([]), json!([1]), json!([[1e300, 5], [f64::MAX, 2], ["a", "b"]]), json!([[[-105.0, 95.0], [-105.0, 95.0]]]), json!([[[-105.0, 38.0], [-105.0, 38.0], [-105.0, 38.0]]])];
        for coordinates in broken {
            for kind in ["Point", "Polygon", "MultiPolygon", "Sphere"] {
                let geometry = json!({"type": kind, "coordinates": coordinates});
                let mut fire = incident(1, json!({}));
                fire["geometry"] = geometry.clone();
                assert!(listed(vec![fire]).is_empty(), "{geometry}");
                assert!(outlines(json!([{"geometry": geometry, "properties": {"attr_IrwinID": uuid(1)}}])).is_empty(), "{geometry}");
            }
        }
        // Rings that cross themselves, and holes outside of what they're in.
        let bow = json!([[-105.0, 38.0], [-104.9, 37.9], [-104.9, 38.0], [-105.0, 37.9], [-105.0, 38.0]]);
        let crossed = outlines(json!([{"geometry": {"type": "Polygon", "coordinates": [bow, square(-90.0, 30.0, 0.1), bow]}, "properties": {"attr_IrwinID": uuid(1)}}]));
        assert!(!crossed[0].edges.is_empty());
    }

    #[test]
    fn a_huge_outline_is_drawn_without_its_fill() {
        let ring: Vec<[f64; 2]> = (0..40_000).map(|i| (i as f64 / 40_000.0 * std::f64::consts::TAU).sin_cos()).map(|(sin, cos)| [-105.0 + sin, 38.0 + cos]).collect();
        let area = json!({"geometry": {"type": "Polygon", "coordinates": [ring]}, "properties": {"attr_IrwinID": uuid(1)}});
        let burned = outlines(json!([area]));
        assert!(burned[0].fill.is_empty() && burned[0].edges.len() == 40_000);
        let mut burned = Vec::new();
        let all: Vec<Value> = std::iter::repeat_n(area, 6).collect();
        assert!(!read_outlines(&json!({"features": all}), &[id(&json!(uuid(1))).unwrap()].into(), &mut burned).unwrap(), "there's an end to it");
    }

    /// Asks the service as the feed does, and says what would show. `$OUTLINES` names a file to read areas from instead, for trying
    /// a busy year's.
    #[test]
    #[ignore = "asks the Fire Center"]
    fn fire_answers() {
        let client = Client::unnamed();
        let all = fetch_fires(&client, &mut None).unwrap().unwrap();
        let (count, fires) = (all.len(), current(all, now_ms()));
        let start = Instant::now();
        let burned = match std::env::var("OUTLINES") {
            Ok(path) => {
                let page: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
                let everyone = features(&page).unwrap().iter().filter_map(|feature| id(&feature["properties"]["attr_IrwinID"])).collect();
                let mut burned = Vec::new();
                read_outlines(&page, &everyone, &mut burned).unwrap();
                burned
            }
            Err(_) => fetch_outlines(&client, &ids(&fires)).unwrap(),
        };
        let sizes = |burned: &Burned| (burned.edges.len(), burned.fill.len() / 3);
        println!("{} of {count} are current. {} areas in {:?}, {} edges", fires.len(), burned.len(), start.elapsed(), burned.iter().map(|b| sizes(b).0).sum::<usize>());
        for fire in &fires {
            println!("{}: {:?}, {:?}, {}, found {:?}, report {:?}, area {:?}", fire.name, fire.size, fire.contained, fire.place, fire.found_ms, fire.report_ms, burned.iter().find(|b| b.id == fire.id).map(sizes));
        }
    }

    #[test]
    fn the_example_has_fires_of_every_size() {
        let mut fires = Fires::default();
        fires.stage();
        assert!(fires.list.len() >= 4 && !fires.burned.is_empty() && fires.settled());
        assert!(fires.list.iter().any(|fire| fires.burned_by(fire).is_none()));
    }
}
