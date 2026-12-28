//! Every National Weather Service warning in force, and tornado and severe thunderstorm watches.
//!
//! They come from two requests: a short one for tornadoes, severe thunderstorms and flash floods every 20 seconds, and
//! a long one for every other warning each minute, which the first never waits for. Finding none is an all-clear only
//! while both are answered.

use std::sync::Arc;
use std::sync::mpsc::{self, Sender};
use std::time::{Duration, Instant};

use jiff::Timestamp;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer};
use serde_json::Value;

use crate::areas::Area;
use crate::geo::{self, Camera, Point, RANGE_M};
use crate::kinds;
use crate::net::{Client, Result};
use crate::places::Place;
use crate::recovery::{Connection, Woke, now_ms};
use crate::track::Track;
use crate::{Link, State, panel, threads, ui, zones};

pub use crate::kinds::{Kind, Source};

const SERVICE: &str = "https://api.weather.gov/alerts";

impl Source {
    fn poll(self) -> Duration {
        Duration::from_secs(match self {
            Source::Storms => 20,
            Source::Others => 60,
        })
    }

    /// How old a list may get. A request for the storms gives up after 20 seconds and the next follows 20 later, so slow
    /// answers can be 60 apart. One for the others can take a minute, so they can be three.
    fn overdue_ms(self) -> i64 {
        match self {
            Source::Storms => 70_000,
            Source::Others => 200_000,
        }
    }

    /// Whether what was asked for then is too old to go by.
    fn is_overdue(self, asked_ms: i64, now_ms: i64) -> bool {
        (now_ms - asked_ms).abs() > self.overdue_ms()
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
    /// When it comes into force, which may be a day ahead for the slow ones.
    pub starts: Option<Timestamp>,
    pub expires: Timestamp,
    /// No end has been set, and `expires` is only when the office will have said more: rivers can flood for weeks.
    pub open_ended: bool,
    /// Hazard details worth reading first, such as "60 mph wind".
    pub tags: Vec<String>,
    /// The storm's motion in metres per second toward the east and north.
    pub motion: Option<[f32; 2]>,
    /// Where the storm was seen and is heading, when the office says.
    pub track: Option<Track>,
    pub body: String,
    /// Empty for those that name `zones` instead, as watches and most of the slow warnings do.
    pub rings: Vec<Vec<Point>>,
    /// The counties, forecast zones and fire weather zones it's in force for, such as `OKC109`, `OKZ025` and
    /// `fire/OKZ025`.
    pub zones: Vec<String>,
    /// The ground under it, for the warnings that are drawn from their zones.
    pub area: Arc<Area>,
    /// Its parts, if an office has more to say than one time and one text for all of it.
    pub parts: Vec<Warning>,
}

impl Warning {
    /// The corners of the box around its shape, if it has one.
    pub fn bounds(&self) -> Option<(Point, Point)> {
        let own = self.rings.iter().flatten().fold(None, |found, p| {
            let (lo, hi) = found.unwrap_or((*p, *p));
            Some((Point { x: lo.x.min(p.x), y: lo.y.min(p.y) }, Point { x: hi.x.max(p.x), y: hi.y.max(p.y) }))
        });
        self.area.bounds.or(own)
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

    /// Whether a point is in its shape, or on the ground its zones cover.
    pub fn contains(&self, p: Point) -> bool {
        self.is_inside(p) || self.rings.is_empty() && self.area.contains(p)
    }

    fn is_inside(&self, p: Point) -> bool {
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
        match self.parts.as_slice() {
            [] if self.rings.is_empty() => self.zones.iter().any(|z| zones::is_in(z, &place.zones)),
            [] => self.is_inside(place.at()),
            parts => parts.iter().any(|p| p.covers(place)),
        }
    }

    /// Whether it covers a place can't be told until all the place's zones have been looked up.
    pub fn may_cover(&self, place: &Place) -> bool {
        self.names_zones() && !place.is_checked() && !place.outside && !self.covers(place)
    }

    /// Some of it has no shape of its own.
    pub fn names_zones(&self) -> bool {
        self.parts().iter().any(|p| p.rings.is_empty())
    }

    /// Its parts, or itself if it's all one.
    pub fn parts(&self) -> &[Warning] {
        if self.parts.is_empty() { std::slice::from_ref(self) } else { &self.parts }
    }

    /// The part that these places are in, which has its own times, or all of it if they're in several.
    pub fn at(&self, places: &[&Place]) -> &Warning {
        let covering = |part: &&Warning| places.iter().all(|place| part.covers(place));
        self.parts.iter().find(covering).filter(|_| !places.is_empty()).unwrap_or(self)
    }

    /// When it comes into force, if that's still ahead.
    pub fn still_to_start(&self, now: Timestamp) -> Option<Timestamp> {
        // A clock that's a little slow shouldn't make it seem to be.
        const SLACK: Duration = Duration::from_secs(120);
        self.starts.filter(|starts| *starts > now + SLACK)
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

/// What a feed is told.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ask {
    Now,
    /// No one could be told of a warning: ask the service nothing until the next `Now`.
    Rest,
}

/// Polls for warnings, publishing each new list with when it was asked for, in Unix milliseconds;
/// `None` when the service can't be reached. Only [`Ask::Rest`] pauses it.
pub fn start(source: Source, publish: impl Fn(i64, Option<List>) + Send + 'static) -> Sender<Ask> {
    let (tx, asks) = mpsc::channel();
    // Held by the thread too, so that it polls on whatever becomes of the other end.
    let held = tx.clone();
    let poll = move || {
        let _held = held;
        let mut connection = match source {
            Source::Storms => Connection::new(),
            // It lets the storms and the radar go first.
            Source::Others => Connection::patient_unnamed(),
        };
        let mut names = Names::default();
        loop {
            let asked_ms = now_ms();
            let answer = ask(&connection.client, source, &names.added);
            let (list, pause) = hear(answer, &mut connection, source);
            let heard = list.is_some();
            publish(asked_ms, list);
            if source == Source::Others && heard && names.learn(&connection.client, Instant::now()) {
                continue;
            }
            let mut woke = connection.wait(&asks, pause);
            while matches!(&woke, Woke::Asked(all) if all.last() == Some(&Ask::Rest)) {
                woke = connection.wait(&asks, None);
            }
            if woke != Woke::Due {
                connection.reconnect();
            }
        }
    };
    let name = match source {
        Source::Storms => "warning-feed",
        Source::Others => "other-warning-feed",
    };
    threads::start(name, poll);
    tx
}

fn ask(client: &Client, source: Source, added: &[String]) -> Result<String> {
    let url = address(source, added);
    match source {
        Source::Storms => client.text(&url),
        // On a slow connection it may take a minute.
        Source::Others => Ok(String::from_utf8(client.bytes_while(&url, || true)?.unwrap_or_default())?),
    }
}

fn address(source: Source, added: &[String]) -> String {
    let encoded =
        |name: &str| name.bytes().map(|b| if b.is_ascii_alphanumeric() { char::from(b).to_string() } else { format!("%{b:02X}") }).collect::<String>();
    let events: Vec<String> = kinds::events(source, added).into_iter().map(encoded).collect();
    format!("{SERVICE}/active?status=actual&event={}", events.join(","))
}

/// The warnings the service has added since this was written. It ignores a name it doesn't use rather than refusing the
/// request, so one it renamed would go missing without a word.
#[derive(Default)]
struct Names {
    added: Vec<String>,
    /// When to look again.
    due: Option<Instant>,
}

impl Names {
    /// Looks at the service's own list of names now and then. Says whether there's more to ask for.
    fn learn(&mut self, client: &Client, now: Instant) -> bool {
        const OFTEN: Duration = Duration::from_secs(6 * 3600);
        const RETRY: Duration = Duration::from_secs(10 * 60);
        if self.due.is_some_and(|due| now < due) {
            return false;
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Types {
            event_types: Vec<String>,
        }
        let names = client.text(&format!("{SERVICE}/types")).and_then(|json| Ok(serde_json::from_str::<Types>(&json)?.event_types));
        self.due = Some(now + if names.is_ok() { OFTEN } else { RETRY });
        let Ok(names) = names else { return false };
        let added = kinds::unknown(names);
        let more = added != self.added && !added.is_empty();
        self.added = added;
        more
    }
}

/// The list in an answer, or `None` when there is none to go by, and how long to wait before the next try.
fn hear(answer: Result<String>, connection: &mut Connection, source: Source) -> (Option<List>, Duration) {
    match answer.and_then(|json| read(&json)) {
        Ok(list) => {
            connection.worked();
            (Some(list), source.poll())
        }
        Err(error) => {
            eprintln!("warnings: {error}");
            (None, connection.failed().min(source.poll()))
        }
    }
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

/// The alerts in force, the most pressing first.
#[derive(Debug, Default)]
pub struct List {
    pub warnings: Vec<Warning>,
    /// Some alerts couldn't be read, so finding none somewhere is not an all-clear.
    pub incomplete: bool,
    pub drawn: Vec<Drawn>,
}

/// Everywhere one kind of warning is in force, or is to be, joined so that no border shows inside it.
#[derive(Debug, PartialEq)]
pub struct Drawn {
    pub event: String,
    pub kind: Kind,
    /// It has yet to start.
    pub ahead: bool,
    pub area: Area,
}

/// How the answers to one of the two requests are coming.
#[derive(Default)]
pub struct Heard {
    pub link: Link,
    /// Some of the alerts in the last list couldn't be read.
    pub incomplete: bool,
    /// When the last list was asked for, in Unix milliseconds.
    pub at_ms: Option<i64>,
    /// Has the feed ask again.
    pub feed: Option<Sender<Ask>>,
}

/// The alerts as they were last heard, and how far they can be trusted.
#[derive(Default)]
pub struct Warnings {
    pub list: Arc<Vec<Warning>>,
    /// The other warnings, as they're drawn.
    pub drawn: Arc<Vec<Drawn>>,
    pub storms: Heard,
    pub others: Heard,
}

impl Warnings {
    /// Takes the answer to what was asked at `asked_ms`. The last list stays while a new one can't be had.
    pub fn hear(&mut self, source: Source, asked_ms: i64, answer: Option<List>) {
        let heard = self.heard_mut(source);
        let Some(List { warnings, incomplete, drawn }) = answer else {
            heard.link = Link::Offline;
            return;
        };
        (heard.link, heard.incomplete, heard.at_ms) = (Link::Live, incomplete, Some(asked_ms));
        // A list keeps to what it was asked for, so that neither can lose or repeat what the other holds.
        let (warnings, kept) =
            (warnings.into_iter().filter(|w| w.kind.source() == source).collect::<Vec<_>>(), self.list.iter().filter(|w| w.kind.source() != source));
        if !self.list.iter().filter(|w| w.kind.source() == source).eq(&warnings) {
            let mut list: Vec<Warning> = kept.cloned().chain(warnings).collect();
            sort(&mut list);
            self.list = Arc::new(list);
        }
        if source == Source::Others && drawn != *self.drawn {
            self.drawn = Arc::new(drawn);
        }
    }

    pub fn heard(&self, source: Source) -> &Heard {
        match source {
            Source::Storms => &self.storms,
            Source::Others => &self.others,
        }
    }

    fn heard_mut(&mut self, source: Source) -> &mut Heard {
        match source {
            Source::Storms => &mut self.storms,
            Source::Others => &mut self.others,
        }
    }

    /// Whether the list as a whole is up to date. While only the others can't be had it is, but not complete.
    pub fn link(&self) -> Link {
        match (self.storms.link, self.others.link) {
            (Link::Live, Link::Offline) => Link::Live,
            (Link::Live, others) => others,
            (storms, _) => storms,
        }
    }

    /// Something in force may be missing from a list that's otherwise up to date.
    pub fn is_incomplete(&self) -> bool {
        self.storms.incomplete || self.others.incomplete || self.others.link == Link::Offline
    }

    /// Finding no warning is an all-clear.
    pub fn is_whole(&self) -> bool {
        self.link() == Link::Live && !self.is_incomplete()
    }

    /// Alerts of this kind are up to date.
    pub fn is_live(&self, kind: Kind) -> bool {
        self.heard(kind.source()).link == Link::Live
    }

    /// Neither list, or only one, has come since launch.
    pub fn is_loading(&self) -> bool {
        self.link() == Link::Connecting && [&self.storms, &self.others].iter().any(|h| h.link != Link::Live && h.at_ms.is_none())
    }

    pub fn links(&mut self) -> [&mut Link; 2] {
        [&mut self.storms.link, &mut self.others.link]
    }

    /// Stops calling them live once they're overdue, whatever has become of their feeds.
    pub fn doubt(&mut self, now_ms: i64) {
        for source in [Source::Storms, Source::Others] {
            let heard = self.heard_mut(source);
            if heard.link == Link::Live && heard.at_ms.is_some_and(|at| source.is_overdue(at, now_ms)) {
                heard.link = Link::Offline;
            }
        }
    }

    pub fn ask_again(&self) {
        for feed in [&self.storms.feed, &self.others.feed].into_iter().flatten() {
            feed.send(Ask::Now).ok();
        }
    }

    /// Has nothing asked for until [`Self::ask_again`], and claims no longer to know.
    pub fn rest(&mut self) {
        for heard in [&mut self.storms, &mut self.others] {
            heard.link = Link::Connecting;
            if let Some(feed) = &heard.feed {
                feed.send(Ask::Rest).ok();
            }
        }
    }

    /// A list of a scene's or a test's own, as if it had just come.
    pub fn stage(&mut self, mut list: Vec<Warning>) {
        sort(&mut list);
        (self.drawn, self.list) = (Arc::new(drawn(&list, Timestamp::now())), Arc::new(list));
        self.links().into_iter().for_each(|link| *link = Link::Live);
    }
}

impl State {
    pub fn selected_warning(&self) -> Option<&Warning> {
        self.warnings.list.iter().find(|w| Some(&w.key) == self.selected.as_ref())
    }

    pub fn select(&mut self, key: &str) {
        let Some(warning) = self.warnings.list.iter().find(|w| w.key == key) else { return };
        let shape = warning.bounds().zip(warning.center());
        self.close_cards();
        self.selected = Some(key.into());
        self.list_open = true;
        // A phone shows one sheet at a time, and this is the one that's wanted.
        if ui::on_a_phone() {
            self.open = None;
            self.tend_week();
        }
        // Without a shape there's nowhere to go: its details open where the map is.
        let Some(((min, max), center)) = shape else { return };
        let radius = ((max.x - min.x).max(max.y - min.y) / center.per_metre()).max(70_000.0);
        // Watch it from a radar that sees it well.
        let away = |site: &geo::Site| geo::distance_bearing(site.at, center).0;
        let nearest = geo::nearest_site(center);
        // Far out at sea there is none, and the one on show may as well stay.
        if away(self.site) > self.site.reach_m().min(150_000.0) && away(nearest) < RANGE_M {
            self.follow(nearest);
        }
        let mut to = Camera::around(center, radius, self.size);
        // Centre it in the part of the map the list leaves clear. Halves make room for the list.
        if !self.is_split() {
            let [right, down] = ui::clear_of_list(self);
            to.pan(right, down);
        }
        self.fly(to);
    }

    /// Shows or hides the watches that cover none of the user's places, closing any that's open.
    pub fn show_elsewhere(&mut self, open: bool) {
        self.elsewhere_open = open;
        let watched = self.watched();
        if !open && panel::sections(self.warnings.list.iter(), &watched).watches.iter().any(|w| Some(&w.key) == self.selected.as_ref()) {
            self.selected = None;
        }
    }

    /// Shows or hides the warnings of one kind, when there are too many to list at once, closing any that's open.
    pub fn show_group(&mut self, event: &str, open: bool) {
        self.open_groups.retain(|e| e != event);
        if open {
            self.open_groups.push(event.to_owned());
        } else if self.selected_warning().is_some_and(|w| w.event == event) {
            self.selected = None;
        }
    }

    /// Whether the map draws an alert. Watches are only listed.
    pub fn is_on_map(&self, warning: &Warning) -> bool {
        match warning.kind {
            kind if kind.is_other() => self.are_others_on_map(&warning.event),
            _ => !warning.rings.is_empty(),
        }
    }

    /// Whether the map draws the other warnings with this name.
    pub fn are_others_on_map(&self, event: &str) -> bool {
        self.layers.warnings && !self.is_drawn_as_coast(event)
    }

    /// Hurricane tracks come with the coasts under tropical warnings, in the Hurricane Center's colours. The same coast in
    /// two colours would say two things.
    pub fn is_drawn_as_coast(&self, event: &str) -> bool {
        matches!(event, "Hurricane Warning" | "Typhoon Warning" | "Tropical Storm Warning") && self.shown_hurricanes().iter().any(|h| h.marks_warned_coasts())
    }

    /// The other warning whose details are open, whose outline shows even while the rest are off the map.
    pub fn chosen_other(&self) -> Option<&Warning> {
        self.selected_warning().filter(|w| w.kind.is_other() && !self.is_drawn_as_coast(&w.event))
    }

    /// Takes the alerts asked for at `asked_ms`, or that they couldn't be had. An answer that sat through a
    /// sleep is dropped: it's old, and the feed asks again on waking.
    pub fn hear_alerts(&mut self, source: Source, asked_ms: i64, answer: Option<List>) {
        if source.is_overdue(asked_ms, now_ms()) {
            return;
        }
        self.warnings.hear(source, asked_ms, answer);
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
        // Each feed notices if the other has stopped.
        self.warnings.doubt(now_ms());
        self.tell_watch();
    }

    /// Takes a list of every kind that was asked for just now, with nothing missing.
    pub fn hear_warnings(&mut self, warnings: Option<Vec<Warning>>) {
        for source in [Source::Storms, Source::Others] {
            let list = warnings.as_ref().map(|all| List { warnings: all.clone(), drawn: drawn(all, Timestamp::now()), incomplete: false });
            self.hear_alerts(source, now_ms(), list);
        }
    }
}

/// The most pressing first, and of each kind the first to end.
fn sort(warnings: &mut [Warning]) {
    warnings.sort_by_cached_key(|w| (kinds::rank(&w.event, w.kind), w.expires, w.key.clone()));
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

/// The other warnings as they're drawn, the most pressing first.
fn drawn(warnings: &[Warning], now: Timestamp) -> Vec<Drawn> {
    let is_ahead = |w: &Warning| w.still_to_start(now).is_some();
    let parts: Vec<&Warning> = warnings.iter().filter(|w| w.kind.is_other()).flat_map(Warning::parts).collect();
    let mut drawn: Vec<Drawn> = Vec::new();
    for w in &parts {
        if drawn.iter().all(|d| (d.event.as_str(), d.ahead) != (w.event.as_str(), is_ahead(w))) {
            let same = parts.iter().filter(|o| (&o.event, is_ahead(o)) == (&w.event, is_ahead(w))).copied();
            drawn.push(Drawn { event: w.event.clone(), kind: w.kind, ahead: is_ahead(w), area: ground(same) });
        }
    }
    drawn
}

/// The ground under some parts of warnings: the shapes of those that have one, and the zones that the rest name.
fn ground<'a>(parts: impl Iterator<Item = &'a Warning>) -> Area {
    let parts: Vec<&Warning> = parts.collect();
    let mut area = Area::of(parts.iter().filter(|p| p.rings.is_empty()).flat_map(|p| p.zones.iter().map(String::as_str)));
    parts.iter().flat_map(|p| &p.rings).for_each(|ring| area.include(ring));
    area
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

/// An office sends a warning as several alerts under one key when its parts start or end at different times, or when it
/// has different things to say about them. Joins them, so that it's listed, counted and told of once.
fn join_segments(mut segments: Vec<Warning>) -> Vec<Warning> {
    segments.sort_by(|a, b| (&a.key, a.starts, a.expires, &a.zones).cmp(&(&b.key, b.starts, b.expires, &b.zones)));
    let whole = |segments: &[Warning]| {
        let mut parts: Vec<Warning> = Vec::new();
        for segment in segments {
            let same = |p: &&mut Warning| (p.starts, p.expires, &p.body) == (segment.starts, segment.expires, &segment.body);
            match parts.iter_mut().find(same) {
                Some(part) => part.absorb(segment),
                None => parts.push(segment.clone()),
            }
        }
        let mut whole = parts[0].clone();
        parts[1..].iter().for_each(|part| whole.absorb(part));
        whole.parts = if parts.len() > 1 { parts } else { Vec::new() };
        whole.area = Arc::new(ground(whole.parts().iter()));
        whole
    };
    segments.chunk_by(|a, b| a.key == b.key).map(whole).collect()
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

fn warning(feature: Feature) -> Option<Warning> {
    let p = feature.properties;
    let kind = Kind::of(&p.event, &p.urgency)?;
    let vtec = &p.parameters.vtec;
    if p.status.as_ref().is_some_and(|status| status != "Actual") || (!vtec.is_empty() && vtec.iter().all(|v| v.trim_start_matches('/').starts_with("T."))) {
        return None;
    }
    // Word that an alert has ended is itself sent as an alert, and outlasts it.
    if p.message_type.as_deref() == Some("Cancel") || (!vtec.is_empty() && vtec.iter().all(|v| is_over(v))) {
        return None;
    }
    let mut zones: Vec<String> = p.affected_zones.iter().filter_map(|link| zones::linked(link)).collect();
    // The codes alone don't say which map they're on, so a fire weather zone's would name other ground.
    let bare = p.geocode.ugc.into_iter().filter(|code| !zones.iter().any(|z| z.ends_with(code.as_str())));
    let prefix = if p.event == "Red Flag Warning" { zones::FIRE } else { "" };
    let bare: Vec<String> = bare.map(|code| format!("{prefix}{code}")).collect();
    zones.extend(bare);
    zones.sort();
    zones.dedup();
    let moving = p.parameters.event_motion_description.first();
    let motion = moving.and_then(|m| motion(m));
    // One alert can both end an old event and start another.
    let current = vtec.iter().find(|v| !is_over(v));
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

/// Real warnings of many slow kinds from 27 December 2026, trimmed, with a few alerts that aren't warnings.
#[cfg(test)]
pub const WARNINGS: &str = include_str!("../assets/example-warnings.json");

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
        format!(
            r#"{{"geometry":{geometry},"properties":{{"id":"urn:oid:{vtec}","areaDesc":"Coffee, GA","event":"{event}","expires":"2026-12-23T19:00:00-05:00",
            "affectedZones":["https://api.weather.gov/zones/county/GAC069"],"parameters":{{"VTEC":["/O.{vtec}.000000T0000Z-261224T0000Z/"]}}{more}}}}}"#
        )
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
    fn a_failure_is_never_an_empty_list_and_is_tried_again_within_a_poll() {
        let mut connection = Connection::new();
        let mut hear = |answer: Result<&str>| {
            let (list, pause) = hear(answer.map(str::to_owned), &mut connection, Source::Storms);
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
        let json = alert("Tornado Watch", "null", "NEW.KJAX.TO.A.0740", r#","geocode":{"UGC":["GAC001"]}"#)
            .replace(r#""affectedZones":["https://api.weather.gov/zones/county/GAC069"],"#, "");
        assert_eq!(list(&[json]).unwrap()[0].zones, ["GAC001"]);
    }

    #[test]
    fn an_alert_without_a_shape_opens_without_moving_the_map() {
        let mut s = State::new();
        s.size = [1280.0, 820.0];
        s.warnings.stage(examples());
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

    fn with<'a>(warnings: &'a [Warning], key: &str) -> &'a Warning {
        warnings.iter().find(|w| w.key == key).unwrap_or_else(|| panic!("no {key}"))
    }

    fn living(zones: &[&str]) -> Place {
        Place { zones: zones.iter().map(|z| z.to_string()).collect(), ..Place::new("Home", Point::from_lat_lon(0.0, 0.0)) }
    }

    fn when(text: &str) -> Timestamp {
        text.parse().unwrap()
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
    fn a_warning_issued_ahead_says_when_it_starts() {
        let w = parse(WARNINGS).unwrap();
        let wind = with(&w, "KBOX.HW.W.0009");
        assert_eq!(wind.still_to_start(when("2026-12-27T18:00:00Z")), Some(when("2026-12-28T15:00:00Z")));
        assert_eq!(wind.still_to_start(when("2026-12-28T15:00:00Z")), None);
        let now = |text: &str| when(text).to_zoned(jiff::tz::TimeZone::UTC);
        assert_eq!(panel::remaining(wind, &now("2026-12-27T18:00:00Z")), "Starts Mon 3:00 PM");
        assert_eq!(panel::remaining(wind, &now("2026-12-28T16:00:00Z")), "Until Tue 3:00 AM");
        let ahead = |text: &str| drawn(&w, when(text)).iter().filter(|d| d.event == "High Wind Warning").map(|d| d.ahead).collect::<Vec<_>>();
        assert_eq!((ahead("2026-12-27T18:00:00Z").len(), ahead("2026-12-28T15:30:00Z")), (2, vec![false]), "the one in Wyoming has begun");
    }

    #[test]
    fn a_flood_with_no_end_set_lasts_until_further_notice() {
        let w = parse(WARNINGS).unwrap();
        let now = when("2026-12-27T18:00:00Z").to_zoned(jiff::tz::TimeZone::UTC);
        assert_eq!(panel::remaining(with(&w, "KTAE.FL.W.0023"), &now), "Until further notice");
        assert_eq!(panel::remaining(with(&w, "KPHI.FA.W.0051"), &now), "Until 9:45 PM");
    }

    #[test]
    fn a_place_is_matched_by_the_kind_of_zone_each_warning_names() {
        let w = parse(WARNINGS).unwrap();
        let at = |zones: &[&str]| w.iter().filter(|w| w.rings.is_empty() && w.covers(&living(zones))).map(|w| w.event.as_str()).collect::<Vec<_>>();
        assert_eq!(at(&["VAC015", "VAZ025", "fire/VAZ025"]), ["Winter Storm Warning"]);
        assert_eq!(at(&["ANZ633"]), ["Gale Warning"]);
        // A fire weather zone can have the code of a forecast zone somewhere else.
        assert_eq!(at(&["HIC001", "HIZ054", "fire/HIZ341"]), ["Red Flag Warning"]);
        assert_eq!(at(&["HIC001", "HIZ341", "fire/HIZ054"]), [""; 0]);
        // A place whose county is all that's known isn't clear.
        let snow = with(&w, "KLWX.WS.W.0004");
        assert!(!snow.covers(&living(&["VAC015"])) && snow.may_cover(&living(&["VAC015"])));
        assert!(!snow.may_cover(&living(&["VAC540", "VAZ037", "fire/VAZ037"])));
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
    fn a_warning_the_service_adds_is_listed_and_a_test_is_not() {
        let one = |event: &str, vtec: &str, more: &str| list(&[alert(event, "null", vtec, more)]).unwrap().len();
        assert_eq!(one("Meteotsunami Warning", "NEW.KBUF.MT.W.0001", ""), 1);
        assert_eq!(one("Gale Warning", "NEW.KBUF.GL.W.0001", r#","status":"Test""#), 0);
        assert!(list(&[alert("Gale Warning", "null", "NEW.KBUF.GL.W.0001", "").replace("/O.", "/T.")]).unwrap().is_empty());
        let url = address(Source::Others, &["Meteotsunami Warning".to_owned()]);
        assert!(url.contains("Gale%20Warning") && url.ends_with("Meteotsunami%20Warning") && !url.contains("Tornado"));
        assert!(
            address(Source::Storms, &[])
                .ends_with("event=Tornado%20Warning,Severe%20Thunderstorm%20Warning,Flash%20Flood%20Warning,Tornado%20Watch,Severe%20Thunderstorm%20Watch")
        );
    }

    #[test]
    fn an_answer_with_more_to_come_is_incomplete() {
        let more = |pagination: &str| read(&format!(r#"{{"features":[]{pagination}}}"#)).unwrap().incomplete;
        assert!(!more("") && more(r#","pagination":{"next":"https://api.weather.gov/alerts?cursor=x"}"#));
    }

    #[test]
    fn neither_answer_loses_or_repeats_what_the_other_holds() {
        let mut heard = Warnings::default();
        heard.hear(Source::Storms, 0, read(EXAMPLES).ok());
        assert_eq!((heard.list.len(), heard.link(), heard.is_loading()), (6, Link::Connecting, true));
        heard.hear(Source::Others, 0, read(WARNINGS).ok());
        assert_eq!((heard.list.len(), heard.is_whole()), (20, true));
        assert!(heard.list.is_sorted_by_key(|w| kinds::rank(&w.event, w.kind)));
        heard.hear(Source::Storms, 0, Some(List::default()));
        assert_eq!(heard.list.len(), 14);
        heard.hear(Source::Others, 0, None);
        assert_eq!((heard.list.len(), heard.link(), heard.is_incomplete()), (14, Link::Live, true), "the last answer stays");
        let before = heard.list.clone();
        heard.hear(Source::Others, 0, read(WARNINGS).ok());
        assert!(Arc::ptr_eq(&before, &heard.list), "and what hasn't changed isn't made again");
    }

    #[test]
    fn turning_the_other_warnings_off_takes_them_off_the_map_but_not_from_what_is_watched() {
        let mut s = State::new();
        s.warnings.stage(parse(WARNINGS).unwrap());
        assert!(s.warnings.list.iter().all(|w| s.is_on_map(w)));
        s.layers.warnings = false;
        assert!(!s.warnings.list.iter().any(|w| s.is_on_map(w)));
        assert_eq!(s.warnings.list.len(), 14);
        s.select("KLWX.WS.W.0004");
        assert!(s.chosen_other().is_some(), "the one being read shows where it is");
    }

    #[test]
    fn a_coast_the_hurricane_tracks_mark_is_not_drawn_twice() {
        let mut s = State::new();
        s.warnings.stage(
            list(&[alert("Hurricane Warning", "null", "NEW.KTBW.HU.W.1014", ""), alert("Storm Surge Warning", "null", "NEW.KTBW.SS.W.1014", "")]).unwrap(),
        );
        let shown = |s: &State| s.warnings.drawn.iter().filter(|d| s.are_others_on_map(&d.event)).map(|d| d.event.clone()).collect::<Vec<_>>();
        assert_eq!(shown(&s), ["Hurricane Warning", "Storm Surge Warning"]);
        s.show_two_hurricanes();
        assert_eq!(shown(&s), ["Storm Surge Warning"], "the Hurricane Center's coasts don't show surge");
        s.layers.hurricanes = false;
        assert_eq!(shown(&s).len(), 2, "without the tracks the coast needs its own");
    }

    /// Prints how many there were. What the app lists is checked against the service's whole list, read on its own.
    #[test]
    #[ignore = "asks the Weather Service"]
    fn every_warning_in_force_is_listed() {
        let client = Client::unnamed();
        let mut names = Names::default();
        names.learn(&client, Instant::now());
        assert_eq!(names.added, [""; 0], "the service has kinds of warning that aren't in the table");
        let answers = [Source::Storms, Source::Others].map(|source| ask(&client, source, &names.added).unwrap());
        let whole = String::from_utf8(client.bytes_while(&format!("{SERVICE}/active?status=actual"), || true).unwrap().unwrap()).unwrap();
        let took = Instant::now();
        let lists = answers.map(|json| read(&json).unwrap());
        let took = took.elapsed();
        assert!(lists.iter().all(|l| !l.incomplete));
        let listed: Vec<&Warning> = lists.iter().flat_map(|l| &l.warnings).collect();

        let whole: Value = serde_json::from_str(&whole).unwrap();
        let text = |f: &Value, field: &str| f["properties"][field].as_str().unwrap_or_default().to_owned();
        let codes = |f: &Value| {
            f["properties"]["parameters"]["VTEC"].as_array().map_or_else(Vec::new, |all| all.iter().map(|v| v.as_str().unwrap().to_owned()).collect::<Vec<_>>())
        };
        let ended = |f: &Value| {
            text(f, "messageType") == "Cancel" || !codes(f).is_empty() && codes(f).iter().all(|v| [".CAN.", ".EXP.", ".UPG."].iter().any(|end| v.contains(end)))
        };
        let ours = |event: &str| event.contains("Warning") || event.contains("Evacuation") || event == "Tornado Watch" || event == "Severe Thunderstorm Watch";
        let all = whole["features"].as_array().unwrap();
        let sent: Vec<&Value> = all.iter().filter(|f| ours(&text(f, "event")) && !ended(f)).collect();
        let is_listed = |f: &&&Value| {
            let ugc: Vec<&str> = f["properties"]["geocode"]["UGC"].as_array().unwrap().iter().map(|c| c.as_str().unwrap()).collect();
            listed.iter().any(|w| w.event == text(f, "event") && ugc.iter().all(|c| w.zones.iter().any(|z| z.ends_with(c))))
        };
        let missing: Vec<String> = sent.iter().filter(|f| !is_listed(f)).map(|f| format!("{} {}", text(f, "event"), text(f, "areaDesc"))).collect();
        let extra: Vec<&str> = listed.iter().filter(|w| !sent.iter().any(|f| text(f, "event") == w.event)).map(|w| w.key.as_str()).collect();
        let undrawn: usize = listed.iter().map(|w| w.area.missing).sum();
        println!(
            "{} alerts in all, {} of them ours, in {} warnings; {} missing, {} extra; {undrawn} zones not on the map; read in {took:?}",
            all.len(),
            sent.len(),
            listed.len(),
            missing.len(),
            extra.len()
        );
        assert!(missing.is_empty() && extra.is_empty(), "missing {missing:?}, extra {extra:?}");
    }
}
