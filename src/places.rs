//! Places the user has saved, such as home or a school, kept between launches.

use std::io;
use std::path::{Path, PathBuf};

use rune::TextEdit;
use serde::{Deserialize, Serialize};

use crate::alerts::Warning;
use crate::geo::{self, Camera, Point};
use crate::{Link, NOTICE_SECONDS, State, ui};

/// Long enough for "Grandma and Grandpa's house", short enough for a map and a notification.
pub const NAME_MAX: usize = 30;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Place {
    pub name: String,
    pub lat: f64,
    pub lon: f64,
    /// The Weather Service zones the place lies in, such as `OKC109` and `OKZ025`: alerts without a
    /// shape name these instead. Empty until they've been looked up.
    #[serde(default)]
    pub zones: Vec<String>,
    /// The Weather Service says it doesn't cover this place.
    #[serde(skip)]
    pub outside: bool,
}

impl Place {
    pub fn new(name: impl Into<String>, at: Point) -> Self {
        Self { name: name.into(), lat: at.lat(), lon: at.lon(), zones: Vec::new(), outside: false }
    }

    pub fn at(&self) -> Point {
        Point::from_lat_lon(self.lat, self.lon)
    }
}

fn valid(p: &Place) -> bool {
    (-85.0..=85.0).contains(&p.lat) && (-180.0..=180.0).contains(&p.lon)
}

/// A name as typed, on one line and cut to fit. `None` when nothing is left.
pub fn tidy(name: &str) -> Option<String> {
    let words: Vec<&str> = name.split(|c: char| c.is_whitespace() || c.is_control()).filter(|w| !w.is_empty()).collect();
    let short: String = words.join(" ").chars().take(NAME_MAX).collect();
    Some(short.trim_end().to_owned()).filter(|n| !n.is_empty())
}

/// Reads a saved list. One that can't be read is `None`, so it's never mistaken for an empty one.
pub fn parse(json: &str) -> Option<Vec<Place>> {
    let places: Vec<Place> = serde_json::from_str(json).ok()?;
    let named = |p: Place| Place { name: tidy(&p.name).unwrap_or_else(|| "Unnamed place".into()), ..p };
    Some(places.into_iter().filter(valid).map(named).collect())
}

pub fn to_json(places: &[Place]) -> String {
    serde_json::to_string_pretty(places).expect("places are plain data")
}

/// The saved places, and whether there's a file that couldn't be read. A missing file is only a
/// first launch.
pub fn load(file: &Path) -> (Vec<Place>, bool) {
    match std::fs::read_to_string(file) {
        Ok(json) => parse(&json).map_or((Vec::new(), true), |places| (places, false)),
        Err(error) => (Vec::new(), error.kind() != io::ErrorKind::NotFound),
    }
}

pub fn store(file: &Path, places: &[Place], unreadable: bool) -> io::Result<()> {
    replace(file, &to_json(places), unreadable)
}

/// Whether two are the same place, even if only one has had its zones looked up.
fn same(p: &Place, q: &Place) -> bool {
    let close = |a: f64, b: f64| (a - b).abs() < 1e-9;
    p.name == q.name && close(p.lat, q.lat) && close(p.lon, q.lon)
}

/// The places to save when another copy of the app may have saved its own since: `ours`, with what
/// `file` has gained and without what it has lost since it held `saved`. Also whether there's a
/// file that couldn't be read.
pub fn catch_up(file: &Path, saved: &[Place], ours: &[Place]) -> (Vec<Place>, bool) {
    let theirs = match std::fs::read_to_string(file).map(|json| parse(&json)) {
        Ok(Some(theirs)) => theirs,
        Ok(None) => return (ours.to_vec(), true),
        Err(error) => return (ours.to_vec(), error.kind() != io::ErrorKind::NotFound),
    };
    let among = |places: &[Place], p: &Place| places.iter().any(|q| same(p, q));
    let kept = ours.iter().filter(|p| among(&theirs, p) || !among(saved, p));
    let gained = theirs.iter().filter(|p| !among(saved, p) && !among(ours, p));
    (kept.chain(gained).cloned().collect(), false)
}

/// Saves a file, first keeping a copy of the one there if it couldn't be read. Failing to keep the
/// copy leaves that file alone.
pub fn replace(file: &Path, json: &str, unreadable: bool) -> io::Result<()> {
    file.parent().map_or(Ok(()), std::fs::create_dir_all)?;
    if unreadable {
        std::fs::copy(file, spare(file))?;
    }
    // Moved into place whole, so quitting halfway can't damage it.
    let whole = file.with_extension(format!("json.new-{}", std::process::id()));
    std::fs::write(&whole, json)?;
    std::fs::rename(&whole, file).inspect_err(|_| drop(std::fs::remove_file(&whole)))
}

/// A name beside `file` that nothing has yet.
fn spare(file: &Path) -> PathBuf {
    let stem = file.file_stem().unwrap_or_default().to_string_lossy();
    let name = |i: u32| file.with_file_name(if i == 1 { format!("{stem}-unreadable.json") } else { format!("{stem}-unreadable-{i}.json") });
    (1..).map(name).find(|f| !f.exists()).expect("some number is free")
}

/// What the warnings say about a place.
#[derive(Debug, PartialEq)]
pub enum Status<'a> {
    /// Warnings aren't coming in, so there's no telling.
    Unknown,
    /// The Weather Service doesn't cover it.
    Outside,
    /// None that could be read, but some alerts couldn't be.
    Incomplete,
    /// Its zones aren't known yet, so alerts without a shape can't be checked: always watches, and
    /// now and then a warning.
    Unchecked { warnings: bool },
    Clear,
    /// The most urgent warning there, and how many others there are.
    Warned(&'a Warning, usize),
}

/// What the Places panel is in the middle of.
pub enum Editing {
    /// The next click on the map is where a new place goes.
    Picking,
    Naming { at: Point, name: TextEdit },
    Renaming { index: usize, name: TextEdit },
}

impl Editing {
    pub fn name(&self) -> Option<&TextEdit> {
        match self {
            Editing::Picking => None,
            Editing::Naming { name, .. } | Editing::Renaming { name, .. } => Some(name),
        }
    }

    pub fn name_mut(&mut self) -> Option<&mut TextEdit> {
        match self {
            Editing::Picking => None,
            Editing::Naming { name, .. } | Editing::Renaming { name, .. } => Some(name),
        }
    }
}

/// A name field that has the keyboard as soon as it shows.
fn field(name: &str) -> TextEdit {
    let mut field = TextEdit::new(name);
    field.set_selection(0, name.len());
    field.focused = true;
    field
}

impl State {
    pub fn toggle_places(&mut self) {
        (self.picker, self.editing, self.layers_open) = (None, None, false);
        self.places_open = !self.places_open;
    }

    /// Shows the places' panel, in the spot the layers' would have.
    pub fn open_places(&mut self) {
        (self.places_open, self.layers_open) = (true, false);
    }

    /// Whether a place is under a warning. The last list still counts while a new one can't be
    /// had, but only for what it warned of: it never makes a place clear.
    pub fn status(&self, place: &Place) -> Status<'_> {
        let (live, now) = (self.warnings_link == Link::Live, jiff::Timestamp::now());
        let mut covering = self.warnings.iter().filter(|w| w.covers(place) && (live || w.expires > now));
        match covering.next() {
            Some(first) => Status::Warned(first, covering.count()),
            None if place.outside => Status::Outside,
            None if live && self.warnings_incomplete => Status::Incomplete,
            None if live && place.zones.is_empty() => Status::Unchecked { warnings: self.warnings.iter().any(|w| !w.kind.is_watch() && w.may_cover(place)) },
            None if live => Status::Clear,
            None => Status::Unknown,
        }
    }

    pub fn is_picking(&self) -> bool {
        matches!(self.editing, Some(Editing::Picking))
    }

    /// Takes the next click on the map as a new place.
    pub fn pick_place(&mut self) {
        (self.measure, self.rotation, self.section) = (None, None, None);
        self.editing = if self.is_picking() { None } else { Some(Editing::Picking) };
    }

    /// Asks what to call a new place.
    pub fn name_place(&mut self, at: Point) {
        if valid(&Place::new("", at)) {
            self.open_places();
            self.editing = Some(Editing::Naming { at, name: field("") });
        } else {
            self.notice = Some(("That\u{2019}s too far off the map to save", self.now + NOTICE_SECONDS));
        }
    }

    pub fn rename_place(&mut self, index: usize) {
        self.editing = self.places.get(index).map(|p| Editing::Renaming { index, name: field(&p.name) });
    }

    /// Keeps the name being typed, unless it's blank.
    pub fn finish_editing(&mut self) {
        let Some(name) = self.editing.as_ref().and_then(|e| tidy(&e.name()?.text)) else { return };
        match self.editing.take() {
            Some(Editing::Naming { at, .. }) => {
                self.places.push(Place::new(name, at));
                self.save_places();
                self.ask_for_alerts();
                self.alert_places();
            }
            Some(Editing::Renaming { index, .. }) => {
                if let Some(place) = self.places.get_mut(index) {
                    place.name = name;
                    self.save_places();
                }
            }
            Some(Editing::Picking) | None => {}
        }
    }

    /// Takes a list merged with another copy's. A name being typed stays with its place, wherever
    /// that is now, and is dropped if the place has gone.
    pub fn take_places(&mut self, merged: Vec<Place>) {
        if let Some(Editing::Renaming { index, .. }) = &mut self.editing {
            match self.places.get(*index).and_then(|old| merged.iter().position(|p| same(p, old))) {
                Some(now) => *index = now,
                None => self.editing = None,
            }
        }
        self.places = merged;
    }

    pub fn remove_place(&mut self, index: usize) {
        if index < self.places.len() {
            self.places.remove(index);
            self.editing = None;
            self.save_places();
        }
    }

    /// Flies to a saved place, on the radar nearest to it, or an airport's already on show.
    pub fn visit(&mut self, index: usize) {
        let Some(at) = self.places.get(index).map(Place::at) else { return };
        let site = self.radar_over(at);
        if geo::distance_bearing(site.at, at).0 > geo::RANGE_M {
            self.notice = Some(("No radar here covers this place", self.now + NOTICE_SECONDS));
        } else {
            self.follow(site);
        }
        let mut to = Camera::around(at, 90_000.0, self.size);
        // Centre it in the part of the map the panel leaves clear. Halves make room for the panel.
        if !self.is_split() {
            to.pan(ui::PANEL_W / 2.0, 0.0);
        }
        self.fly(to);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An empty folder of the test's own.
    fn folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("doppler-{name}-{}", std::process::id()));
        std::fs::remove_dir_all(&folder).ok();
        folder
    }

    #[test]
    fn a_damaged_list_is_copied_before_it_is_replaced() {
        let folder = folder("damaged");
        let file = folder.join("places.json");
        assert_eq!(load(&file), (Vec::new(), false), "a first launch has nothing to report");

        let home = vec![Place::new("Home", Point::from_lat_lon(35.33, -97.49))];
        store(&file, &home, false).unwrap();
        assert_eq!(load(&file).0[0].name, "Home");
        for (damage, kept) in [("[{\"name\":\"Ho", "places-unreadable.json"), ("{}", "places-unreadable-2.json")] {
            std::fs::write(&file, damage).unwrap();
            assert_eq!(load(&file), (Vec::new(), true));
            store(&file, &home, true).unwrap();
            assert_eq!(std::fs::read_to_string(folder.join(kept)).unwrap(), damage);
            assert!(!load(&file).1);
        }
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_damaged_list_that_cannot_be_copied_is_left_alone() {
        let folder = folder("uncopied");
        // A folder in the file's place can't be read or copied as a file.
        let file = folder.join("places.json");
        std::fs::create_dir_all(&file).unwrap();
        assert!(load(&file).1);
        assert!(store(&file, &[], true).is_err());
        assert!(file.is_dir());
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn names_are_one_short_line_and_never_blank() {
        assert_eq!(tidy("  Mum\n and\tDad "), Some("Mum and Dad".into()));
        assert_eq!(tidy(" \n\u{7} "), None);
        assert_eq!(tidy(&"\u{e9}".repeat(200)).unwrap().chars().count(), NAME_MAX);
        assert_eq!(parse(r#"[{"name":" ","lat":35,"lon":-97}]"#).unwrap()[0].name, "Unnamed place");
    }

    #[test]
    fn a_place_is_clear_only_while_warnings_are_coming_in() {
        let mut s = State::new();
        let (inside, outside) = (Place::new("Home", Point::from_lat_lon(37.2, -87.2)), Place { zones: vec!["ILC001".into()], ..Place::new("Lake", Point::from_lat_lon(40.0, -90.0)) });
        assert_eq!(s.status(&outside), Status::Unknown, "nothing has loaded");

        let mut list = crate::alerts::parse(
            r#"{"features":[{"geometry":{"type":"Polygon","coordinates":[[[-88,37],[-87,37],[-87,38],[-88,37]]]},
            "properties":{"id":"a","areaDesc":"X","event":"Tornado Warning","expires":"2999-01-01T00:00:00Z"}}]}"#,
        )
        .unwrap();
        s.hear_warnings(Some(list.clone()));
        assert_eq!(s.status(&outside), Status::Clear);
        assert_eq!(s.status(&Place { zones: Vec::new(), ..outside.clone() }), Status::Unchecked { warnings: false }, "watches name zones");
        assert_eq!(s.status(&Place { zones: Vec::new(), outside: true, ..outside.clone() }), Status::Outside);
        s.warnings_incomplete = true;
        assert_eq!(s.status(&outside), Status::Incomplete, "one that can't be read may be there");
        s.warnings_incomplete = false;
        let shapeless = crate::alerts::Warning { rings: Vec::new(), ..list[0].clone() };
        s.warnings = std::sync::Arc::new(vec![shapeless]);
        assert_eq!(s.status(&Place { zones: Vec::new(), ..outside.clone() }), Status::Unchecked { warnings: true });
        s.hear_warnings(Some(list.clone()));
        assert!(matches!(s.status(&inside), Status::Warned(_, 0)));

        s.hear_warnings(None);
        assert_eq!(s.status(&outside), Status::Unknown);
        assert!(matches!(s.status(&inside), Status::Warned(_, 0)), "a lost connection doesn't lift a warning");
        list[0].expires = "2020-01-01T00:00:00Z".parse().unwrap();
        s.warnings = std::sync::Arc::new(list);
        assert_eq!(s.status(&inside), Status::Unknown, "it may have been extended, or not");
    }

    #[test]
    fn a_place_is_picked_named_renamed_and_removed() {
        let mut s = State::new();
        s.places.clear();
        s.size = [1280.0, 820.0];
        s.camera = Camera::around(Point::from_lat_lon(39.0, -98.0), 200_000.0, s.size);
        let type_name = |s: &mut State, name: &str| {
            *s.editing.as_mut().unwrap().name_mut().unwrap() = TextEdit::new(name);
            s.finish_editing();
        };

        s.toggle_measure();
        s.pick_place();
        assert!(s.measure.is_none(), "one click can't do both");
        s.click([700.0, 300.0], 1);
        type_name(&mut s, "  ");
        assert!(s.editing.is_some() && s.places.is_empty(), "a blank name keeps the field open");
        type_name(&mut s, "Home");
        assert!(s.editing.is_none());
        let [x, y] = s.camera.project(s.places[0].at(), s.size);
        assert!((x - 700.0).abs() < 0.1 && (y - 300.0).abs() < 0.1, "{x} {y}");

        s.rename_place(0);
        type_name(&mut s, "School");
        assert_eq!(s.places[0].name, "School");
        s.remove_place(0);
        assert!(s.places.is_empty());
    }

    #[test]
    fn places_survive_being_saved() {
        let places = vec![Place::new("Home", Point::from_lat_lon(35.33, -97.49))];
        let read = parse(&to_json(&places)).unwrap();
        assert_eq!(read[0].name, "Home");
        assert!((read[0].lat - 35.33).abs() < 1e-9 && (read[0].lon + 97.49).abs() < 1e-9);
    }

    #[test]
    fn a_damaged_list_is_not_an_empty_one() {
        assert_eq!(parse("[{"), None);
        assert_eq!(parse("[]"), Some(Vec::new()));
        assert_eq!(parse(r#"[{"name":"Nowhere","lat":900,"lon":0}]"#), Some(Vec::new()));
    }

    #[test]
    fn two_copies_of_the_app_keep_each_others_places() {
        let folder = folder("two-copies");
        let file = folder.join("places.json");
        let place = |n: &str| Place::new(n, Point::from_lat_lon(35.123456789, -97.987654321));
        let names = |places: &[Place]| places.iter().map(|p| p.name.clone()).collect::<Vec<_>>();
        let saved = [place("Home"), place("Work")];
        assert_eq!(names(&catch_up(&file, &saved, &saved).0), ["Home", "Work"], "a missing file has lost nothing");
        store(&file, &saved, false).unwrap();
        assert_eq!(names(&catch_up(&file, &saved, &[place("Home")]).0), ["Home"], "removed here");
        store(&file, &[place("Work"), place("School")], false).unwrap();
        assert_eq!(names(&catch_up(&file, &saved, &[place("Home"), place("Work"), place("Gym")]).0), ["Work", "Gym", "School"]);
        std::fs::write(&file, "[{").unwrap();
        let (kept, unreadable) = catch_up(&file, &saved, &saved);
        assert!(unreadable && names(&kept) == ["Home", "Work"], "damaged since, so a copy of it is kept");
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_name_being_typed_stays_with_its_place() {
        let place = |n: &str, lat: f64| Place::new(n, Point::from_lat_lon(lat, -97.0));
        let mut s = State::new();
        s.places = vec![place("Home", 35.0), place("Work", 36.0), place("Gym", 37.0)];
        s.rename_place(1);
        // Another copy removed one and added one, so there are as many as before.
        s.take_places(vec![place("Work", 36.0), place("Gym", 37.0), place("School", 38.0)]);
        assert!(matches!(s.editing, Some(Editing::Renaming { index: 0, .. })));
        s.take_places(vec![place("Gym", 37.0)]);
        assert!(s.editing.is_none(), "its place has gone");
        s.name_place(Point::from_lat_lon(35.5, -97.0));
        s.take_places(Vec::new());
        assert!(matches!(s.editing, Some(Editing::Naming { .. })), "a new place isn't on the list yet");
    }
}
