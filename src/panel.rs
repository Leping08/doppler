//! What the warnings list and its button say: which alerts are at the user's places, and what has
//! and hasn't been checked.

use crate::Link;
use crate::alerts::{Kind, Warning, Warnings};
use crate::places::Place;

/// The list's parts. Each alert is in one of them, most urgent first.
#[derive(Default)]
pub struct Sections<'a> {
    /// Alerts in force at the user's places, with the names of those places.
    pub yours: Vec<(&'a Warning, String)>,
    pub warnings: Vec<&'a Warning>,
    pub watches: Vec<&'a Warning>,
}

pub fn sections<'a>(warnings: &'a [Warning], watched: &[Place]) -> Sections<'a> {
    let mut parts = Sections::default();
    for w in warnings {
        let names: Vec<&str> = watched.iter().filter(|p| w.covers(p)).map(|p| p.name.as_str()).collect();
        if !names.is_empty() {
            parts.yours.push((w, names.join(", ")));
        } else if w.kind.is_watch() {
            parts.watches.push(w);
        } else {
            parts.warnings.push(w);
        }
    }
    parts
}

/// How many of each kind are in force, leaving out those with none. A watch counts once however many
/// offices repeat it.
pub fn counts<'a>(warnings: impl IntoIterator<Item = &'a Warning>) -> Vec<(Kind, usize)> {
    let mut seen: Vec<(Kind, Option<u32>)> = warnings.into_iter().map(|w| (w.kind, w.number())).collect();
    seen.sort();
    // Alerts without a number are each their own.
    seen.dedup_by(|a, b| a == b && a.1.is_some());
    seen.chunk_by(|a, b| a.0 == b.0).map(|same| (same[0].0, same.len())).collect()
}

/// The button's counts, and the words after them. More than two counts leave no room for words in a
/// narrow window, so a list that can't be trusted then gives a total instead. `ahead` says that the map
/// shows a time to come, which the alerts know nothing of.
pub fn button(warnings: &Warnings, ahead: bool) -> (Vec<(Kind, usize)>, String) {
    let (list, incomplete) = (&*warnings.list, warnings.incomplete);
    let counts = counts(list);
    let crowded = counts.len() > 2;
    let total = || counts.iter().map(|c| c.1).sum::<usize>();
    let words = match (warnings.link, list.is_empty()) {
        (Link::Live, true) if ahead && !incomplete => "No warnings now",
        (Link::Live, false) if ahead && !incomplete => "now",
        (Link::Connecting, _) if warnings.heard_ms.is_none() => "Loading warnings",
        (Link::Connecting, false) if crowded => return (Vec::new(), format!("Updating {} alerts", total())),
        (Link::Connecting, _) => "Updating",
        (Link::Offline, true) => "Warnings unavailable",
        (Link::Offline, false) if crowded => return (Vec::new(), format!("{} alerts not updating", total())),
        (Link::Offline, false) => "Not updating",
        (Link::Live, true) if incomplete => "List incomplete",
        (Link::Live, false) if incomplete && crowded => return (Vec::new(), format!("{} alerts, incomplete", total())),
        (Link::Live, false) if incomplete => "Incomplete",
        (Link::Live, true) => "No warnings",
        (Link::Live, false) if crowded => "",
        (Link::Live, false) if list.iter().all(|w| w.kind.is_watch()) => if total() == 1 { "Watch" } else { "Watches" },
        (Link::Live, false) if total() == 1 => "Warning",
        (Link::Live, false) => "Warnings",
    };
    (counts, words.to_owned())
}

pub fn button_spoken(warnings: &Warnings, ahead: bool) -> String {
    let (list, incomplete) = (&*warnings.list, warnings.incomplete);
    let status = match (warnings.link, list.is_empty()) {
        (Link::Live, true) if ahead && !incomplete => "No warnings or watches now",
        (Link::Live, false) if ahead && !incomplete => "Warnings and watches in effect now",
        (Link::Connecting, _) if warnings.heard_ms.is_none() => "Loading warnings and watches",
        (Link::Connecting, _) => "Updating warnings and watches",
        (Link::Offline, true) => "Warnings and watches unavailable",
        (Link::Offline, false) => "Warnings and watches not updating",
        (Link::Live, _) if incomplete => "Warnings and watches, some of which couldn\u{2019}t be read",
        (Link::Live, true) => "No warnings or watches",
        (Link::Live, false) => "Warnings and watches",
    };
    let counts: Vec<String> = counts(list).into_iter().map(|(kind, n)| format!("{n} {}{}", kind.name(), if n == 1 { "" } else { "s" })).collect();
    if counts.is_empty() { status.to_owned() } else { format!("{status}: {}", counts.join(", ")) }
}

/// What a list that is up to date holds none of.
pub fn none_note(warnings: &[Warning]) -> Option<&'static str> {
    if warnings.is_empty() {
        Some("No tornado, severe thunderstorm or flash flood warnings, and no tornado or severe thunderstorm watches")
    } else if warnings.iter().all(|w| w.kind.is_watch()) {
        Some("No tornado, severe thunderstorm or flash flood warnings")
    } else {
        None
    }
}

/// Which places some alerts can't be matched to yet, so that finding none there isn't an all-clear.
pub fn unchecked_note(warnings: &[Warning], watched: &[Place]) -> Option<String> {
    let unsure = |p: &&Place| warnings.iter().any(|w| w.may_cover(p));
    let names: Vec<&str> = watched.iter().filter(unsure).map(|p| p.name.as_str()).collect();
    let what = if warnings.iter().any(|w| !w.kind.is_watch() && w.rings.is_empty()) { "every warning" } else { "watches" };
    (!names.is_empty()).then(|| format!("Can\u{2019}t check {what} for {} yet. Trying again.", names.join(", ")))
}

/// The heading over the other watches. They're elsewhere only if every place has been checked.
pub fn watches_heading(watches: &[&Warning], watched: &[Place]) -> String {
    let count: usize = counts(watches.iter().copied()).iter().map(|c| c.1).sum();
    let elsewhere = !watched.is_empty() && !watches.iter().any(|w| watched.iter().any(|p| w.may_cover(p)));
    format!("{count} watch{}{}", if count == 1 { "" } else { "es" }, if elsewhere { " elsewhere" } else { "" })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::alerts::examples;
    use crate::geo::Point;

    fn place(name: &str, zones: &[&str]) -> Place {
        Place { zones: zones.iter().map(|z| z.to_string()).collect(), ..Place::new(name, Point::from_lat_lon(31.45, -82.885)) }
    }

    #[test]
    fn alerts_at_the_users_places_come_first_and_only_once() {
        let all = examples();
        let away = Place { zones: vec!["LAC003".into()], ..Place::new("Cabin", Point::from_lat_lon(30.65, -92.8)) };
        let parts = sections(&all, &[place("Home", &["GAC069"]), place("School", &["GAC069"]), away]);
        let yours: Vec<_> = parts.yours.iter().map(|(w, names)| (w.kind, names.as_str())).collect();
        let both = "Home, School";
        assert_eq!(yours, [(Kind::Severe, both), (Kind::FlashFlood, both), (Kind::TornadoWatch, both), (Kind::SevereWatch, "Cabin")]);
        assert_eq!(parts.warnings.iter().map(|w| w.kind).collect::<Vec<_>>(), [Kind::Tornado]);
        assert_eq!(parts.watches.iter().map(|w| w.key.as_str()).collect::<Vec<_>>(), ["KCHS.TO.A.0740"]);
        assert_eq!(parts.yours.len() + parts.warnings.len() + parts.watches.len(), all.len());
    }

    #[test]
    fn a_watch_counts_once_however_many_offices_repeat_it() {
        let one = |kind| (kind, 1);
        let kinds = [Kind::Tornado, Kind::Severe, Kind::FlashFlood, Kind::TornadoWatch, Kind::SevereWatch];
        assert_eq!(counts(&examples()), kinds.map(one));
        let mut warnings = examples();
        warnings.retain(|w| w.kind == Kind::Tornado);
        warnings.push(warnings[0].clone());
        assert_eq!(counts(&warnings), [(Kind::Tornado, 2)], "warnings have no number to share");
    }

    #[test]
    fn the_button_says_what_is_in_force_and_when_that_is_not_known() {
        let all = examples();
        let heard = |link, list: &[Warning]| Warnings { list: list.to_vec().into(), link, heard_ms: Some(0), ..Warnings::default() };
        let button_spoken = |link, list: &[Warning]| super::button_spoken(&heard(link, list), false);
        let spoken = "1 tornado warning, 1 severe thunderstorm warning, 1 flash flood warning, 1 tornado watch, 1 severe thunderstorm watch";
        assert_eq!(button_spoken(Link::Live, &all), format!("Warnings and watches: {spoken}"));
        assert_eq!(button_spoken(Link::Offline, &all), format!("Warnings and watches not updating: {spoken}"));
        assert_eq!(button_spoken(Link::Offline, &[]), "Warnings and watches unavailable");
        assert_eq!(button_spoken(Link::Live, &[]), "No warnings or watches");
        assert_eq!(button(&Warnings { incomplete: true, ..heard(Link::Live, &[]) }, true).1, "List incomplete", "not an all-clear");
        assert_eq!(button(&Warnings { incomplete: true, ..heard(Link::Live, &all) }, true).1, "5 alerts, incomplete");

        let shown = |link, warnings: &[Warning]| {
            let (counts, words) = button(&heard(link, warnings), false);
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
        let ahead = |link, warnings: &[Warning]| button(&heard(link, warnings), true).1;
        assert_eq!([ahead(Link::Live, &[]), ahead(Link::Live, &all[..2])], ["No warnings now", "now"]);
        for link in [Link::Offline, Link::Connecting] {
            assert_eq!([ahead(link, &[]), ahead(link, &all)], [shown(link, &[]).1, shown(link, &all).1]);
        }
    }

    #[test]
    fn the_list_says_none_only_of_what_it_has_none_of() {
        let all = examples();
        assert!(none_note(&[]).unwrap().contains("flash flood warnings, and no tornado or severe thunderstorm watches"));
        assert_eq!(none_note(&all[3..]), Some("No tornado, severe thunderstorm or flash flood warnings"));
        assert_eq!(none_note(&all), None);
    }

    #[test]
    fn a_place_whose_zones_are_unknown_is_said_to_be_unchecked() {
        let all = examples();
        let places = [place("Home", &["OKC109"]), place("School", &[])];
        assert_eq!(unchecked_note(&all, &places).unwrap(), "Can\u{2019}t check watches for School yet. Trying again.");
        assert_eq!(unchecked_note(&all, &places[..1]), None);
        assert_eq!(unchecked_note(&all[..3], &places), None, "there are no watches to check");

        let shapeless = [Warning { rings: Vec::new(), ..all[0].clone() }];
        assert!(unchecked_note(&shapeless, &places).unwrap().contains("every warning for School"));
        let abroad = [Place { outside: true, ..place("Toronto", &[]) }];
        assert_eq!(unchecked_note(&all, &abroad), None, "there's nothing to wait for");

        let watches: Vec<&Warning> = all[3..].iter().collect();
        assert_eq!(watches_heading(&watches, &places), "2 watches", "one of them may yet be at School");
        assert_eq!(watches_heading(&watches, &places[..1]), "2 watches elsewhere");
        assert_eq!(watches_heading(&watches[..1], &[]), "1 watch");
    }
}
