//! Tells the user when a warning covers one of their saved places.

use std::path::PathBuf;
use std::sync::Arc;

use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp, Zoned};
use rune::AppHandle;
use rune_notify::{Click, Notification, PermissionOptions};
use serde::{Deserialize, Serialize};

pub use rune_notify::Permission;

use crate::alerts::{self, Kind, Warning};
use crate::kinds;
use crate::places::Place;
use crate::track;
use crate::units::{self, Units};
use crate::zones::Finder;
use crate::{Link, State, files, platform};

/// The user-info entry that says which warning a notification is about.
const WARNING: &str = "warning";

/// How bad a warning's tags make it. An alert is posted again only when one of these goes up.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Severity {
    /// Considerable, then destructive or catastrophic.
    threat: u8,
    /// Possible, then indicated by radar, then observed.
    tornado: u8,
}

impl Severity {
    fn of(tags: &[String]) -> Self {
        let threat = |tag: &str| match tag.strip_suffix(" threat")? {
            "Base" => None,
            "Destructive" | "Catastrophic" => Some(2),
            _ => Some(1),
        };
        let tornado = |tag: &str| match tag.strip_prefix("Tornado")? {
            " possible" => Some(1),
            ": observed" => Some(3),
            _ => Some(2),
        };
        Self { threat: tags.iter().filter_map(|t| threat(t)).max().unwrap_or(0), tornado: tags.iter().filter_map(|t| tornado(t)).max().unwrap_or(0) }
    }

    fn worse_than(self, before: Self) -> bool {
        self.threat > before.threat || self.tornado > before.tornado
    }

    fn worst(self, other: Self) -> Self {
        Self { threat: self.threat.max(other.threat), tornado: self.tornado.max(other.tornado) }
    }
}

/// An alert already posted: one warning at one place.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Told {
    /// The warning's key, or that of the whole watch.
    key: String,
    /// The place's latitude and longitude, which outlast its name.
    at: [f64; 2],
    severity: Severity,
    expires: Timestamp,
}

impl Told {
    /// Whether the same key would still mean the same warning. One that has ended is remembered for a day, since it may
    /// have been extended while the Mac slept, but not into another year, when the offices start their numbers again.
    fn is_fresh(&self, now: Timestamp) -> bool {
        let year = |t: Timestamp| t.to_zoned(TimeZone::UTC).year();
        self.expires > now || self.expires + SignedDuration::from_hours(24) > now && year(self.expires) == year(now)
    }
}

/// An alert to post.
#[derive(Debug, PartialEq)]
pub struct Notice {
    /// The warning's key.
    pub key: String,
    event: String,
    kind: Kind,
    /// Every saved place it covers, since this takes the place of the warning's last alert.
    places: Vec<String>,
    /// It got worse somewhere the user already knows about, and covers nowhere new.
    worse: bool,
    tags: Vec<String>,
    /// When the storm comes near one of those places, if its path is known.
    arrival: Option<String>,
    /// When it starts, if it hasn't yet.
    starts: Option<Timestamp>,
    expires: Timestamp,
    open_ended: bool,
    /// The names of all the warnings, when it's of several.
    of: Vec<String>,
    /// What each warning it's about is told under.
    keys: Vec<String>,
}

/// The alerts to post, and what has been told once they are: each warning that newly covers a
/// place, or has got worse since the user last heard. `may_tell` holds back those that can wait or aren't up to date.
pub fn decide(
    places: &[Place],
    warnings: &[Warning],
    told: &[Told],
    may_tell: impl Fn(&Warning) -> bool,
    now: &Zoned,
    units: Units,
) -> (Vec<Notice>, Vec<Told>) {
    // One that drops out of a list and comes back is the same warning.
    let mut told: Vec<Told> = told.iter().filter(|t| t.is_fresh(now.timestamp())).cloned().collect();
    let mut notices = Vec::new();
    for w in warnings.iter().filter(|w| may_tell(w)) {
        let covered: Vec<&Place> = places.iter().filter(|p| w.covers(p)).collect();
        let (new, worse) = tell(&mut told, w, &covered);
        if !new.is_empty() || worse {
            notices.push(Notice::of(w, &covered, &new, now, units));
        }
    }
    (Notice::together(notices), told)
}

/// Counts a warning as told of at the places it covers. Says which of them it's news to, and whether
/// it got worse at any of the others.
fn tell(told: &mut Vec<Told>, w: &Warning, covered: &[&Place]) -> (Vec<[f64; 2]>, bool) {
    let (mut new, mut worse) = (Vec::new(), false);
    for place in covered {
        let (at, w) = ([place.lat, place.lon], w.at(&[place]));
        let severity = Severity::of(&w.tags);
        match told.iter_mut().find(|t| t.key == w.whole() && t.at == at) {
            Some(t) => {
                worse |= severity.worse_than(t.severity);
                (t.severity, t.expires) = (t.severity.worst(severity), w.expires);
            }
            None => {
                new.push(at);
                told.push(Told { key: w.whole().to_owned(), at, severity, expires: w.expires });
            }
        }
    }
    (new, worse)
}

/// What has been told, without what the refused alerts were to tell, so that they're tried again.
fn untell(told: Vec<Told>, before: &[Told], refused: &[&Notice]) -> Vec<Told> {
    let is_refused = |t: &Told| refused.iter().any(|n| n.keys.contains(&t.key));
    let shown = told.into_iter().filter(|t| !is_refused(t));
    shown.chain(before.iter().filter(|t| is_refused(t)).cloned()).collect()
}

impl Notice {
    /// For a warning at the places it covers, some of which it may be `new` to.
    fn of(w: &Warning, covered: &[&Place], new: &[[f64; 2]], now: &Zoned, units: Units) -> Self {
        // Where the storm is still to come matters most, then the places this is news to.
        let arrivals = covered.iter().filter_map(|p| Some((track::arrival(w, p, now.timestamp(), now.time_zone(), units)?, new.contains(&[p.lat, p.lon]))));
        let arrival = arrivals.min_by_key(|(a, new)| (a.past, !new, a.at)).map(|(a, _)| a.text);
        let keys = vec![w.whole().to_owned()];
        let w = w.at(covered);
        Self {
            key: w.key.clone(),
            event: w.title(),
            kind: w.kind,
            places: covered.iter().map(|p| p.name.clone()).collect(),
            worse: new.is_empty(),
            tags: w.tags.clone(),
            arrival,
            starts: w.still_to_start(now.timestamp()),
            expires: w.expires,
            open_ended: w.open_ended,
            of: Vec::new(),
            keys,
        }
    }

    /// Makes one alert of the slow warnings when there are several. The first launch, a new place and a winter storm can
    /// all bring a handful at once, and none of them is worth more than a glance.
    fn together(notices: Vec<Self>) -> Vec<Self> {
        let (slow, mut notices): (Vec<_>, Vec<_>) = notices.into_iter().partition(|n| matches!(n.kind, Kind::Slow(_)));
        if slow.len() < 2 {
            notices.extend(slow);
            return notices;
        }
        let mut places: Vec<String> = Vec::new();
        for place in slow.iter().flat_map(|n| &n.places) {
            if !places.contains(place) {
                places.push(place.clone());
            }
        }
        let keys = slow.iter().flat_map(|n| n.keys.clone()).collect();
        let of: Vec<String> = slow.iter().map(|n| n.event.clone()).collect();
        let first = slow.into_iter().next().expect("there are at least two");
        notices.push(Self { event: format!("{} warnings", of.len()), of, places, keys, ..first });
        notices
    }

    /// One that has the same takes its place on the screen. One of several must not take the place of the first's own.
    fn id(&self) -> String {
        if self.is_of_several() { format!("{} and {} more", self.key, self.of.len() - 1) } else { self.key.clone() }
    }

    fn title(&self) -> String {
        let places = match self.places.as_slice() {
            [first, second] => format!("{first} and {second}"),
            [first, second, rest @ ..] if !rest.is_empty() => format!("{first}, {second} and {} more", rest.len()),
            places => places.concat(),
        };
        format!("{}: {places}", self.event)
    }

    fn is_of_several(&self) -> bool {
        !self.of.is_empty()
    }

    /// The warnings it's of, such as "Winter Storm Warning, 2 Gale Warnings".
    fn counted(&self) -> String {
        let mut names: Vec<(&str, usize)> = Vec::new();
        for name in &self.of {
            match names.iter_mut().find(|n| n.0 == name) {
                Some(n) => n.1 += 1,
                None => names.push((name, 1)),
            }
        }
        let words = names.into_iter().map(|(name, count)| if count == 1 { name.to_owned() } else { format!("{count} {}", kinds::plural(name)) });
        words.collect::<Vec<_>>().join(", ")
    }

    /// When it ends, on the Mac's clock, when the storm arrives, then what to expect most.
    fn body(&self, now: &Zoned) -> String {
        const MOST: usize = 2;
        if self.is_of_several() {
            return self.counted();
        }
        let lasts = units::lasts(self.starts, self.expires, self.open_ended, now);
        let hazard = self.tags.iter().take(MOST).cloned().collect::<Vec<_>>().join(", ");
        let words = [
            if self.worse { "Now more severe." } else { "" }.to_owned(),
            format!("{lasts}."),
            self.arrival.as_ref().map_or_else(String::new, |a| format!("{a}.")),
            hazard,
        ];
        words.into_iter().filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
    }
}

/// What the user can do about alerts being off.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Remedy {
    Allow,
    OpenSettings,
}

/// Why no alert would come, if none would, as the permission has it.
fn why_off(permission: Option<Permission>) -> Option<(&'static str, Option<Remedy>)> {
    match permission {
        None => Some(("Checking whether alerts are on.", None)),
        Some(p) if p.is_allowed() => None,
        Some(Permission::NotDetermined) => Some(("Alerts are off until you allow notifications.", Some(Remedy::Allow))),
        Some(Permission::Denied) => Some((platform::ALERTS_DENIED, Some(Remedy::OpenSettings))),
        Some(_) => Some((platform::NO_ALERTS, None)),
    }
}

/// Asks the system about notifications and posts them.
pub struct Notifier {
    hear: Arc<dyn Fn(Permission) + Send + Sync>,
}

impl Notifier {
    /// `hear` gets each answer, on any thread.
    pub fn new(hear: impl Fn(Permission) + Send + Sync + 'static) -> Self {
        Self { hear: Arc::new(hear) }
    }

    fn check(&self) {
        let hear = self.hear.clone();
        rune_notify::permission(move |p| hear(p));
    }

    fn ask(&self) {
        let hear = self.hear.clone();
        rune_notify::request_permission_with_options(PermissionOptions::new().sound(true), move |p| hear(p));
    }

    /// Whether the system took it.
    fn post(&self, notice: &Notice) -> bool {
        let alert = Notification::new(notice.id(), notice.title()).body(notice.body(&Zoned::now()));
        rune_notify::post(&alert.info(WARNING, &notice.key).sound(!notice.kind.is_quiet()))
    }
}

/// Opens the warning behind a clicked notification. Call on the main thread before the app runs, or
/// the click that launched it is lost.
pub fn on_click(app: AppHandle<State>) {
    rune_notify::on_click(move |click| {
        let Some(key) = about(&click) else { return };
        app.open();
        app.update(move |s, _| s.open_alert(key));
    });
}

/// The warning a clicked notification is about.
pub fn about(click: &Click) -> Option<String> {
    click.get(WARNING).map(str::to_owned)
}

/// The alerts the user has been sent, and whether the system lets them through.
#[derive(Default)]
pub struct Notifications {
    /// `None` until the system has said.
    pub permission: Option<Permission>,
    /// The alerts already posted.
    told: Vec<Told>,
    /// The warning a clicked alert is about, until it can be opened.
    pub clicked: Option<String>,
    pub notifier: Option<Notifier>,
    /// The system says alerts are allowed, but wouldn't take the last one.
    refused: bool,
}

impl Notifications {
    /// With what earlier launches told, so that a warning that lasts for days isn't told of again with each.
    pub fn kept() -> Self {
        let told = file().and_then(|file| std::fs::read_to_string(file).ok()).and_then(|json| serde_json::from_str(&json).ok());
        Self { told: told.unwrap_or_default(), ..Self::default() }
    }

    /// Keeps what has been told. If it can't, the worst to come of it is an alert twice.
    fn take(&mut self, told: Vec<Told>) {
        if told == self.told {
            return;
        }
        self.told = told;
        // Snapshots and tests post nothing.
        if let Some(file) = file().filter(|_| self.notifier.is_some())
            && let Err(error) = files::replace(&file, &serde_json::to_string(&self.told).expect("what was told is plain data"), false)
        {
            eprintln!("notifications: {error}");
        }
    }
}

fn file() -> Option<PathBuf> {
    Some(files::folder()?.join("told.json"))
}

impl State {
    /// Asks permission the first time; after that the system answers for the user.
    pub fn ask_for_alerts(&self) {
        if let Some(notifier) = &self.notifications.notifier {
            notifier.ask();
        }
    }

    pub fn check_alerts(&self) {
        if let Some(notifier) = &self.notifications.notifier {
            notifier.check();
        }
    }

    pub fn hear_permission(&mut self, permission: Permission) {
        self.notifications.permission = Some(permission);
        if !permission.is_allowed() {
            // Any just posted may never have shown.
            self.notifications.take(Vec::new());
        }
        self.alert_places();
        self.tell_watch();
    }

    pub fn fix_alerts(&mut self, remedy: Remedy) {
        match remedy {
            Remedy::Allow => self.ask_for_alerts(),
            Remedy::OpenSettings => {
                if rune_notify::open_settings().is_err() {
                    self.say(platform::ALERT_SETTINGS);
                }
            }
        }
    }

    /// Posts what's new at the saved places. Nothing counts as told while alerts are off, so
    /// turning them on brings any warning still in force.
    pub fn alert_places(&mut self) {
        if !self.notifications.permission.is_some_and(Permission::is_allowed) {
            return;
        }
        // Slow warnings wait for zones being looked up, so that a place's come together.
        let asking = self.zone_finder.as_ref().is_some_and(Finder::is_asking);
        let may_tell = |w: &Warning| self.warnings.is_live(w.kind) && !(asking && matches!(w.kind, Kind::Slow(_)));
        let (notices, told) = decide(&self.places, &self.warnings.list, &self.notifications.told, may_tell, &Zoned::now(), self.units);
        let Some(notifier) = &self.notifications.notifier else { return self.notifications.take(told) };
        if notices.is_empty() {
            return self.notifications.take(told);
        }
        let refused: Vec<&Notice> = notices.iter().filter(|n| !notifier.post(n)).collect();
        if !refused.is_empty() && !self.notifications.refused {
            platform::note("The system refused a notification");
        }
        self.notifications.refused = !refused.is_empty();
        let told = untell(told, &self.notifications.told, &refused);
        self.notifications.take(told);
    }

    /// Why no alert would come, if none would.
    pub fn alerts_off(&self) -> Option<(&'static str, Option<Remedy>)> {
        const REFUSED: &str = "Alerts may not be getting through. The last one couldn\u{2019}t be shown.";
        why_off(self.notifications.permission).or(self.notifications.refused.then_some((REFUSED, Some(Remedy::OpenSettings))))
    }

    pub fn open_alert(&mut self, key: String) {
        self.notifications.clicked = Some(key);
        self.open_clicked();
    }

    /// Whether an alert would come if a warning covered a saved place.
    pub fn is_watching(&self) -> bool {
        !self.places.is_empty() && self.notifications.permission.is_some_and(Permission::is_allowed)
    }

    /// How the watch over the saved places goes, for when the window is closed: above all, why an alert might not come.
    fn watch(&self) -> &'static str {
        if self.places_unreadable {
            return "Your saved places couldn\u{2019}t be read, so none are being watched.";
        }
        if self.places.is_empty() {
            return "Doppler";
        }
        if let Some((why, _)) = self.alerts_off() {
            return why;
        }
        match (self.warnings.link(), self.warnings.others.link) {
            (Link::Live, Link::Offline) => "Only tornado, severe thunderstorm and flash flood alerts are up to date. Trying again for the rest.",
            (Link::Live, _) => "Doppler is watching your saved places.",
            (Link::Connecting, _) => "Doppler is checking for warnings.",
            (Link::Offline, _) => "Can\u{2019}t reach the National Weather Service, so no alerts can come. Trying again.",
        }
    }

    pub fn tell_watch(&self) {
        platform::show_watch(self.watch());
    }

    /// Opens the warning a clicked alert is about, once the map is laid out and warnings are in.
    pub fn open_clicked(&mut self) {
        if self.size[0] == 0.0 {
            return;
        }
        let Some(key) = self.notifications.clicked.take() else { return };
        if let Some(key) = self.told_of(&key).map(|w| w.key.clone()) {
            // It's about what's happening now, so nothing may be left hiding the newest radar.
            self.end_tools();
            self.show_radar();
            self.show_newest();
            self.select(&key);
        } else if self.warnings.link() == Link::Live && self.warnings.others.link == Link::Live {
            self.say("That alert isn\u{2019}t in the latest list. It may have ended");
        } else {
            self.notifications.clicked = Some(key);
        }
    }

    /// The warning an alert was about, as it is now. The part of a watch it was about may have joined another, or taken
    /// another's key.
    fn told_of(&self, key: &str) -> Option<&Warning> {
        let warnings = || self.warnings.list.iter();
        let is_part = |w: &&Warning| w.whole() == alerts::whole(key);
        let is_at_places = |w: &&Warning| self.places.iter().any(|p| w.covers(p));
        let exact = warnings().find(|w| w.key == key);
        exact.or_else(|| warnings().filter(is_part).find(is_at_places)).or_else(|| warnings().find(is_part))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geo::Point;

    fn place(name: &str, lon: f64) -> Place {
        Place::new(name, Point::from_lat_lon(35.0, lon))
    }

    #[test]
    fn a_watch_that_may_miss_a_warning_never_sounds_fine() {
        let mut s = State::new();
        s.places = vec![place("Home", -97.5)];
        s.notifications.permission = Some(Permission::Allowed);
        (s.warnings.storms.link, s.warnings.others.link) = (Link::Live, Link::Live);
        let fine = s.watch();
        assert!(fine.contains("is watching"));
        let mut said = vec![fine];
        let mut now_says = |s: &State| said.push(s.watch());
        s.warnings.others.link = Link::Offline;
        now_says(&s);
        s.warnings.storms.link = Link::Offline;
        now_says(&s);
        s.warnings.storms.link = Link::Connecting;
        now_says(&s);
        (s.warnings.storms.link, s.warnings.others.link) = (Link::Live, Link::Live);
        s.notifications.refused = true;
        now_says(&s);
        s.notifications.permission = Some(Permission::Denied);
        now_says(&s);
        s.places_unreadable = true;
        now_says(&s);
        assert!(said[1..].iter().all(|words| *words != fine));
        assert!(said.iter().all(|words| words.encode_utf16().count() < 128), "Windows cuts the rest off");
    }

    /// A warning from 98°W to `east`.
    fn warning(key: &str, east: f64, tags: &[&str]) -> Warning {
        let corners = [(34.0, -98.0), (34.0, east), (36.0, east), (36.0, -98.0)].map(|(lat, lon)| Point::from_lat_lon(lat, lon));
        Warning {
            key: key.into(),
            kind: Kind::Tornado,
            event: "Tornado Warning".into(),
            areas: String::new(),
            office: String::new(),
            starts: None,
            expires: "2026-12-26T21:15:00Z".parse().unwrap(),
            open_ended: false,
            tags: tags.iter().map(|t| t.to_string()).collect(),
            motion: None,
            track: None,
            body: String::new(),
            zones: Vec::new(),
            rings: vec![corners.to_vec()],
            area: Arc::default(),
            parts: Vec::new(),
        }
    }

    const RADAR: &str = "Tornado: radar indicated";

    fn at(text: &str) -> Zoned {
        text.parse::<Timestamp>().unwrap().to_zoned(jiff::tz::TimeZone::UTC)
    }

    fn now() -> Zoned {
        at("2026-12-26T21:00:00Z")
    }

    fn decide(places: &[Place], warnings: &[Warning], told: &[Told], now: &Zoned) -> (Vec<Notice>, Vec<Told>) {
        super::decide(places, warnings, told, |_| true, now, Units::default())
    }

    /// The titles posted as each list of warnings arrives in turn.
    fn titles(places: &[Place], lists: &[Vec<Warning>]) -> Vec<Vec<String>> {
        let mut told = Vec::new();
        let step = |warnings: &Vec<Warning>| {
            let (notices, next) = decide(places, warnings, &told, &now());
            told = next;
            notices.iter().map(Notice::title).collect()
        };
        lists.iter().map(step).collect()
    }

    #[test]
    fn a_warning_is_told_once_through_its_updates_and_extensions() {
        let places = [place("Home", -97.5), place("Lake", -90.0)];
        let first = warning("A", -97.0, &[RADAR]);
        let extended = Warning { expires: "2026-12-26T22:00:00Z".parse().unwrap(), body: "Still going".into(), ..first.clone() };
        let told = titles(&places, &[vec![first.clone()], vec![first.clone()], vec![extended], vec![], vec![first]]);
        assert_eq!(told[0], ["Tornado Warning: Home"], "one already in force at launch counts");
        assert!(told[1..].iter().all(Vec::is_empty), "{told:?}");
    }

    #[test]
    fn a_warning_is_told_again_only_when_it_gets_worse() {
        let steps: [(&[&str], bool); 8] = [
            (&["60 mph wind"], true),
            (&["70 mph wind", "1\u{2033} hail"], false),
            (&["Tornado possible"], true),
            (&["Considerable threat", "Tornado possible"], true),
            (&["Destructive threat"], true),
            // Easing off and coming back is not news.
            (&[], false),
            (&["Considerable threat", "Tornado possible"], false),
            (&["Catastrophic threat", "Tornado: observed"], true),
        ];
        let lists = steps.map(|(tags, _)| vec![warning("A", -97.0, tags)]);
        let told = titles(&[place("Home", -97.5)], &lists);
        assert_eq!(told.iter().map(|t| !t.is_empty()).collect::<Vec<_>>(), steps.map(|s| s.1));
    }

    #[test]
    fn a_warning_that_spreads_names_every_place_it_covers() {
        let places = [place("Home", -97.5), place("School", -96.5), place("Work", -95.5)];
        let grown = [-97.0, -96.0, -95.0].map(|east| vec![warning("A", east, &[])]);
        assert_eq!(titles(&places, &grown), [["Tornado Warning: Home"], ["Tornado Warning: Home and School"], ["Tornado Warning: Home, School and 1 more"]]);
    }

    #[test]
    fn a_new_name_for_a_place_is_not_a_new_place() {
        let list = [warning("A", -97.0, &[])];
        let (_, told) = decide(&[place("Home", -97.5)], &list, &[], &now());
        assert_eq!(decide(&[place("Old home", -97.5)], &list, &told, &now()).0, []);
    }

    #[test]
    fn what_was_told_is_forgotten_once_the_warning_is_gone_and_expired() {
        let (_, told) = decide(&[place("Home", -97.5)], &[warning("A", -97.0, &[])], &[], &now());
        assert_eq!(decide(&[], &[], &told, &now()).1.len(), 1);
        assert_eq!(decide(&[], &[], &told, &at("2026-12-27T21:14:00Z")).1.len(), 1, "it may yet turn out to have been extended");
        assert_eq!(decide(&[], &[], &told, &at("2026-12-27T21:16:00Z")).1, []);
    }

    #[test]
    fn a_refused_alert_is_tried_again_and_a_shown_one_is_not() {
        let home = [place("Home", -97.5)];
        let list = [warning("A", -97.0, &[]), warning("B", -97.0, &[])];
        let (notices, told) = decide(&home, &list, &[], &now());
        let told = untell(told, &[], &[&notices[1]]);
        let (again, told) = decide(&home, &list, &told, &now());
        assert_eq!(again, [notices.into_iter().nth(1).unwrap()]);
        let worse = [warning("A", -97.0, &["Tornado: observed"])];
        let (notices, next) = decide(&home, &worse, &told, &now());
        assert_eq!(untell(next, &told, &[&notices[0]]).len(), 2, "what it said before still counts");
        assert_eq!(decide(&home, &worse, &untell(told.clone(), &told, &[&notices[0]]), &now()).0, notices);
    }

    #[test]
    fn an_alert_says_when_it_ends_and_the_main_hazard() {
        let list = [warning("A", -97.0, &["Considerable threat", "Tornado: observed", "1\u{2033} hail"])];
        let (mut notices, _) = decide(&[place("Home", -97.5)], &list, &[], &now());
        let mut notice = notices.remove(0);
        assert_eq!(notice.body(&at("2026-12-26T21:00:00Z")), "Until 9:15 PM. Considerable threat, Tornado: observed");
        (notice.worse, notice.tags) = (true, Vec::new());
        assert_eq!(notice.body(&at("2026-12-25T21:00:00Z")), "Now more severe. Until Sat 9:15 PM.");
    }

    #[test]
    fn an_alert_says_when_the_storm_arrives() {
        // About 11 miles west of Home, moving east at 60 knots.
        let motion = [30.87, 0.0];
        let seen = "2026-12-26T21:00:00-00:00...storm...270DEG...60KT...35.0,-97.7";
        let storm = Warning { motion: Some(motion), track: track::Track::parse(seen, motion), ..warning("A", -97.0, &["1\u{2033} hail"]) };
        let (notices, _) = decide(&[place("Home", -97.5)], &[storm], &[], &now());
        assert_eq!(notices[0].body(&now()), "Until 9:15 PM. Reaches Home around 9:05 PM. 1\u{2033} hail");
    }

    #[test]
    fn a_warning_that_spreads_gives_the_arrival_still_to_come() {
        let motion = [30.87, 0.0];
        let seen = "2026-12-26T21:00:00Z...storm...270DEG...60KT...35.0,-98.0";
        let places = [place("Home", -97.9), place("School", -97.2)];
        let storm = Warning {
            motion: Some(motion),
            track: track::Track::parse(seen, motion),
            expires: "2026-12-26T22:00:00Z".parse().unwrap(),
            ..warning("A", -97.0, &[])
        };
        let (notices, _) = decide(&places, &[storm], &[], &at("2026-12-26T21:14:00Z"));
        assert!(notices[0].body(&now()).contains("Reaches School"), "{:?}", notices[0]);
    }

    #[test]
    fn a_watch_is_followed_as_its_parts_end() {
        let part = |zone: &str, ends: &str| {
            format!(
                r#"{{"geometry":null,"properties":{{"id":"x","areaDesc":"X","event":"Tornado Watch","expires":"{ends}",
                "affectedZones":["https://api.weather.gov/zones/county/{zone}"],"parameters":{{"VTEC":["/O.CON.KJAX.TO.A.0740.000000T0000Z-261224T0000Z/"]}}}}}}"#
            )
        };
        let list = |parts: &[String]| alerts::parse(&format!(r#"{{"features":[{}]}}"#, parts.join(","))).unwrap();
        let (early, late) = (part("GAC069", "2998-01-01T00:00:00Z"), part("KYC107", "2999-01-01T00:00:00Z"));
        let home = Place { zones: vec!["KYC107".into()], ..place("Home", -97.5) };
        let both = list(&[early, late.clone()]);
        let (notices, told) = decide(std::slice::from_ref(&home), &both, &[], &now());
        let left = list(&[late]);
        assert_ne!(notices[0].key, left[0].key);
        assert_eq!(decide(std::slice::from_ref(&home), &left, &told, &now()).0, [], "it's the same watch");

        let mut s = State::new();
        (s.size, s.places) = ([1280.0, 820.0], vec![home]);
        s.hear_warnings(Some(left));
        s.notifications.clicked = Some(notices[0].key.clone());
        s.open_clicked();
        assert!(s.selected.is_some() && s.notice().is_none());
    }

    #[test]
    fn a_watch_is_told_quietly_once_a_place_has_its_zones() {
        let home = Point::from_lat_lon(31.45, -82.885);
        let mut s = State::new();
        s.warnings.stage(crate::alerts::examples());
        (s.places, s.notifications.permission) = (vec![Place::new("Home", home)], Some(Permission::Allowed));
        let told = |s: &State| s.notifications.told.iter().filter(|t| s.warnings.list.iter().any(|w| w.key == t.key && w.kind.is_watch())).count();
        s.alert_places();
        assert_eq!(told(&s), 0, "its zones aren't known");
        s.hear_zones("31.4500,-82.8850", Some(vec!["GAC069".into()]));
        assert!(told(&s) > 0);
        let (notices, _) = decide(&s.places, &s.warnings.list, &[], &now());
        for w in s.warnings.list.iter() {
            assert!(notices.iter().filter(|n| n.key == w.key).all(|n| n.kind.is_quiet() == w.kind.is_watch()));
        }
    }

    #[test]
    fn warnings_wait_to_be_told_until_alerts_are_on() {
        let mut s = State::new();
        s.places = vec![place("Home", -97.5)];
        s.hear_warnings(Some(vec![warning("A", -97.0, &[])]));
        s.hear_permission(Permission::Denied);
        assert_eq!(s.notifications.told, []);
        s.hear_permission(Permission::Allowed);
        assert_eq!(s.notifications.told.len(), 1);
    }

    #[test]
    fn a_clicked_alert_opens_its_warning_once_warnings_are_in() {
        let mut s = State::new();
        s.notifications.clicked = Some("A".into());
        s.on_resize([0.0, 0.0, 1280.0, 820.0]);
        assert!(s.notifications.clicked.is_some() && s.notice().is_none(), "nothing has loaded to look in");
        s.hear_warnings(Some(vec![warning("A", -97.0, &[])]));
        assert_eq!(s.selected.as_deref(), Some("A"));

        (s.notifications.clicked, s.selected) = (Some("B".into()), None);
        s.open_clicked();
        assert_eq!(s.notice(), Some("That alert isn\u{2019}t in the latest list. It may have ended"));
        assert!(s.notifications.clicked.is_none() && s.selected.is_none());
    }

    #[test]
    fn a_clicked_alert_shows_the_newest_radar_with_nothing_in_the_way() {
        let mut s = State::new();
        s.size = [1280.0, 820.0];
        s.warnings.stage(crate::alerts::examples());
        let key = s.warnings.list[0].key.clone();
        s.toggle_section();
        s.show_satellite();
        s.playback.at = Some(5);
        s.show_rainfall(crate::rainfall::Period::Day);
        s.notifications.clicked = Some(key.clone());
        s.open_clicked();
        assert_eq!(s.selected, Some(key));
        assert!(s.rainfall.shown.is_none() && s.section.is_none() && s.is_at_newest() && !s.is_radar_hidden());
    }

    fn cabin() -> Place {
        Place { zones: ["VAC165", "VAZ026", "fire/VAZ026"].map(str::to_owned).to_vec(), ..place("Cabin", -78.9) }
    }

    fn real() -> Vec<Warning> {
        alerts::parse(alerts::WARNINGS).unwrap()
    }

    const NOON: &str = "2026-12-27T17:00:00Z";

    #[test]
    fn a_warning_sent_in_pieces_is_told_of_once_and_quietly() {
        let (notices, told) = decide(&[cabin()], &real(), &[], &at(NOON));
        assert_eq!(notices.iter().map(Notice::title).collect::<Vec<_>>(), ["Winter Storm Warning: Cabin"]);
        assert!(notices[0].kind.is_quiet());
        assert_eq!(notices[0].body(&at(NOON)), "From 11:00 PM until Mon 2:00 PM.");
        let ridge = Place { zones: ["VAC113", "VAZ507", "fire/VAZ507"].map(str::to_owned).to_vec(), ..place("Ridge", -78.4) };
        let (both, _) = decide(&[cabin(), ridge], &real(), &[], &at(NOON));
        assert_eq!(
            (both.len(), both[0].title().as_str(), both[0].body(&at(NOON)).as_str()),
            (1, "Winter Storm Warning: Cabin and Ridge", "From 11:00 PM until Mon 5:00 PM."),
            "they're in different parts of it"
        );
        for action in ["EXT", "EXA", "COR"] {
            let next = alerts::parse(&alerts::WARNINGS.replace("/O.CON.KLWX.WS", &format!("/O.{action}.KLWX.WS"))).unwrap();
            assert_eq!(decide(&[cabin()], &next, &told, &at(NOON)).0, [], "{action}");
        }
        let worse =
            alerts::parse(&alerts::WARNINGS.replace("Winter Storm Warning", "Blizzard Warning").replace(".KLWX.WS.W.0004.", ".KLWX.BZ.W.0001.")).unwrap();
        assert_eq!(decide(&[cabin()], &worse, &told, &at(NOON)).0[0].title(), "Blizzard Warning: Cabin", "an upgrade is news");
    }

    #[test]
    fn many_long_warnings_at_first_launch_make_one_quiet_alert() {
        let home = Place { zones: ["VAC165", "VAZ026", "ANZ633", "AMZ180", "WYZ106", "fire/HIZ341"].map(str::to_owned).to_vec(), ..place("Home", -78.9) };
        let mut all = real();
        all.push(warning("A", -70.0, &[]));
        let (notices, told) = decide(std::slice::from_ref(&home), &all, &[], &at("2026-12-26T21:00:00Z"));
        assert_eq!(notices.iter().map(Notice::title).collect::<Vec<_>>(), ["Tornado Warning: Home", "5 warnings: Home"]);
        assert_eq!(notices[1].body(&now()), "Winter Storm Warning, High Wind Warning, Red Flag Warning, 2 Gale Warnings");
        assert!(!notices[0].kind.is_quiet() && notices[1].kind.is_quiet());
        // The next launch reads back what was told.
        let kept: Vec<Told> = serde_json::from_str(&serde_json::to_string(&told).unwrap()).unwrap();
        assert_eq!((kept == told, decide(&[home], &all, &kept, &now()).0), (true, vec![]));
    }

    #[test]
    fn slow_warnings_wait_while_the_others_are_not_up_to_date() {
        let mut s = State::new();
        (s.places, s.notifications.permission) = (vec![cabin()], Some(Permission::Allowed));
        s.warnings.stage(real());
        s.warnings.others.link = Link::Offline;
        s.alert_places();
        assert_eq!(s.notifications.told, []);
        s.warnings.others.link = Link::Live;
        s.alert_places();
        assert_eq!(s.notifications.told.len(), 1);
    }
}
