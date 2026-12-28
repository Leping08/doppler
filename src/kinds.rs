//! The kinds of warning and watch Doppler shows, how pressing each is, and which go together.

/// How an alert is treated.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Tornado,
    Severe,
    FlashFlood,
    TornadoWatch,
    SevereWatch,
    /// Another warning, of something that needs acting on within minutes or threatens lives.
    Pressing(Family),
    /// Another warning, of something that takes hours to come or goes on for days.
    Slow(Family),
}

/// What another warning is of, which decides its colour: a few are easier to learn than forty.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Family {
    /// What people are told to do, and what comes out of the ground or a tank.
    Civil,
    Tropical,
    Wind,
    Winter,
    Water,
    /// Heat, and weather that spreads fires.
    Heat,
    /// What only boats meet.
    Sea,
    /// Whatever the service has added since this was written.
    New,
}

/// Which request an alert comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// Tornado, severe thunderstorm and flash flood warnings, and the watches. A short answer, asked for often.
    Storms,
    /// Every other warning. A long answer, which the storms never wait for.
    Others,
}

impl Source {
    pub const ALL: [Source; 2] = [Source::Storms, Source::Others];
}

/// Every warning that <https://api.weather.gov/alerts/types> named on 27 December 2026, and the two watches, in the
/// order they're listed: the most pressing first.
const EVENTS: &[(&str, Kind)] = {
    use Family::*;
    use Kind::*;
    &[
        ("Tornado Warning", Tornado),
        ("Severe Thunderstorm Warning", Severe),
        ("Flash Flood Warning", FlashFlood),
        // A warning in all but name.
        ("Evacuation Immediate", Pressing(Civil)),
        ("Tsunami Warning", Pressing(Water)),
        ("Extreme Wind Warning", Pressing(Wind)),
        ("Shelter In Place Warning", Pressing(Civil)),
        ("Nuclear Power Plant Warning", Pressing(Civil)),
        ("Radiological Hazard Warning", Pressing(Civil)),
        ("Hazardous Materials Warning", Pressing(Civil)),
        ("Civil Danger Warning", Pressing(Civil)),
        ("Law Enforcement Warning", Pressing(Civil)),
        ("Fire Warning", Pressing(Civil)),
        ("Volcano Warning", Pressing(Civil)),
        ("Earthquake Warning", Pressing(Civil)),
        ("Hurricane Warning", Pressing(Tropical)),
        ("Typhoon Warning", Pressing(Tropical)),
        ("Storm Surge Warning", Pressing(Water)),
        ("Snow Squall Warning", Pressing(Winter)),
        ("Dust Storm Warning", Pressing(Wind)),
        ("Special Marine Warning", Pressing(Sea)),
        ("Tornado Watch", TornadoWatch),
        ("Severe Thunderstorm Watch", SevereWatch),
        ("Blizzard Warning", Slow(Winter)),
        ("Ice Storm Warning", Slow(Winter)),
        ("Tropical Storm Warning", Slow(Tropical)),
        ("Winter Storm Warning", Slow(Winter)),
        ("Lake Effect Snow Warning", Slow(Winter)),
        ("Avalanche Warning", Slow(Winter)),
        ("High Wind Warning", Slow(Wind)),
        ("Extreme Cold Warning", Slow(Winter)),
        ("Extreme Heat Warning", Slow(Heat)),
        ("Red Flag Warning", Slow(Heat)),
        ("Coastal Flood Warning", Slow(Water)),
        ("Lakeshore Flood Warning", Slow(Water)),
        ("Flood Warning", Slow(Water)),
        ("High Surf Warning", Slow(Water)),
        ("Blowing Dust Warning", Slow(Wind)),
        ("Ashfall Warning", Slow(Civil)),
        ("Freeze Warning", Slow(Winter)),
        ("Hurricane Force Wind Warning", Slow(Sea)),
        ("Storm Warning", Slow(Sea)),
        ("Heavy Freezing Spray Warning", Slow(Sea)),
        ("Gale Warning", Slow(Sea)),
        ("Hazardous Seas Warning", Slow(Sea)),
    ]
};

impl Kind {
    /// `None` for what isn't a warning or one of the two watches. A warning that isn't known yet is told of by how soon
    /// the service says to act.
    pub fn of(event: &str, urgency: &str) -> Option<Self> {
        let known = EVENTS.iter().find(|e| e.0 == event).map(|e| e.1);
        known.or_else(|| is_warning(event).then_some(if urgency == "Immediate" { Kind::Pressing(Family::New) } else { Kind::Slow(Family::New) }))
    }

    /// A tornado, severe thunderstorm or flash flood warning: the ones that stand out.
    pub fn is_urgent(self) -> bool {
        matches!(self, Kind::Tornado | Kind::Severe | Kind::FlashFlood)
    }

    /// Conditions are right for it over a wide area, rather than it happening or about to.
    pub fn is_watch(self) -> bool {
        matches!(self, Kind::TornadoWatch | Kind::SevereWatch)
    }

    /// Any other warning, which is drawn more calmly.
    pub fn is_other(self) -> bool {
        matches!(self, Kind::Pressing(_) | Kind::Slow(_))
    }

    /// Worth knowing, not worth a sound.
    pub fn is_quiet(self) -> bool {
        self.is_watch() || matches!(self, Kind::Slow(_))
    }

    pub fn is_at_sea(self) -> bool {
        matches!(self, Kind::Pressing(Family::Sea) | Kind::Slow(Family::Sea))
    }

    pub fn source(self) -> Source {
        if self.is_other() { Source::Others } else { Source::Storms }
    }
}

/// Whether an event's name says it's a warning, for those added since this was written.
pub fn is_warning(event: &str) -> bool {
    event.ends_with(" Warning") || event.starts_with("Evacuation")
}

/// Where an event comes in a list. New ones are after the rest, or before the slow ones if they're pressing.
pub fn rank(event: &str, kind: Kind) -> usize {
    let new = || EVENTS.iter().position(|e| matches!((kind, e.1), (Kind::Pressing(_), Kind::TornadoWatch))).unwrap_or(EVENTS.len());
    // Leaves room for the new between any two.
    EVENTS.iter().position(|e| e.0 == event).map_or_else(|| new() * 2, |at| at * 2 + 1)
}

/// The names to ask for, with what the service calls any warnings it has added.
pub fn events(source: Source, added: &[String]) -> Vec<&str> {
    let added = added.iter().map(String::as_str).filter(|_| source == Source::Others);
    EVENTS.iter().filter(|e| e.1.source() == source).map(|e| e.0).chain(added).collect()
}

/// The warnings among the service's own names for its alerts that aren't known here.
pub fn unknown(names: impl IntoIterator<Item = String>) -> Vec<String> {
    names.into_iter().filter(|name| is_warning(name) && EVENTS.iter().all(|e| e.0 != name)).collect()
}

/// What to call several, such as "Gale Warnings".
pub fn plural(event: &str) -> String {
    match event.strip_suffix(" Immediate") {
        Some(what) => format!("{what}s Immediate"),
        None if event.ends_with("Watch") => format!("{event}es"),
        None => format!("{event}s"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the service called its alerts on 27 December 2026.
    const TYPES: &str = include_str!("../assets/example-alert-types.json");

    fn names(json: &str) -> Vec<String> {
        serde_json::from_value(serde_json::from_str::<serde_json::Value>(json).unwrap()["eventTypes"].clone()).unwrap()
    }

    #[test]
    fn every_warning_the_service_has_is_asked_for_once() {
        let (storms, others) = (events(Source::Storms, &[]), events(Source::Others, &[]));
        for name in names(TYPES).iter().filter(|name| is_warning(name)) {
            assert_eq!(storms.iter().chain(&others).filter(|e| *e == name).count(), 1, "{name}");
        }
        assert_eq!(storms, ["Tornado Warning", "Severe Thunderstorm Warning", "Flash Flood Warning", "Tornado Watch", "Severe Thunderstorm Watch"]);
        assert_eq!(others.len(), 40);
        assert!(others.iter().all(|e| names(TYPES).iter().any(|name| name == e)), "none by a name the service doesn't use");
        assert_eq!(unknown(names(TYPES)), [""; 0]);
    }

    #[test]
    fn other_watches_advisories_statements_and_tests_are_left_out() {
        for event in ["Winter Storm Watch", "Wind Advisory", "Special Weather Statement", "Test", "Hydrologic Outlook", "Air Quality Alert"] {
            assert_eq!(Kind::of(event, "Immediate"), None, "{event}");
        }
    }

    #[test]
    fn a_warning_added_later_is_asked_for_and_shown() {
        let added = unknown(["Gale Warning", "Meteotsunami Warning", "Haboob Advisory", "Evacuation Advised"].map(str::to_owned));
        assert_eq!(added, ["Meteotsunami Warning", "Evacuation Advised"]);
        assert!(events(Source::Others, &added).ends_with(&["Meteotsunami Warning", "Evacuation Advised"]));
        assert_eq!(events(Source::Storms, &added).len(), 5, "the storms' request never changes");
        let (now, later) = (Kind::of(&added[0], "Immediate").unwrap(), Kind::of(&added[0], "Expected").unwrap());
        assert!(!now.is_quiet() && later.is_quiet() && now.source() == Source::Others);
        let place = |event: &str, urgency| rank(event, Kind::of(event, urgency).unwrap());
        assert!(place("Special Marine Warning", "") < rank(&added[0], now) && rank(&added[0], now) < place("Tornado Watch", ""));
        assert!(place("Hazardous Seas Warning", "") < rank(&added[0], later));
    }

    #[test]
    fn what_needs_acting_on_within_minutes_makes_a_sound() {
        let quiet = |event| Kind::of(event, "").unwrap().is_quiet();
        for event in [
            "Tornado Warning",
            "Extreme Wind Warning",
            "Snow Squall Warning",
            "Dust Storm Warning",
            "Tsunami Warning",
            "Special Marine Warning",
            "Storm Surge Warning",
            "Hurricane Warning",
            "Evacuation Immediate",
            "Shelter In Place Warning",
        ] {
            assert!(!quiet(event), "{event}");
        }
        for event in [
            "Tornado Watch",
            "Blizzard Warning",
            "Winter Storm Warning",
            "High Wind Warning",
            "Flood Warning",
            "Extreme Cold Warning",
            "Extreme Heat Warning",
            "Freeze Warning",
            "Red Flag Warning",
            "Gale Warning",
        ] {
            assert!(quiet(event), "{event}");
        }
    }

    #[test]
    fn several_have_a_name_that_reads_well() {
        assert_eq!(["Gale Warning", "Evacuation Immediate", "Tornado Watch"].map(plural), ["Gale Warnings", "Evacuations Immediate", "Tornado Watches"]);
    }
}
