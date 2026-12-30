//! Every National Weather Service warning in force, and tornado and severe thunderstorm watches.
//!
//! They come from two requests: a short one for tornadoes, severe thunderstorms and flash floods every 20 seconds, and
//! a long one for every other warning each minute, which the first never waits for. Finding none is an all-clear only
//! while both are answered.

mod feed;
mod read;

use std::sync::Arc;
use std::sync::mpsc::Sender;
use std::time::Duration;

use jiff::Timestamp;

use crate::areas::{self, Area};
use crate::geo::{self, Camera, Point, RANGE_M};
use crate::kinds;
use crate::places::Place;
use crate::recovery::now_ms;
use crate::track::{self, Track};
use crate::{Link, State, panel, ui, zones};

pub use crate::kinds::{Kind, Source};
pub use feed::{Ask, start};
#[cfg(test)]
pub use read::{WARNINGS, read};
pub use read::{examples, parse};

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

impl Source {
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
            let is_crossed = |(a, b): &(&Point, &Point)| (a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x;
            areas::sides(ring).filter(is_crossed).count() % 2 == 1
        })
    }

    /// How many metres it is from a point to the nearest edge of its shape, and the way there in degrees. Meant for what's within a
    /// few hours' drive, over which the map is as good as flat. `None` without a shape.
    pub fn way_from(&self, p: Point) -> Option<(f64, f64)> {
        let metres = 1.0 / p.per_metre();
        let flat = |corner: &Point| [(corner.x - p.x) * metres, (p.y - corner.y) * metres];
        let nearest = |ring: &Vec<Point>| track::nearest_on(&ring.iter().chain(ring.first()).map(flat).collect::<Vec<_>>());
        let ways = self.rings.iter().map(nearest).map(|[east, north]| (east.hypot(north), geo::bearing(east, north)));
        ways.min_by(|a, b| a.0.total_cmp(&b.0))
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
        let warnings: Vec<Warning> = warnings.into_iter().filter(|w| w.kind.source() == source).collect();
        let (had, others): (Vec<&Warning>, Vec<&Warning>) = self.list.iter().partition(|w| w.kind.source() == source);
        if !had.into_iter().eq(&warnings) {
            let mut list: Vec<Warning> = others.into_iter().cloned().chain(warnings).collect();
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
        for source in Source::ALL {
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
        for source in Source::ALL {
            let list = warnings.as_ref().map(|all| List { warnings: all.clone(), drawn: drawn(all, Timestamp::now()), incomplete: false });
            self.hear_alerts(source, now_ms(), list);
        }
    }
}

/// The most pressing first, and of each kind the first to end.
fn sort(warnings: &mut [Warning]) {
    warnings.sort_by_cached_key(|w| (kinds::rank(&w.event, w.kind), w.expires, w.key.clone()));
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

#[cfg(test)]
mod tests {
    use super::read::EXAMPLES;
    use super::*;
    use crate::net::Result;

    pub const JSON: &str = r#"{"features":[
      {"geometry":null,"properties":{"id":"z","areaDesc":"X","event":"Wind Advisory","expires":"2026-12-23T14:00:00-06:00"}},
      {"geometry":{"type":"Polygon","coordinates":[[[-88,37],[-87,37],[-87,38],[-88,37]]]},
       "properties":{"id":"a","areaDesc":"Ware, GA","event":"Severe Thunderstorm Warning","expires":"2026-12-23T15:30:00-05:00",
        "parameters":{"maxWindGust":["60 MPH"],"maxHailSize":["0.00"],"tornadoDetection":["POSSIBLE"],"eventMotionDescription":["2026-12-23T20:27:00-00:00...storm...270DEG...35KT...36.69,-87.4"],"VTEC":["/O.NEW.KJAX.SV.W.0278.261223T1939Z-261223T2030Z/"]}}},
      {"geometry":{"type":"Polygon","coordinates":[[[-88,37],[-87,37],[-87,38],[-88,37]]]},
       "properties":{"id":"b","areaDesc":"Hopkins, KY","event":"Tornado Warning","expires":"2026-12-23T14:00:00-06:00","ends":"2026-12-23T14:05:00-06:00",
        "description":"TORPAH\n\nAt 141 PM CST, a storm\nwas located.\n\nHAZARD...Tornado."}}]}"#;

    /// Douglas, Georgia: in Coffee County, and in the examples' flash flood and thunderstorm warnings.
    pub fn douglas(zones: &[&str]) -> Place {
        Place { zones: zones.iter().map(|z| z.to_string()).collect(), ..Place::new("Douglas", Point::from_lat_lon(31.45, -82.885)) }
    }

    pub fn of(warnings: &[Warning], kind: Kind) -> &Warning {
        warnings.iter().find(|w| w.kind == kind).unwrap()
    }

    /// One alert, given the fields that vary.
    pub fn alert(event: &str, geometry: &str, vtec: &str, more: &str) -> String {
        format!(
            r#"{{"geometry":{geometry},"properties":{{"id":"urn:oid:{vtec}","areaDesc":"Coffee, GA","event":"{event}","expires":"2026-12-23T19:00:00-05:00",
            "affectedZones":["https://api.weather.gov/zones/county/GAC069"],"parameters":{{"VTEC":["/O.{vtec}.000000T0000Z-261224T0000Z/"]}}{more}}}}}"#
        )
    }

    pub fn list(alerts: &[String]) -> Result<Vec<Warning>> {
        parse(&format!(r#"{{"features":[{}]}}"#, alerts.join(",")))
    }

    pub fn with<'a>(warnings: &'a [Warning], key: &str) -> &'a Warning {
        warnings.iter().find(|w| w.key == key).unwrap_or_else(|| panic!("no {key}"))
    }

    pub fn living(zones: &[&str]) -> Place {
        Place { zones: zones.iter().map(|z| z.to_string()).collect(), ..Place::new("Home", Point::from_lat_lon(0.0, 0.0)) }
    }

    pub fn when(text: &str) -> Timestamp {
        text.parse().unwrap()
    }

    #[test]
    fn a_point_is_inside_only_its_side_of_the_hypotenuse() {
        let w = &parse(JSON).unwrap()[0];
        assert!(w.contains(Point::from_lat_lon(37.2, -87.2)));
        assert!(!w.contains(Point::from_lat_lon(37.8, -87.8)));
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
    fn the_way_to_a_warning_is_to_the_nearest_part_of_its_edge() {
        let w = &parse(JSON).unwrap()[0];
        // Its south side runs along 37 north, from 88 to 87 west.
        let (metres, bearing) = w.way_from(Point::from_lat_lon(36.8, -87.4)).unwrap();
        assert!((metres - 22_240.0).abs() < 150.0 && geo::direction_word(bearing) == "north", "{metres} {bearing}");
        let (metres, bearing) = w.way_from(Point::from_lat_lon(37.5, -86.5)).unwrap();
        assert!((metres - 44_110.0).abs() < 300.0 && geo::direction_word(bearing) == "west", "{metres} {bearing}");
        let shapeless = Warning { rings: Vec::new(), ..w.clone() };
        assert_eq!(shapeless.way_from(Point::from_lat_lon(37.5, -86.5)), None);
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
}
