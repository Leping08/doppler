//! What the warnings list and its button say: which alerts are at the user's places, and what has
//! and hasn't been checked.
//!
//! Doppler doesn't have every watch, and no advisories, so nothing here may say there are none.

use jiff::{Timestamp, Zoned};

use crate::alerts::{Kind, Warning, Warnings};
use crate::kinds;
use crate::layers::Layer;
use crate::places::Place;
use crate::units::{self, Units};
use crate::{Link, State, geo};

const MILE_M: f64 = 1609.344;
/// A warning this close to a place can matter there though it doesn't cover it: a storm goes this far in an hour.
const NEAR_M: f64 = 50.0 * MILE_M;

/// What the list and its button are of: every alert heard, or with the other warnings turned off, only those that stand out
/// and those at the user's places.
pub struct Listed<'a> {
    heard: &'a Warnings,
    pub alerts: Vec<&'a Warning>,
    /// The others are turned off, so that finding none says nothing of them.
    pub others_off: bool,
    /// Which places can't be checked yet.
    pub unchecked: Option<String>,
}

impl<'a> Listed<'a> {
    #[cfg(test)]
    fn all(heard: &'a Warnings) -> Self {
        Self { heard, alerts: heard.list.iter().collect(), others_off: false, unchecked: None }
    }
}

impl State {
    pub fn listed(&self) -> Listed<'_> {
        let (watched, others_off) = (self.watched(), !self.is_layer_on(Layer::Warnings));
        // One that's being read stays, wherever it is.
        let is_read = |w: &Warning| self.list_open && Some(&w.key) == self.selected.as_ref();
        let shows = |w: &&Warning| !others_off || !w.kind.is_other() || is_read(w) || watched.iter().any(|place| w.covers(place));
        Listed {
            heard: &self.warnings,
            alerts: self.warnings.list.iter().filter(shows).collect(),
            others_off,
            unchecked: unchecked_note(&self.warnings.list, &watched),
        }
    }
}

/// The list's parts, in order. Each alert is in one of them, the most pressing first.
#[derive(Default)]
pub struct Sections<'a> {
    /// Alerts in force at the user's places, with the names of those places.
    pub yours: Vec<Yours<'a>>,
    /// Tornadoes, severe thunderstorms and flash floods.
    pub urgent: Vec<&'a Warning>,
    pub watches: Vec<&'a Warning>,
    /// The other warnings, on land and then at sea.
    pub land: Vec<Group<'a>>,
    pub sea: Vec<Group<'a>>,
}

pub struct Yours<'a> {
    pub warning: &'a Warning,
    /// The part of it the places are in, which has its own times.
    pub part: &'a Warning,
    pub places: String,
}

/// Every warning with one name.
pub struct Group<'a> {
    pub event: &'a str,
    pub warnings: Vec<&'a Warning>,
}

impl Group<'_> {
    /// There are too many to list without being asked: on a windy day there are a hundred gale warnings.
    pub fn is_long(&self) -> bool {
        self.warnings.len() > 3
    }
}

pub fn sections<'a>(warnings: impl IntoIterator<Item = &'a Warning>, watched: &[Place]) -> Sections<'a> {
    let mut parts = Sections::default();
    for w in warnings {
        let covered: Vec<&Place> = watched.iter().filter(|p| w.covers(p)).collect();
        if !covered.is_empty() {
            let places = covered.iter().map(|p| p.name.as_str()).collect::<Vec<_>>().join(", ");
            parts.yours.push(Yours { warning: w, part: w.at(&covered), places });
        } else if w.kind.is_urgent() {
            parts.urgent.push(w);
        } else if w.kind.is_watch() {
            parts.watches.push(w);
        } else {
            let groups = if w.kind.is_at_sea() { &mut parts.sea } else { &mut parts.land };
            match groups.last_mut().filter(|g| g.event == w.event) {
                Some(group) => group.warnings.push(w),
                None => groups.push(Group { event: &w.event, warnings: vec![w] }),
            }
        }
    }
    parts
}

/// A warning that stands out and is near one of the user's places, but covers none.
pub struct Nearby<'a> {
    pub warning: &'a Warning,
    place: &'a Place,
    metres: f64,
    bearing: f64,
}

impl Nearby<'_> {
    /// Such as "12 mi west of Home".
    pub fn whence(&self, units: Units) -> String {
        let away = units.rough_distance(self.metres.max(MILE_M));
        format!("{away} {} of {}", geo::direction_word(self.bearing), self.place.name_in_words())
    }
}

/// Those of the `urgent` that are near one of the user's places, the most serious first and then the nearest.
pub fn nearby<'a>(urgent: &[&'a Warning], watched: &'a [Place]) -> Vec<Nearby<'a>> {
    let mut near: Vec<Nearby> = urgent.iter().filter_map(|warning| nearest_place(warning, watched)).filter(|near| near.metres <= NEAR_M).collect();
    near.sort_by(|a, b| a.warning.kind.cmp(&b.warning.kind).then(a.metres.total_cmp(&b.metres)));
    near
}

fn nearest_place<'a>(warning: &'a Warning, watched: &'a [Place]) -> Option<Nearby<'a>> {
    let ways = watched.iter().filter_map(|place| warning.way_from(place.at()).map(|(metres, bearing)| Nearby { warning, place, metres, bearing }));
    ways.min_by(|a, b| a.metres.total_cmp(&b.metres))
}

/// How many there are of a kind, or of all that don't stand out, as `None`.
type Count = (Option<Kind>, usize);

/// How many are in force of each of the kinds that stand out, then of all the others, as `None`. Those with none are left
/// out, and a watch counts once however many offices repeat it.
pub fn counts<'a>(warnings: impl IntoIterator<Item = &'a Warning>) -> Vec<Count> {
    let mut others = 0;
    let mut seen: Vec<(Kind, Option<u32>)> = Vec::new();
    for w in warnings {
        if w.kind.is_other() { others += 1 } else { seen.push((w.kind, w.number())) }
    }
    seen.sort();
    // Alerts without a number are each their own.
    seen.dedup_by(|a, b| a == b && a.1.is_some());
    let counts = seen.chunk_by(|a, b| a.0 == b.0).map(|same| (Some(same[0].0), same.len()));
    counts.chain((others > 0).then_some((None, others))).collect()
}

/// The button's counts, and the words after them. More than two counts leave no room for words in a
/// narrow window, so a list that can't be trusted then gives a total instead. `ahead` says that the map
/// shows a time to come, which the alerts know nothing of. There's nothing to say when all that could be in force is turned off,
/// since "No warnings" would be untrue.
pub fn button(listed: &Listed, ahead: bool) -> Option<(Vec<Count>, String)> {
    let (warnings, list, incomplete) = (listed.heard, &listed.alerts, listed.heard.is_incomplete());
    let counts = counts(list.iter().copied());
    let instead = |words: String| Some((Vec::new(), words));
    let crowded = counts.len() > 2;
    let total = || counts.iter().map(|c| c.1).sum::<usize>();
    let words = match (warnings.link(), list.is_empty()) {
        (Link::Live, true) if listed.others_off && !incomplete && listed.unchecked.is_none() => return None,
        (Link::Live, true) if listed.others_off && !incomplete => "Checking your places",
        (Link::Live, true) if ahead && !incomplete => "No warnings now",
        (Link::Live, false) if ahead && !incomplete => "now",
        // What has come already shows while the rest is on its way.
        (Link::Connecting, _) if warnings.is_loading() && !crowded => "Loading warnings",
        (Link::Connecting, false) if warnings.is_loading() => return instead(format!("Loading, {} so far", total())),
        (Link::Connecting, false) if crowded => return instead(format!("Updating {} alerts", total())),
        (Link::Connecting, _) => "Updating",
        (Link::Offline, true) => "Warnings unavailable",
        (Link::Offline, false) if crowded => return instead(format!("{} alerts not updating", total())),
        (Link::Offline, false) => "Not updating",
        (Link::Live, true) if incomplete => "List incomplete",
        (Link::Live, false) if incomplete && crowded => return instead(format!("{} alerts, incomplete", total())),
        (Link::Live, false) if incomplete => "Incomplete",
        (Link::Live, true) => "No warnings",
        (Link::Live, false) if crowded => "",
        (Link::Live, false) if list.iter().all(|w| w.kind.is_watch()) && total() == 1 => "Watch",
        (Link::Live, false) if list.iter().all(|w| w.kind.is_watch()) => "Watches",
        (Link::Live, false) if total() == 1 => "Warning",
        (Link::Live, false) => "Warnings",
    };
    Some((counts, words.to_owned()))
}

pub fn button_spoken(listed: &Listed, ahead: bool) -> String {
    let (warnings, list, incomplete) = (listed.heard, &listed.alerts, listed.heard.is_incomplete());
    let status = match (warnings.link(), list.is_empty()) {
        (Link::Live, true) if listed.others_off && !incomplete && listed.unchecked.is_some() => "Checking your places for warnings",
        (Link::Live, true) if listed.others_off && !incomplete => "Warnings and watches",
        (Link::Live, true) if ahead && !incomplete => "No warnings now, and no tornado or severe thunderstorm watches",
        (Link::Live, false) if ahead && !incomplete => "Warnings and watches as of now",
        (Link::Connecting, _) if warnings.is_loading() => "Loading warnings and watches",
        (Link::Connecting, _) => "Updating warnings and watches",
        (Link::Offline, true) => "Warnings and watches unavailable",
        (Link::Offline, false) => "Warnings and watches not updating",
        (Link::Live, _) if incomplete => "Warnings and watches, some of which are missing",
        (Link::Live, true) => "No warnings, and no tornado or severe thunderstorm watches",
        (Link::Live, false) => "Warnings and watches",
    };
    let counts = counts(list.iter().copied());
    let alone = counts.len() == 1;
    let several = |n: usize| if n == 1 { "" } else { "s" };
    let words = |(kind, n): Count| match kind {
        Some(Kind::Tornado) => format!("{n} tornado warning{}", several(n)),
        Some(Kind::Severe) => format!("{n} severe thunderstorm warning{}", several(n)),
        Some(Kind::FlashFlood) => format!("{n} flash flood warning{}", several(n)),
        Some(Kind::TornadoWatch) => format!("{n} tornado watch{}", if n == 1 { "" } else { "es" }),
        Some(Kind::SevereWatch) => format!("{n} severe thunderstorm watch{}", if n == 1 { "" } else { "es" }),
        Some(Kind::Pressing(_) | Kind::Slow(_)) | None => format!("{n} {}warning{}", if alone { "" } else { "other " }, several(n)),
    };
    let counts: Vec<String> = counts.into_iter().map(words).collect();
    if counts.is_empty() { status.to_owned() } else { format!("{status}: {}", counts.join(", ")) }
}

/// What to know before trusting the list, and whether it's a cause for doubt.
pub fn trust_note(listed: &Listed, now: &Zoned) -> Option<(String, bool)> {
    let warnings = listed.heard;
    let clock = |ms: i64| units::clock(Timestamp::from_millisecond(ms).unwrap_or_default(), now);
    let (storms, others) = (warnings.storms.at_ms, warnings.others.at_ms);
    // Never let a lost connection read as an all-clear.
    let since = storms.map(|ms| others.map_or(ms, |other| ms.min(other))).map_or_else(String::new, |ms| {
        if listed.alerts.is_empty() {
            format!(" Last checked at {}. There may be new alerts since.", clock(ms))
        } else {
            format!(" These are from {} and may be out of date.", clock(ms))
        }
    });
    Some(match warnings.link() {
        Link::Connecting if warnings.is_loading() && warnings.storms.link == Link::Live => ("Loading the rest of the warnings".to_owned(), false),
        Link::Connecting if warnings.is_loading() => ("Loading warnings and watches".to_owned(), false),
        Link::Connecting => (format!("Checking for new alerts.{since}"), true),
        Link::Offline => (format!("Can\u{2019}t reach the National Weather Service. Trying again.{since}"), true),
        Link::Live if warnings.others.link == Link::Offline => {
            let rest = others.map_or_else(
                || "The other warnings couldn\u{2019}t be loaded.".to_owned(),
                |ms| format!("The other warnings are from {} and may be out of date.", clock(ms)),
            );
            (format!("Tornado, severe thunderstorm and flash flood alerts are up to date. {rest} Trying again."), true)
        }
        Link::Live if warnings.is_incomplete() => {
            ("Doppler couldn\u{2019}t read some of the alerts in force, so this list is incomplete. Check weather.gov.".to_owned(), true)
        }
        Link::Live => (none_note(&listed.alerts, listed.others_off)?.to_owned(), false),
    })
}

/// What a list that is up to date holds none of.
fn none_note(warnings: &[&Warning], others_off: bool) -> Option<&'static str> {
    if others_off && warnings.is_empty() {
        Some("No tornado, severe thunderstorm or flash flood warnings, and no tornado or severe thunderstorm watches.")
    } else if others_off && warnings.iter().all(|w| w.kind.is_watch()) {
        Some("No tornado, severe thunderstorm or flash flood warnings")
    } else if warnings.is_empty() {
        Some("No warnings, and no tornado or severe thunderstorm watches. Other watches and advisories aren\u{2019}t listed here.")
    } else if warnings.iter().all(|w| w.kind.is_watch()) {
        Some("No warnings")
    } else {
        None
    }
}

/// What the list leaves out while the other warnings are turned off, and how to have them back.
pub fn left_out_note(listed: &Listed, has_places: bool) -> Option<String> {
    let except = if has_places { ", except at your places" } else { "" };
    listed.others_off.then(|| format!("Winter, wind and other warnings are turned off{except}. Turn them on in Layers to see them all."))
}

/// What turning the other warnings off does, for their switch.
pub fn switch_note(on: bool) -> &'static str {
    if on { "On the map, in the count and in the list" } else { "Off the map, the count and the list, except at your places" }
}

/// Which places some alerts can't be matched to yet, so that finding none there isn't an all-clear.
pub fn unchecked_note(warnings: &[Warning], watched: &[Place]) -> Option<String> {
    let unsure = |p: &&Place| warnings.iter().any(|w| w.may_cover(p));
    let names: Vec<&str> = watched.iter().filter(unsure).map(|p| p.name.as_str()).collect();
    (!names.is_empty()).then(|| format!("Can\u{2019}t check every warning for {} yet. Trying again.", names.join(", ")))
}

/// The heading over the other watches. They're elsewhere only if every place has been checked.
pub fn watches_heading(watches: &[&Warning], watched: &[Place]) -> String {
    let count: usize = counts(watches.iter().copied()).iter().map(|c| c.1).sum();
    let elsewhere = !watched.is_empty() && !watches.iter().any(|w| watched.iter().any(|p| w.may_cover(p)));
    format!("{count} watch{}{}", if count == 1 { "" } else { "es" }, if elsewhere { " elsewhere" } else { "" })
}

/// The heading over a long group, such as "96 gale warnings".
pub fn group_heading(group: &Group<'_>) -> String {
    format!("{} {}", group.warnings.len(), kinds::plural(group.event).to_lowercase())
}

/// How long is left of a warning, or when it starts.
pub fn remaining(w: &Warning, now: &Zoned) -> String {
    let starts = w.still_to_start(now.timestamp());
    let minutes = (w.expires.as_second() - now.timestamp().as_second()).div_euclid(60);
    match (starts, minutes) {
        (Some(starts), _) => format!("Starts {}", units::clock(starts, now)),
        _ if w.open_ended => "Until further notice".to_owned(),
        (_, ..0) => "Expired".to_owned(),
        (_, 0) => "Expiring".to_owned(),
        (_, 1..60) => format!("{minutes} min left"),
        _ => format!("Until {}", units::clock(w.expires, now)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::alerts::examples;
    use crate::geo::Point;

    fn place(name: &str, zones: &[&str]) -> Place {
        Place { zones: zones.iter().map(|z| z.to_string()).collect(), ..Place::new(name, Point::from_lat_lon(31.45, -82.885)) }
    }

    /// The button with every kind of warning turned on.
    fn said(warnings: &Warnings, ahead: bool) -> (Vec<Count>, String) {
        button(&Listed::all(warnings), ahead).unwrap()
    }

    #[test]
    fn alerts_at_the_users_places_come_first_and_only_once() {
        let all = examples();
        let away = Place { zones: ["LAC003", "LAZ030", "fire/LAZ030"].map(str::to_owned).to_vec(), ..Place::new("Cabin", Point::from_lat_lon(30.65, -92.8)) };
        let parts = sections(&all, &[place("Home", &["GAC069"]), place("School", &["GAC069"]), away]);
        let yours: Vec<_> = parts.yours.iter().map(|y| (y.warning.kind, y.places.as_str())).collect();
        let both = "Home, School";
        assert_eq!(yours, [(Kind::Severe, both), (Kind::FlashFlood, both), (Kind::TornadoWatch, both), (Kind::SevereWatch, "Cabin")]);
        assert_eq!(parts.urgent.iter().map(|w| w.kind).collect::<Vec<_>>(), [Kind::Tornado]);
        assert_eq!(parts.watches.iter().map(|w| w.key.as_str()).collect::<Vec<_>>(), ["KCHS.TO.A.0740"]);
        assert_eq!(parts.yours.len() + parts.urgent.len() + parts.watches.len(), all.len());
    }

    #[test]
    fn a_warning_within_fifty_miles_is_near_and_says_which_way() {
        let all = examples();
        let tornado = all.iter().find(|w| w.kind == Kind::Tornado).unwrap();
        let (low, high) = tornado.bounds().unwrap();
        let edge = Point { x: high.x, y: (low.y + high.y) / 2.0 };
        let east = |miles: f64| Place::new("Home", geo::destination(edge, miles * MILE_M, 90.0));
        let near = |places: &[Place]| nearby(&[tornado], places).iter().map(|near| near.whence(Units::default())).collect::<Vec<_>>();
        assert!(near(&[east(20.0)])[0].ends_with(" mi west of Home"));
        assert_eq!(near(&[east(60.0), east(20.0)]), near(&[east(20.0)]), "the nearest place is named");
        assert!(near(&[east(60.0)]).is_empty() && near(&[]).is_empty());
    }

    #[test]
    fn a_watch_counts_once_however_many_offices_repeat_it() {
        let one = |kind| (Some(kind), 1);
        let kinds = [Kind::Tornado, Kind::Severe, Kind::FlashFlood, Kind::TornadoWatch, Kind::SevereWatch];
        assert_eq!(counts(&examples()), kinds.map(one));
        let mut warnings = examples();
        warnings.retain(|w| w.kind == Kind::Tornado);
        warnings.push(warnings[0].clone());
        assert_eq!(counts(&warnings), [(Some(Kind::Tornado), 2)], "warnings have no number to share");
    }

    #[test]
    fn the_button_says_what_is_in_force_and_when_that_is_not_known() {
        let all = examples();
        let heard = |link: Link, list: &[Warning]| {
            let mut warnings = Warnings { list: list.to_vec().into(), ..Warnings::default() };
            (warnings.storms.at_ms, warnings.others.at_ms) = (Some(0), Some(0));
            warnings.links().into_iter().for_each(|l| *l = link);
            warnings
        };
        let unread = |mut warnings: Warnings| {
            warnings.storms.incomplete = true;
            warnings
        };
        let button_spoken = |link, list: &[Warning]| super::button_spoken(&Listed::all(&heard(link, list)), false);
        let spoken = "1 tornado warning, 1 severe thunderstorm warning, 1 flash flood warning, 1 tornado watch, 1 severe thunderstorm watch";
        assert_eq!(button_spoken(Link::Live, &all), format!("Warnings and watches: {spoken}"));
        assert_eq!(button_spoken(Link::Offline, &all), format!("Warnings and watches not updating: {spoken}"));
        assert_eq!(button_spoken(Link::Offline, &[]), "Warnings and watches unavailable");
        assert_eq!(button_spoken(Link::Live, &[]), "No warnings, and no tornado or severe thunderstorm watches", "there may be others");
        assert_eq!(said(&unread(heard(Link::Live, &[])), true).1, "List incomplete", "not an all-clear");
        assert_eq!(said(&unread(heard(Link::Live, &all)), true).1, "5 alerts, incomplete");

        let shown = |link, warnings: &[Warning]| {
            let (counts, words) = said(&heard(link, warnings), false);
            (counts.len(), words)
        };
        assert_eq!(shown(Link::Live, &all), (5, String::new()), "five counts leave no room for words");
        assert_eq!(shown(Link::Offline, &all), (0, "5 alerts not updating".into()));
        assert_eq!(shown(Link::Connecting, &all), (0, "Updating 5 alerts".into()));
        assert_eq!(shown(Link::Connecting, &[]), (0, "Updating".into()), "not an all-clear");
        assert_eq!(shown(Link::Offline, &all[..2]), (2, "Not updating".into()));
        assert_eq!(shown(Link::Offline, &[]), (0, "Warnings unavailable".into()));
        assert_eq!(shown(Link::Live, &all[..1]), (1, "Warning".into()));
        assert_eq!(shown(Link::Live, &all[3..]), (2, "Watches".into()));

        // Beside a forecast it must not seem to speak for the hours to come, nor hide that it can't be trusted.
        let ahead = |link, warnings: &[Warning]| said(&heard(link, warnings), true).1;
        assert_eq!([ahead(Link::Live, &[]), ahead(Link::Live, &all[..2])], ["No warnings now", "now"]);
        for link in [Link::Offline, Link::Connecting] {
            assert_eq!([ahead(link, &[]), ahead(link, &all)], [shown(link, &[]).1, shown(link, &all).1]);
        }
    }

    #[test]
    fn the_list_says_none_only_of_what_it_has_none_of() {
        let all = examples();
        assert!(none_note(&[], false).unwrap().contains("No warnings, and no tornado or severe thunderstorm watches. Other watches"));
        assert_eq!(none_note(&all[3..].iter().collect::<Vec<_>>(), false), Some("No warnings"));
        assert_eq!(none_note(&all.iter().collect::<Vec<_>>(), false), None);
    }

    #[test]
    fn a_place_whose_zones_are_unknown_is_said_to_be_unchecked() {
        let all = examples();
        let places = [place("Home", &["OKC109", "OKZ025", "fire/OKZ025"]), place("School", &["OKC109"])];
        assert_eq!(unchecked_note(&all, &places).unwrap(), "Can\u{2019}t check every warning for School yet. Trying again.");
        assert_eq!(unchecked_note(&all, &places[..1]), None);
        assert_eq!(unchecked_note(&all[..3], &places), None, "their shapes say where they are");
        let abroad = [Place { outside: true, ..place("Toronto", &[]) }];
        assert_eq!(unchecked_note(&all, &abroad), None, "there's nothing to wait for");

        let watches: Vec<&Warning> = all[3..].iter().collect();
        assert_eq!(watches_heading(&watches, &places), "2 watches", "one of them may yet be at School");
        assert_eq!(watches_heading(&watches, &places[..1]), "2 watches elsewhere");
        assert_eq!(watches_heading(&watches[..1], &[]), "1 watch");
    }

    /// Three warnings of a kind, or a hundred.
    fn gales(count: usize) -> Vec<Warning> {
        let one = crate::alerts::parse(crate::alerts::WARNINGS).unwrap().into_iter().find(|w| w.event == "Gale Warning").unwrap();
        (0..count).map(|i| Warning { key: format!("KAKQ.GL.W.{i:04}"), ..one.clone() }).collect()
    }

    #[test]
    fn losing_either_answer_never_reads_as_no_warnings() {
        let now = Zoned::now();
        let heard = |storms: Link, others: Link| {
            let mut warnings = Warnings::default();
            (warnings.storms.link, warnings.others.link) = (storms, others);
            for (heard, link) in [(&mut warnings.storms, storms), (&mut warnings.others, others)] {
                heard.at_ms = (link == Link::Live).then_some(0);
            }
            warnings
        };
        let says_none = |warnings: &Warnings| {
            let note = trust_note(&Listed::all(warnings), &now).map_or_else(String::new, |n| n.0);
            [said(warnings, false).1, said(warnings, true).1, button_spoken(&Listed::all(warnings), false), note].iter().any(|t| t.contains("No warnings"))
        };
        let links = [Link::Live, Link::Offline, Link::Connecting];
        for (storms, others) in links.into_iter().flat_map(|a| links.map(|b| (a, b))) {
            assert_eq!(says_none(&heard(storms, others)), (storms, others) == (Link::Live, Link::Live), "{storms:?} and {others:?}");
        }
        assert_eq!(said(&heard(Link::Live, Link::Offline), false).1, "List incomplete");
        assert_eq!(said(&heard(Link::Offline, Link::Live), false).1, "Warnings unavailable");
        assert!(
            trust_note(&Listed::all(&heard(Link::Live, Link::Offline)), &now)
                .unwrap()
                .0
                .starts_with("Tornado, severe thunderstorm and flash flood alerts are up to date.")
        );
    }

    #[test]
    fn every_other_warning_is_in_one_count() {
        let mut all = examples();
        all.extend(gales(96));
        assert_eq!(counts(&all).last(), Some(&(None, 96)));
        assert_eq!(counts(&all).len(), 6);
        let mut warnings = Warnings::default();
        warnings.stage(gales(96));
        assert_eq!(
            (said(&warnings, false).1.as_str(), button_spoken(&Listed::all(&warnings), false).as_str()),
            ("Warnings", "Warnings and watches: 96 warnings")
        );
    }

    #[test]
    fn a_long_group_is_folded_and_what_is_on_land_comes_before_the_sea() {
        let mut warnings = Warnings::default();
        warnings.stage(
            crate::alerts::parse(crate::alerts::WARNINGS)
                .unwrap()
                .into_iter()
                .filter(|w| w.event != "Gale Warning")
                .chain(gales(96))
                .chain(examples())
                .collect(),
        );
        let parts = sections(warnings.list.iter(), &[place("Cabin", &["VAC165", "VAZ026", "fire/VAZ026"])]);
        assert_eq!(
            parts.yours.iter().map(|y| y.warning.event.as_str()).collect::<Vec<_>>(),
            ["Severe Thunderstorm Warning", "Flash Flood Warning", "Winter Storm Warning"]
        );
        assert_eq!(parts.urgent.len(), 1);
        let names = |groups: &[Group]| groups.iter().map(|g| g.event.to_owned()).collect::<Vec<_>>();
        assert_eq!(names(&parts.land), ["Winter Storm Warning", "High Wind Warning", "Red Flag Warning", "Flood Warning", "High Surf Warning"]);
        assert_eq!(names(&parts.sea), ["Special Marine Warning", "Storm Warning", "Heavy Freezing Spray Warning", "Gale Warning", "Hazardous Seas Warning"]);
        let long: Vec<String> = parts.sea.iter().chain(&parts.land).filter(|g| g.is_long()).map(group_heading).collect();
        assert_eq!(long, ["96 gale warnings"]);
    }

    /// Doppler with these in force and the other warnings turned off.
    fn turned_off(list: Vec<Warning>) -> State {
        let mut s = State::new();
        s.toggle_layer(Layer::Warnings);
        s.warnings.stage(list);
        s
    }

    #[test]
    fn with_the_others_turned_off_there_is_no_button_when_only_they_are_in_force() {
        let s = turned_off(gales(96));
        assert_eq!((button(&s.listed(), false), button(&s.listed(), true)), (None, None), "no warnings would be untrue");
        assert_eq!(button(&turned_off(Vec::new()).listed(), false), None);
        let mut on = turned_off(gales(96));
        on.toggle_layer(Layer::Warnings);
        assert_eq!(button(&on.listed(), false), Some((vec![(None, 96)], "Warnings".into())));
    }

    #[test]
    fn with_the_others_turned_off_those_that_stand_out_are_still_counted_alone() {
        let mut all = examples();
        all.extend(gales(96));
        let s = turned_off(all);
        let (counts, _) = button(&s.listed(), false).unwrap();
        assert_eq!(counts, super::counts(&examples()), "without 96 others");
        let watches = turned_off(examples().split_off(3).into_iter().chain(gales(3)).collect());
        assert_eq!(button(&watches.listed(), false).unwrap().1, "Watches");
    }

    #[test]
    fn with_the_others_turned_off_a_lost_connection_still_shows() {
        let mut s = turned_off(gales(96));
        s.warnings.storms.link = Link::Offline;
        assert_eq!(button(&s.listed(), false).unwrap().1, "Warnings unavailable");
        (s.warnings.storms.link, s.warnings.others.link) = (Link::Live, Link::Offline);
        assert_eq!(button(&s.listed(), false).unwrap().1, "List incomplete", "one may be at a saved place");
        s.warnings.others.link = Link::Live;
        s.warnings.others.incomplete = true;
        assert_eq!(button(&s.listed(), false).unwrap().1, "List incomplete");
        assert!(trust_note(&s.listed(), &Zoned::now()).unwrap().1);
    }

    #[test]
    fn with_the_others_turned_off_one_at_a_saved_place_still_shows() {
        let mut s = turned_off(gales(96));
        let zone = gales(1)[0].zones[0].clone();
        s.places = vec![place("Boat", &["VAC001", &zone, "fire/VAZ001"])];
        s.warnings.stage(
            gales(1).into_iter().chain(crate::alerts::parse(crate::alerts::WARNINGS).unwrap().into_iter().filter(|w| w.event == "Red Flag Warning")).collect(),
        );
        assert_eq!(button(&s.listed(), false), Some((vec![(None, 1)], "Warning".into())));
        assert_eq!(s.listed().alerts.iter().map(|w| w.event.as_str()).collect::<Vec<_>>(), ["Gale Warning"], "the list has what the button counts");
        s.places[0].zones.clear();
        assert_eq!(button(&s.listed(), false).unwrap().1, "Checking your places", "it may be at the boat");
    }

    #[test]
    fn a_list_without_the_others_says_so_and_never_that_there_are_none() {
        let s = turned_off(gales(96));
        let listed = s.listed();
        let said = trust_note(&listed, &Zoned::now()).unwrap().0;
        assert!(said.starts_with("No tornado, severe thunderstorm or flash flood warnings"), "{said}");
        assert!(left_out_note(&listed, true).unwrap().contains("Turn them on in Layers"));
        assert!(!button_spoken(&listed, false).contains("No warnings"));
        assert_eq!(left_out_note(&Listed::all(&s.warnings), true), None);
    }

    #[test]
    fn one_that_is_turned_off_still_opens() {
        let mut s = turned_off(gales(2));
        let key = s.warnings.list[1].key.clone();
        s.select(&key);
        assert!(s.list_open && s.chosen_other().is_some(), "as a clicked notification does");
        assert_eq!(s.listed().alerts.iter().map(|w| &w.key).collect::<Vec<_>>(), [&key]);
        s.list_open = false;
        assert!(s.listed().alerts.is_empty());
    }
}
