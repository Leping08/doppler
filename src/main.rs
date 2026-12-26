//! Doppler: live NEXRAD radar and National Weather Service warnings.
//!
//! Threads follow the radar, national and warning feeds and hand results to [`State`]; `ui` lays out the
//! interface over the map, which `gpu` draws from the same state.

mod alerts;
mod aside;
mod cells;
mod command;
mod compare;
mod dealias;
mod feed;
mod files;
mod forecast;
mod geo;
mod gpu;
mod layers;
mod level3;
mod location;
#[cfg(target_os = "macos")]
mod memory;
mod menu;
mod mosaic;
mod moving;
mod names;
mod national;
mod nearby;
mod net;
mod notify;
mod palette;
mod panel;
mod places;
mod prefs;
mod radar;
mod rainfall;
mod recovery;
mod rotation;
mod satellite;
mod section;
mod stations;
mod sun;
mod sweep;
mod theme;
mod tiles;
mod track;
mod ui;
mod units;
mod zones;

use std::cell::Cell;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use rune::{App, AppHandle, AppSpec, Cursor, Key, KeyEvent, Phase, PointerEvent, TextEdit, Titlebar, Tx};

use alerts::{Warning, Warnings};
use command::Command;
use compare::Side;
use geo::{Camera, Point, SITES, Site};
use layers::{Layer, Layers};
use location::{Location, Locator};
use moving::Moving;
use national::Mosaics;
use notify::{Notifier, Permission, Told};
use palette::{Moment, Product};
use places::{Editing, Place};
use radar::Radar;
use recovery::Machine;
use rotation::{Meter, Reading};
use theme::{Appearance, Theme};
use units::Units;

const FADE_SECONDS: f64 = 0.35;
const LOOP_FRAME_SECONDS: f64 = 0.16;
/// How long a loop rests on the newest scan before starting over.
const LOOP_REST_SECONDS: f64 = 1.1;
const NOTICE_SECONDS: f64 = 7.0;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Link {
    /// Waiting for a first answer, or for one after sleep or a lost network.
    #[default]
    Connecting,
    Live,
    /// The last try failed. The feed keeps trying.
    Offline,
}

/// The past hour of a loop.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum History {
    #[default]
    Loading,
    Complete,
    Failed,
}

/// What storm-relative velocity takes off, in metres per second east and north.
#[derive(Clone, Copy)]
pub enum Motion {
    /// The storm's own, from the selected warning.
    Storm([f32; 2]),
    /// That of the nearest storm with a warning, which others here roughly share.
    Nearest([f32; 2]),
    /// A storm cell's, as the radar tracks it.
    Cell([f32; 2]),
    /// The wind the radar measures at storm height, which storms roughly follow.
    Wind([f32; 2]),
}

impl Motion {
    pub fn velocity(self) -> [f32; 2] {
        match self {
            Self::Storm(v) | Self::Nearest(v) | Self::Cell(v) | Self::Wind(v) => v,
        }
    }
}

/// Two points being measured between. The second follows the pointer until it's set.
#[derive(Default)]
pub struct Measure {
    pub from: Option<Point>,
    pub to: Option<Point>,
    /// The end being dragged.
    pub grip: Option<End>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum End {
    From,
    To,
}

/// The radar search, open over the map.
pub struct Picker {
    pub query: TextEdit,
    pub index: usize,
}

pub struct State {
    /// The window clock, in seconds.
    now: f64,
    /// The window's size, for what's laid out in it.
    pub window: [f32; 2],
    /// Where the top bar's controls start, and the panels under them.
    pub lead: f32,
    /// The map's size: one half's while it's split.
    pub size: [f32; 2],
    pub camera: Camera,
    moving: Moving,
    pub pointer: Option<[f32; 2]>,

    pub site: &'static Site,
    pub hovered_site: Option<&'static Site>,
    pub radar: Radar,
    /// The product on show, or while the map is split, the one in the half in focus.
    pub product: Product,
    /// What the user chose for each half, left first, while the radar on show doesn't measure it all.
    put_away: Option<[Product; 2]>,
    pub smooth: bool,
    /// Velocities show with their folds undone.
    pub unfold: bool,

    /// The view shows the whole country rather than one radar.
    pub national: bool,
    mosaics: Mosaics,

    /// The past time on show, in Unix milliseconds; `None` follows the newest.
    at: Option<i64>,
    /// The time a paused loop rested on when its feed lost touch.
    held: Option<i64>,
    /// When a playing loop moves on.
    next_frame: Option<f64>,

    pub warnings: Warnings,
    /// A snapshot's made-up warnings stand in for the feed's.
    pub staged: bool,
    pub selected: Option<String>,
    pub list_open: bool,
    /// The list shows watches that cover none of the user's places.
    pub elsewhere_open: bool,
    pub picker: Option<Picker>,
    pub measure: Option<Measure>,
    pub rotation: Option<Meter>,
    pub section: Option<section::Section>,
    /// The map is split in two, with a product in each half.
    pub compare: Option<compare::Compare>,
    /// The half of the map the pointer is in.
    pub over: Option<Side>,
    /// What's drawn on the map besides the radar and warnings.
    pub layers: Layers,
    pub layers_open: bool,
    pub cells: cells::Cells,
    pub satellite: satellite::Satellite,
    pub stations: stations::Stations,
    pub rainfall: rainfall::Rainfall,
    pub forecast: forecast::view::Forecast,
    /// What reads the radar, while either of those hides it.
    aside: aside::Aside,
    pub sun: sun::Layer,
    pub tiles: tiles::Tiles,
    /// The radars that see the ground in view, while the user steps through them.
    pub nearby: Option<nearby::Nearby>,
    /// The ground the radar was stepped to for.
    chosen_for: Option<Point>,
    pub appearance: Appearance,
    /// The look on show, which `appearance` settles.
    pub theme: Theme,
    system_dark: bool,
    /// What the main and settings windows last heard about macOS being dark.
    heard_dark: [Cell<Option<bool>>; 2],
    pub units: Units,
    kept: prefs::Kept,
    settings_open: bool,

    /// Saved places, in the order they were added.
    pub places: Vec<Place>,
    /// There's a saved list that couldn't be read. It's kept beside the next one saved.
    pub places_unreadable: bool,
    /// As they were last read or saved.
    saved_places: Vec<Place>,
    pub places_open: bool,
    pub editing: Option<Editing>,
    /// Whether macOS lets alerts through, once it has said.
    pub permission: Option<Permission>,
    /// The alerts already posted.
    told: Vec<Told>,
    /// The warning a clicked alert is about, until it can be opened.
    clicked: Option<String>,
    pub location: Location,
    /// Something to tell the user, and when to stop.
    notice: Option<(&'static str, f64)>,

    app: Option<AppHandle<State>>,
    machine: Machine,
    notifier: Option<Notifier>,
    zone_finder: Option<zones::Finder>,
    menu: Option<menu::MenuBar>,
}

impl State {
    fn new() -> Self {
        Self::opened(prefs::Kept::load())
    }

    /// As it was left.
    fn opened(kept: prefs::Kept) -> Self {
        let mut state = Self::as_left(kept);
        let notice = state.notice;
        state.fit_products();
        // Nothing was just changed that would need explaining.
        state.notice = notice;
        state
    }

    fn as_left(kept: prefs::Kept) -> Self {
        let prefs = kept.saved.clone();
        let site = geo::site(&prefs.site).unwrap_or_else(|| geo::site("KTLX").expect("KTLX is embedded"));
        let system_dark = theme::system_dark();
        let (places, places_unreadable) = file(PLACES_FILE).map(|f| places::load(&f)).unwrap_or_default();
        let saved_places = places.clone();
        Self {
            now: 0.0,
            window: [0.0; 2],
            lead: 0.0,
            size: [0.0; 2],
            camera: Camera { center: site.at, zoom: 15.0 },
            moving: Moving::default(),
            pointer: None,
            site,
            hovered_site: None,
            radar: Radar { tilt: prefs.tilt, ..Radar::default() },
            product: prefs.product,
            put_away: None,
            smooth: prefs.smooth,
            unfold: prefs.unfold,
            national: prefs.view.is_some_and(|v| v.national),
            mosaics: Mosaics::default(),
            at: None,
            held: None,
            next_frame: None,
            warnings: Warnings::default(),
            staged: false,
            selected: None,
            list_open: false,
            elsewhere_open: false,
            picker: None,
            measure: None,
            rotation: None,
            section: None,
            compare: None,
            over: None,
            layers: prefs.layers,
            layers_open: false,
            cells: Default::default(),
            satellite: Default::default(),
            stations: Default::default(),
            rainfall: Default::default(),
            forecast: forecast::view::Forecast::kept(&prefs.forecast),
            aside: Default::default(),
            sun: Default::default(),
            tiles: Default::default(),
            nearby: None,
            chosen_for: None,
            appearance: prefs.appearance,
            theme: prefs.appearance.theme(system_dark),
            system_dark,
            heard_dark: Default::default(),
            units: prefs.units,
            settings_open: false,
            places,
            places_unreadable,
            saved_places,
            // Nothing is being watched, which the panel says.
            places_open: places_unreadable,
            editing: None,
            permission: None,
            told: Vec::new(),
            clicked: None,
            location: Location::default(),
            // The clock starts at nought.
            notice: kept.unreadable.then_some(("Couldn\u{2019}t read your settings, so they\u{2019}re back to the usual ones", NOTICE_SECONDS)),
            kept,
            app: None,
            machine: Machine::new(),
            notifier: None,
            zone_finder: None,
            menu: None,
        }
    }

    // ---- time and tilt

    /// When each frame of the loop began, oldest first, in Unix milliseconds.
    pub fn times(&self) -> Vec<i64> {
        if self.national { self.mosaics.list.iter().map(|m| m.ms).collect() } else { self.frames().map(|s| s.start_ms).collect() }
    }

    pub fn shown_ms(&self) -> Option<i64> {
        if self.national { self.mosaic().map(|m| m.ms) } else { self.scan().map(|s| s.start_ms) }
    }

    /// How much of the loop on show has loaded.
    pub fn history(&self) -> History {
        if self.national { self.mosaics.history } else { self.radar.history }
    }

    /// The newest scan is on show, and will keep being.
    pub fn at_newest(&self) -> bool {
        self.at.is_none()
    }

    pub fn is_playing(&self) -> bool {
        self.next_frame.is_some()
    }

    pub fn toggle_play(&mut self, tx: &mut Tx) {
        self.next_frame = if self.is_playing() { None } else { Some(self.now) };
        tx.request_poll();
    }

    /// Shows the loop's `index`th frame. The last one goes back to following the newest.
    pub fn show_frame(&mut self, index: usize) {
        let times = self.times();
        self.at = times.get(index).copied().filter(|_| index + 1 < times.len());
        self.forget_lost_cell();
    }

    pub fn frame_index(&self) -> usize {
        let shown = self.shown_ms();
        self.times().iter().position(|&t| Some(t) == shown).unwrap_or(0)
    }

    /// Pauses on the frame nearest a point along the timeline, from 0 an hour back to 1 now.
    pub fn scrub(&mut self, along: f32) {
        self.next_frame = None;
        let away = |ms: i64| (self.along(ms) - along).abs();
        let nearest = self.times().into_iter().enumerate().min_by(|a, b| away(a.1).total_cmp(&away(b.1))).map(|(i, _)| i);
        self.show_frame(nearest.unwrap_or(0));
    }

    /// Where a time sits on the timeline.
    pub fn along(&self, ms: i64) -> f32 {
        let newest = self.times().last().copied().unwrap_or(ms);
        1.0 - (newest - ms) as f32 / (feed::HISTORY_SECONDS * 1000) as f32
    }

    pub fn show_newest(&mut self) {
        (self.at, self.next_frame) = (None, None);
        self.forget_lost_cell();
    }

    /// Pauses, then moves by whole frames.
    pub fn step(&mut self, by: i32) {
        self.next_frame = None;
        let last = self.times().len().saturating_sub(1);
        self.show_frame(self.frame_index().saturating_add_signed(by as isize).min(last));
    }

    fn advance(&mut self) {
        let (index, count) = (self.frame_index(), self.times().len());
        let next = if index + 1 >= count { 0 } else { index + 1 };
        self.show_frame(next);
        let rest = if next + 1 >= count { LOOP_REST_SECONDS } else { LOOP_FRAME_SECONDS };
        self.next_frame = Some(self.now + rest);
    }

    /// Goes to the white map, or from it to the dark one. While matching the system that means this
    /// one from here on, until the user chooses to match again.
    pub fn toggle_theme(&mut self) {
        self.set_appearance(self.theme.other());
    }

    /// Goes round the dark, white and satellite maps.
    pub fn next_map(&mut self) {
        self.set_appearance(self.theme.next());
    }

    // ---- the product on show

    /// What the map and controls show: the national picture has only reflectivity.
    pub fn shown_product(&self) -> Product {
        if self.national { Product::Reflectivity } else { self.product }
    }

    /// Shows a product. One the national picture lacks goes to a radar that has it: the current
    /// one, or the nearest if that's out of view.
    pub fn choose(&mut self, product: Product) {
        self.show_radar();
        self.put(product);
        if self.national && product != Product::Reflectivity {
            self.leave_national();
        }
    }

    // ---- storm motion

    /// How storms here are moving: as the selected cell is, if the radar is sure of it, else as the
    /// selected warning says, else the nearest one, else with the wind.
    pub fn storm_motion(&self) -> Option<Motion> {
        const NEAR_M: f64 = 230_000.0;
        if let Some(motion) = self.selected_cell().filter(|c| c.steady).and_then(|c| c.motion) {
            return Some(Motion::Cell(motion));
        }
        let away = |w: &Warning| w.center().map(|at| geo::distance_bearing(self.site.at, at).0);
        let near = || {
            let moving = self.warnings.list.iter().filter_map(|w| Some((away(w)?, w.motion?)));
            moving.filter(|(m, _)| *m < NEAR_M).min_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, motion)| motion)
        };
        let wind = || {
            let winds = self.radar.scans.iter().filter_map(|s| s.sweeps[Moment::Velocity as usize].as_ref()?.wind);
            winds.max_by(|a, b| a.gates.total_cmp(&b.gates)).map(|w| Motion::Wind([w.east, w.north]))
        };
        self.selected_warning().filter(|w| away(w).is_some_and(|m| m < NEAR_M)).and_then(|w| w.motion).map(Motion::Storm).or_else(|| near().map(Motion::Nearest)).or_else(wind)
    }

    /// The motion taken off a product's velocities.
    pub fn motion_removed(&self, product: Product) -> [f32; 2] {
        self.storm_motion().filter(|_| product == Product::StormRelative).map_or([0.0; 2], Motion::velocity)
    }

    // ---- the places they care about

    /// Everywhere the user cares about: their saved places, then where they are, if it's known.
    pub fn watched(&self) -> Vec<Place> {
        self.places.iter().cloned().chain(self.location.place()).collect()
    }

    /// Keeps the saved places for the next launch.
    fn save_places(&mut self) {
        // Tests have no feed, and like snapshots must leave the user's places alone.
        if self.radar.feed.is_none() || rune::is_headless() {
            return;
        }
        let file = file(PLACES_FILE);
        let mut unreadable = self.places_unreadable;
        if let Some(file) = &file {
            let (places, damaged) = places::catch_up(file, &self.saved_places, &self.places);
            self.take_places(places);
            unreadable |= damaged;
        }
        match file.map(|f| places::store(&f, &self.places, unreadable)) {
            Some(Ok(())) => (self.places_unreadable, self.saved_places) = (false, self.places.clone()),
            _ => self.say("Couldn\u{2019}t save your places. Changes will be lost when Doppler quits"),
        }
    }

    /// Looks up the zones of every watched place that lacks them, however it came to be there. Cheap
    /// enough to call often: each is asked about once, and again a while after a failure.
    fn find_zones(&mut self) {
        // A scene's places are made up, and must not be saved over the user's.
        if rune::is_headless() || self.zone_finder.is_none() {
            return;
        }
        let unknown = self.watched().into_iter().filter(|p| p.zones.is_empty());
        for at in unknown.map(|p| zones::coordinates(p.at())).collect::<Vec<_>>() {
            if let Some(finder) = &mut self.zone_finder {
                finder.find(at, Instant::now());
            }
        }
    }

    /// Takes the zones found for some coordinates, unless every place there has since gone. None are
    /// found for a place the Weather Service doesn't cover.
    fn hear_zones(&mut self, at: &str, found: Option<Vec<String>>) {
        if let Some(finder) = &mut self.zone_finder {
            finder.heard(at, found.as_deref(), Instant::now());
        }
        let Some(found) = found else { return };
        self.location.hear_zones(at, &found);
        let mut changed = false;
        for place in self.places.iter_mut().filter(|p| p.zones.is_empty() && zones::coordinates(p.at()) == at) {
            place.zones.clone_from(&found);
            place.outside = found.is_empty();
            changed |= !found.is_empty();
        }
        if changed {
            self.save_places();
        }
        // A watch already in force may turn out to cover one of them.
        self.alert_places();
    }

    /// Puts a line at the top of the map for a few seconds.
    pub fn say(&mut self, notice: &'static str) {
        self.notice = Some((notice, self.now + NOTICE_SECONDS));
    }

    pub fn notice(&self) -> Option<&'static str> {
        let empty = self.measure.as_ref().is_some_and(|m| m.from.is_none());
        let picking = self.is_picking().then_some("Click the map where the place is");
        let unset = !self.national && self.rotation.as_ref().is_some_and(|r| r.at.is_none());
        let hint = empty.then_some("Click two points to measure between them");
        let hint = hint.or(self.sectioning().and_then(|s| match (s.line.from, s.line.to) {
            (None, _) => Some("Click two points to slice the storm between them"),
            (_, None) => Some("Click where the slice ends"),
            _ => None,
        }));
        self.notice.map(|n| n.0).or(picking).or(hint).or(unset.then_some("Click where inbound meets outbound to measure rotation"))
    }

    /// The feed behind what's on show.
    pub fn shown_link(&self) -> Link {
        if self.national { self.mosaics.link } else { self.radar.link }
    }

    pub fn selected_warning(&self) -> Option<&Warning> {
        self.warnings.list.iter().find(|w| Some(&w.key) == self.selected.as_ref())
    }

    /// Radars for the picker: matches for the query, else the ones nearest the view.
    pub fn matches(&self) -> Vec<&'static Site> {
        const SHOWN: usize = 7;
        let query = self.picker.as_ref().map(|p| p.query.text.trim().to_lowercase()).unwrap_or_default();
        let from = self.camera.center;
        let rank = |s: &Site| {
            let (id, name) = (s.id.to_lowercase(), s.name.to_lowercase());
            if id == query || id.get(1..) == Some(&query) {
                Some(0)
            } else if name.starts_with(&query) {
                Some(1)
            } else if id.contains(&query) || name.contains(&query) {
                Some(2)
            } else {
                None
            }
        };
        let mut found: Vec<(i32, f64, &Site)> =
            SITES.iter().filter_map(|s| Some((rank(s)?, geo::distance_bearing(from, s.at).0, s))).collect();
        found.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
        found.into_iter().take(SHOWN).map(|f| f.2).collect()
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

    pub fn open_picker(&mut self, tx: &mut Tx) {
        self.picker = Some(Picker { query: TextEdit::default(), index: 0 });
        tx.focus_when_shown("search", false);
    }

    fn site_at(&self, at: [f32; 2]) -> Option<&'static Site> {
        // A forecast isn't any radar's.
        if self.forecast.on {
            return None;
        }
        let away = |s: &Site| self.away(s.at, at);
        // Over the whole country an airport's is hidden, and would only be in the way of the one beside it.
        SITES.iter().filter(|s| away(s) < 10.0 && !(self.national && s.is_airport())).min_by(|a, b| away(a).total_cmp(&away(b)))
    }

    /// Puts away whatever takes the map's clicks, since only one thing can at a time.
    pub fn end_tools(&mut self) {
        (self.picker, self.editing, self.measure, self.rotation, self.section) = (None, None, None, None, None);
        self.aside.forget_tools();
    }

    // ---- measuring

    pub fn toggle_measure(&mut self) {
        let on = self.measure.is_some();
        self.end_tools();
        self.measure = (!on).then(Measure::default);
    }

    /// The points being measured between.
    pub fn measured(&self) -> Option<(Point, Point)> {
        self.span(self.measure.as_ref()?)
    }

    fn span(&self, m: &Measure) -> Option<(Point, Point)> {
        Some((m.from?, m.to.or_else(|| self.pointer.map(|at| self.snap(at)))?))
    }

    /// The line that takes the map's clicks and drags: the cross-section's or the measurement.
    fn ruling(&self) -> Option<&Measure> {
        self.sectioning().map(|s| &s.line).or(self.measure.as_ref())
    }

    fn ruling_mut(&mut self) -> Option<&mut Measure> {
        match &mut self.section {
            Some(section) if !self.national => Some(&mut section.line),
            _ => self.measure.as_mut(),
        }
    }

    /// The ground at a point on the map, or the radar or user's location it's close to.
    fn snap(&self, at: [f32; 2]) -> Point {
        let here = self.location.at.filter(|&p| self.away(p, at) < 10.0);
        here.or_else(|| self.site_at(at).map(|s| s.at)).unwrap_or_else(|| self.camera.unproject(at, self.size))
    }

    fn away(&self, p: Point, at: [f32; 2]) -> f32 {
        let [x, y] = self.camera.project(p, self.size);
        (x - at[0]).hypot(y - at[1])
    }

    /// The end of the line close enough to `at` to take hold of.
    fn end_at(&self, at: [f32; 2]) -> Option<End> {
        const REACH: f32 = 14.0;
        let m = self.ruling()?;
        let away = |p: Option<Point>| p.map_or(f32::INFINITY, |p| self.away(p, at));
        let (from, to) = (away(m.from), away(m.to));
        if from.min(to) > REACH { None } else { Some(if to <= from { End::To } else { End::From }) }
    }

    pub fn measuring_cursor(&self) -> Option<Cursor> {
        if self.metering().is_some() {
            return Some(Cursor::Crosshair);
        }
        let gripping = self.ruling()?.grip.is_some();
        let over = self.pointer.and_then(|at| self.end_at(at)).is_some();
        Some(if gripping { Cursor::Grabbing } else if over { Cursor::Grab } else { Cursor::Crosshair })
    }

    /// Drags an end of the measurement or cross-section, or a new one out from the first point. Anything else is
    /// left to pan the map.
    fn drag_measure(&mut self, phase: Phase, at: [f32; 2]) -> bool {
        let (ground, end) = (self.snap(at), self.end_at(at));
        let together = self.ruling().and_then(|m| self.span(m)).is_some_and(|(from, to)| self.away(from, self.camera.project(to, self.size)) < 4.0);
        let Some(m) = self.ruling_mut() else { return false };
        match phase {
            Phase::Down if m.from.is_none() => *m = Measure { from: Some(ground), to: Some(ground), grip: Some(End::To) },
            Phase::Down => m.grip = end,
            Phase::Move => match m.grip {
                Some(End::From) => m.from = Some(ground),
                Some(End::To) => m.to = Some(ground),
                None => return false,
            },
            Phase::Up => {
                let gripped = m.grip.take().is_some();
                // A click rather than a drag: the second point is still to come.
                if gripped && together {
                    m.to = None;
                }
                return gripped;
            }
        }
        if m.grip.is_some() {
            self.pointer = Some(at);
        }
        self.ruling().is_some_and(|m| m.grip.is_some())
    }

    /// Ends a drag that Escape or another window cut short: it isn't a click, and doesn't glide.
    fn drop_drag(&mut self) {
        self.moving.drag = None;
        let begun = |m: &Measure| m.grip.is_some() && self.span(m).is_some_and(|(from, to)| geo::distance_bearing(from, to).0 < 1.0);
        let begun = self.ruling().is_some_and(begun);
        if let Some(m) = self.ruling_mut() {
            if begun { *m = Measure::default() } else { m.grip = None }
        }
    }

    // ---- rotation

    /// The rotation meter, if it's in use. The national picture has no velocities, so over that it
    /// only waits for the radar to come back.
    pub fn metering(&self) -> Option<&Meter> {
        self.rotation.as_ref().filter(|_| !self.national)
    }

    /// Turns the rotation meter on, over a product that shows rotation, or off.
    pub fn toggle_rotation(&mut self) {
        if self.metering().is_some() {
            self.rotation = None;
            return;
        }
        self.end_tools();
        self.show_velocity();
        self.rotation = Some(Meter::default());
    }

    /// What the rotation meter makes of the scan on show, and where it's pointed.
    pub fn rotation_report(&self) -> Option<(Point, rotation::Report)> {
        let meter = self.metering()?;
        let motion = self.storm_motion().map_or([0.0; 2], Motion::velocity);
        Some((meter.at?, meter.read(self.site.at, self.scan()?, motion)?))
    }

    /// How high above the radar the velocities on show were measured, this far out.
    pub fn sweep_height_m(&self, ground_m: f64) -> Option<f64> {
        Some(self.scan()?.sweeps[Moment::Velocity as usize].as_ref()?.beam_height_m(ground_m))
    }

    /// The gates the meter measured between, inbound first.
    pub fn couplet(&self) -> Option<[Point; 2]> {
        let Reading::Couplet(c) = self.rotation_report()?.1.reading else { return None };
        Some([c.inbound, c.outbound].map(|spot| geo::destination(self.site.at, spot.ground_m, spot.bearing)))
    }

    fn click(&mut self, at: [f32; 2], clicks: u32) {
        let ground = self.camera.unproject(at, self.size);
        let snapped = self.snap(at);
        if self.is_picking() {
            // Never a radar's dot: a place saved miles off would be watched in the wrong spot.
            self.name_place(self.location.at.filter(|&p| self.away(p, at) < 10.0).unwrap_or(ground));
        } else if self.metering().is_some() {
            self.rotation = Some(Meter::at(ground));
        } else if let Some(m) = self.ruling_mut() {
            // With both points set, a click starts over from there.
            *m = match m.to {
                None => Measure { to: Some(snapped), ..std::mem::take(m) },
                Some(_) => Measure { from: Some(snapped), ..Measure::default() },
            };
        } else if clicks == 2 {
            let mut to = self.camera;
            to.zoom_about(1.0, at, self.size);
            self.fly(to);
        } else if let Some(site) = self.site_at(at) {
            self.open_site(site);
        } else if let Some(index) = ui::place_at(self, at) {
            self.open_places();
            self.visit(index);
        } else if let Some(id) = ui::cell_at(self, at).map(|c| c.id.clone()) {
            self.cells.selected = Some(id);
        } else if let Some(key) = self.warnings.list.iter().find(|w| w.contains(ground)).map(|w| w.key.clone()) {
            // Already in view: show its details without moving the map.
            (self.selected, self.cells.selected) = (Some(key), None);
            self.list_open = true;
        } else {
            (self.selected, self.cells.selected) = (None, None);
        }
    }

    // ---- map input

    pub fn on_pointer(&mut self, e: PointerEvent, tx: &mut Tx) {
        tx.instant();
        self.pointer = Some([e.x, e.y]);
        self.hovered_site = self.site_at([e.x, e.y]);
    }

    pub fn on_resize(&mut self, [_, _, w, h]: [f32; 4]) {
        let first = self.size[0] == 0.0;
        self.window = [w, h];
        self.size = self.map_place().1;
        if first {
            self.camera = self.left_at().unwrap_or_else(|| if self.national { geo::country(self.size) } else { self.home() });
            self.open_clicked();
        }
    }

    // ---- frames and keys

    fn poll(&mut self, now: f64, tx: &mut Tx) -> bool {
        let dt = (now - self.now).clamp(0.0, 0.05);
        // Ages and expiry times count along while nothing else moves.
        let ticked = now.floor() != self.now.floor();
        self.now = now;
        if ticked {
            self.find_zones();
            self.find_sun_zone();
            self.keep_prefs();
        }
        let moving = self.moving.step(&mut self.camera, self.size, now, dt);
        let was_national = self.national;
        self.update_view();
        let refitted = self.fit();
        self.check_nearby();
        self.keep_up(tx.window_visible());
        self.steer_satellite();
        self.steer_tiles();
        self.steer_forecast();
        let mixing = self.fade_national(dt);
        let mut turned = self.next_frame.is_some_and(|at| now >= at);
        if turned {
            self.advance();
            tx.instant();
        }
        if self.play_on() {
            turned = true;
            tx.instant();
        }
        self.notice = self.notice.filter(|n| now < n.1);
        let fading = self.radar_fading() || self.tiles_fading();
        if moving || refitted {
            tx.instant();
        }
        self.refresh_menu();
        if moving || fading || mixing {
            tx.wake_after(Duration::ZERO);
        } else {
            let due = [self.next_frame, self.forecast.next_frame.filter(|at| *at > now)].into_iter().flatten();
            tx.wake_at(due.fold(now.floor() + 1.0, f64::min));
        }
        moving || refitted || fading || mixing || ticked || turned || was_national != self.national
    }

    fn on_key(&mut self, e: &KeyEvent, tx: &mut Tx) -> bool {
        if e.is_command('k') {
            self.open_picker(tx);
            return true;
        }
        if e.is_command(',') {
            self.open_settings(tx);
            return true;
        }
        if e.mods.cmd || e.mods.ctrl {
            return false;
        }
        match &e.key {
            Key::Text(t) => match Command::for_key(t) {
                Some(command) => self.run(command, tx),
                None => return false,
            },
            Key::Left => self.run(Command::StepBack, tx),
            Key::Right => self.run(Command::StepForward, tx),
            Key::Up => self.run(Command::HigherTilt, tx),
            Key::Down => self.run(Command::LowerTilt, tx),
            Key::Escape if self.picker.is_some() => self.picker = None,
            Key::Escape if self.nearby_card().is_some() => self.close_nearby_card(),
            Key::Escape if self.metering().is_some() => self.rotation = None,
            Key::Escape if self.sectioning().is_some() => self.section = None,
            Key::Escape if self.measure.is_some() => self.measure = None,
            Key::Escape if self.editing.is_some() => self.editing = None,
            Key::Escape if self.layers_open => self.layers_open = false,
            Key::Escape if self.places_open => self.places_open = false,
            Key::Escape if self.forecast.credit_open => self.forecast.credit_open = false,
            Key::Escape if self.radar_hidden() => self.show_radar(),
            Key::Escape if self.selected_cell().is_some() => self.cells.selected = None,
            Key::Escape if self.selected.is_some() => self.selected = None,
            Key::Escape if self.list_open => self.list_open = false,
            _ => return false,
        }
        true
    }

    pub fn on_picker_key(&mut self, e: &KeyEvent) -> bool {
        let found = self.matches();
        let Some(picker) = &mut self.picker else { return false };
        match e.key {
            Key::Down => picker.index = (picker.index + 1).min(found.len().saturating_sub(1)),
            Key::Up => picker.index = picker.index.saturating_sub(1),
            Key::Escape => self.picker = None,
            Key::Enter => {
                if let Some(site) = found.get(picker.index).or(found.first()) {
                    self.open_site(site);
                }
            }
            _ => {
                picker.index = 0;
                return false;
            }
        }
        true
    }

    // ---- feeds

    /// Takes the alerts asked for at `asked_ms`, or that they couldn't be had. An answer that sat through a
    /// sleep is dropped: it's old, and the feed asks again on waking.
    fn hear_alerts(&mut self, asked_ms: i64, answer: Option<alerts::List>) {
        if alerts::is_overdue(asked_ms, recovery::now_ms()) {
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
        self.count_hidden(recovery::now_ms());
    }

    /// Takes a list that was asked for just now, with nothing missing.
    fn hear_warnings(&mut self, warnings: Option<Vec<Warning>>) {
        self.hear_alerts(recovery::now_ms(), warnings.map(|warnings| alerts::List { warnings, incomplete: false }));
    }
}

const PLACES_FILE: &str = "places.json";

fn file(name: &str) -> Option<PathBuf> {
    Some(files::folder()?.join(name))
}

fn start_feeds(app: AppHandle<State>) {
    let radar = app.clone();
    let feed = feed::start(move |site, update| radar.update(move |s, _| {
        s.hear_radar(site, update);
        s.refresh_menu();
    }));
    let warnings = app.clone();
    let warnings_feed = alerts::start(move |asked_ms, list| {
        warnings.update(move |s, _| {
            if !s.staged {
                s.hear_alerts(asked_ms, list);
            }
        })
    });
    let national = app.clone();
    let national_feed = mosaic::start(move |update| national.update(move |s, _| {
        s.hear_national(update);
        s.refresh_menu();
    }));
    let zoned = app.clone();
    let zone_finder = zones::Finder::start(move |at, found, time_zone| {
        zoned.update(move |s, _| {
            if found.is_some() || time_zone.is_some() {
                s.hear_time_zone(&at, time_zone.as_deref());
            }
            s.hear_zones(&at, found);
        })
    });
    Layer::ALL.into_iter().for_each(|layer| layer.start(&app));
    rainfall::start(&app);
    forecast::feed::start(&app);
    tiles::start(&app);
    let located = app.clone();
    let permitted = app.clone();
    let own = app.clone();
    app.update(move |s, _| {
        s.location.locator = Some(Locator::new(move |found| located.update(move |s, _| s.hear_location(found))));
        // A snapshot shows the permission its scene sets, and never posts.
        s.notifier = (!rune::is_headless()).then(|| Notifier::new(move |p| permitted.update(move |s, _| s.hear_permission(p))));
        s.check_alerts();
        s.zone_finder = Some(zone_finder);
        s.app = Some(own);
        s.radar.feed = Some(feed);
        s.warnings.feed = Some(warnings_feed);
        national_feed.send(mosaic::Show::of(s.mosaics.wanted)).ok();
        s.mosaics.feed = Some(national_feed);
        s.ask();
    });
}

#[cfg(target_os = "macos")]
#[global_allocator]
static MEMORY: memory::Memory = memory::Memory;

fn main() {
    let spec = AppSpec {
        min_size: Some((920.0, 560.0)),
        poll: Some(State::poll),
        on_key: Some(State::on_key),
        scenes: ui::SCENES,
        ..AppSpec::new("Doppler", (1280.0, 820.0), State::new, ui::view)
    };
    let app = App::new(spec)
        .titlebar(Titlebar::new(52.0).traffic_lights(20.0, 19.0))
        // Edit and Window. `menu` adds the rest.
        .standard_menus()
        // Alerts go on with the window closed. The Dock brings it back.
        .keep_running()
        .compositor(gpu::Map::default())
        .on_quit(|s: &mut State, _: &mut Tx| s.save_prefs())
        .on_power(State::on_power)
        .on_network_change(State::on_network)
        .settle_ready(Duration::from_secs(20), |s: &State| {
            // Without a network there is nothing to wait for.
            !s.online()
                || s.warnings.link == Link::Live
                    && (!s.national || !s.mosaics.list.is_empty())
                    && Layer::ALL.into_iter().all(|layer| s.is_layer_settled(layer))
                    && s.rainfall.settled()
                    && s.forecast_settled()
                    && s.tiles_settled()
                    && s.scan().is_some_and(|scan| Product::ALL.map(Product::moment).into_iter().filter(|&m| s.site.measures(m)).all(|m| scan.sweeps[m as usize].as_ref().is_some_and(|s| s.complete())))
        });
    app.handle().set_color_scheme(prefs::Kept::load().saved.appearance.scheme());
    notify::on_click(app.handle());
    notify::stay_prompt();
    menu::start(app.handle());
    start_feeds(app.handle());
    app.run();
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use sweep::{Format, Scan, Sweep};

    #[test]
    fn a_place_goes_where_the_map_was_clicked_even_beside_a_radar() {
        let mut s = State::new();
        s.size = [1280.0, 820.0];
        s.camera = geo::country(s.size);
        let [x, y] = s.camera.project(geo::site("KTLX").unwrap().at, s.size);
        let ground = s.camera.unproject([x + 9.0, y], s.size);
        s.pick_place();
        s.click([x + 9.0, y], 1);
        let Some(Editing::Naming { at, .. }) = &s.editing else { panic!("no name asked for") };
        assert!(geo::distance_bearing(ground, *at).0 < 100.0);
    }

    #[test]
    fn a_place_the_service_does_not_cover_is_said_to_be_outside() {
        let mut s = State::new();
        s.places = vec![Place::new("Toronto", Point::from_lat_lon(43.65, -79.38))];
        s.hear_zones("43.6500,-79.3800", Some(Vec::new()));
        assert_eq!(s.status(&s.places[0]), places::Status::Outside);
        s.hear_zones("43.6500,-79.3800", Some(vec!["NYC001".into()]));
        assert!(!s.places[0].outside, "the service was wrong");
    }

    #[test]
    fn measuring_takes_two_clicks_or_a_drag_and_its_ends_can_be_moved() {
        let mut s = State::new();
        s.size = [1280.0, 820.0];
        s.camera = Camera::around(Point::from_lat_lon(39.0, -98.0), 200_000.0, s.size);
        s.toggle_measure();
        let press = |s: &mut State, from: [f32; 2], to: [f32; 2]| {
            s.drag_measure(Phase::Down, from);
            s.drag_measure(Phase::Move, to);
            if !s.drag_measure(Phase::Up, to) {
                s.click(to, 1);
            }
        };
        let ends = |s: &State| {
            let m = s.measure.as_ref().unwrap();
            [m.from, m.to].map(|p| p.map(|p| s.camera.project(p, s.size).map(f32::round)))
        };

        // A hand moves a little during a click.
        press(&mut s, [500.0, 300.0], [502.0, 301.0]);
        assert_eq!(ends(&s), [Some([500.0, 300.0]), None]);
        press(&mut s, [800.0, 420.0], [800.0, 420.0]);
        assert_eq!(ends(&s), [Some([500.0, 300.0]), Some([800.0, 420.0])]);
        press(&mut s, [800.0, 420.0], [900.0, 240.0]);
        assert_eq!(ends(&s), [Some([500.0, 300.0]), Some([900.0, 240.0])]);

        press(&mut s, [400.0, 500.0], [400.0, 500.0]);
        assert_eq!(ends(&s), [Some([400.0, 500.0]), None], "a click starts over");
        s.measure = Some(Measure::default());
        press(&mut s, [400.0, 500.0], [600.0, 550.0]);
        assert_eq!(ends(&s), [Some([400.0, 500.0]), Some([600.0, 550.0])]);
    }

    #[test]
    fn the_rotation_meter_turns_measuring_off_and_shows_a_velocity() {
        let mut s = State::new();
        s.size = [1280.0, 820.0];
        s.toggle_measure();
        s.toggle_rotation();
        assert!(s.measure.is_none() && s.product == Product::StormRelative);
        s.click([400.0, 300.0], 1);
        assert!(s.rotation.as_ref().unwrap().at.is_some());
        s.toggle_measure();
        assert!(s.rotation.is_none());
        s.toggle_rotation();
        s.pick_place();
        assert!(s.rotation.is_none(), "the next click is for the place");
        s.product = Product::Velocity;
        s.toggle_rotation();
        assert!(s.product == Product::Velocity, "either velocity will do");
        s.toggle_rotation();
        assert!(s.rotation.is_none());
        // Over the national picture it's out of sight, so it can only be asked for.
        s.toggle_rotation();
        s.national = true;
        assert!(s.metering().is_none());
        s.toggle_rotation();
        assert!(s.rotation.is_some());
    }

    #[test]
    fn the_rotation_meter_follows_the_loop_and_forgets_its_point_at_another_radar() {
        let mut s = State::new();
        (s.site, s.size) = (geo::site("KTLX").unwrap(), [1280.0, 820.0]);
        let spot = rotation::Spot { ground_m: 60_000.0, bearing: 215.0 };
        let still = Format { rows: 720, gates: 400, first_gate_m: 2125.0, gate_m: 250.0, scale: 2.0, offset: 129.0, interval: 126.0 };
        let calm = Some(Arc::new(Sweep::made_up(Moment::Velocity, still, |_| 60_000, |_, _| Some(5.0))));
        let storm = rotation::example(spot, 360_000);
        let calm = Scan { id: (1, 0), tilt: 0.5, start_ms: 60_000, sweeps: [None, calm, None, None, None] };
        s.hear_radar(s.site, feed::Update::Scans(vec![calm, storm]));
        s.product = Product::Velocity;
        s.toggle_rotation();
        s.rotation = Some(Meter::at(geo::destination(s.site.at, spot.ground_m, spot.bearing)));
        assert!(s.couplet().is_some());
        s.step(-1);
        assert_eq!(s.rotation_report().unwrap().1.reading, Reading::Nothing);
        s.show_newest();
        assert!(s.couplet().is_some());
        s.follow(geo::site("KFWS").unwrap());
        assert!(s.rotation.as_ref().is_some_and(|r| r.at.is_none()));
    }

    #[test]
    fn a_clicked_alert_shows_the_newest_radar_with_nothing_in_the_way() {
        let mut s = State::new();
        (s.size, s.warnings.link) = ([1280.0, 820.0], Link::Live);
        s.warnings.list = Arc::new(alerts::examples());
        let key = s.warnings.list[0].key.clone();
        s.toggle_section();
        s.at = Some(5);
        s.show_rainfall(rainfall::Period::Day);
        s.clicked = Some(key.clone());
        s.open_clicked();
        assert_eq!(s.selected, Some(key));
        assert!(s.rainfall.shown.is_none() && s.section.is_none() && s.at_newest());
    }

    #[test]
    fn a_places_panel_takes_the_layers_panels_spot() {
        let mut s = State::new();
        s.toggle_layers();
        s.name_place(Point::from_lat_lon(35.3, -97.5));
        assert!(s.places_open && !s.layers_open);
    }

    #[test]
    fn a_press_cut_short_is_not_a_click() {
        let mut s = State::new();
        s.size = [1280.0, 820.0];
        s.toggle_measure();
        s.drag_measure(Phase::Down, [500.0, 300.0]);
        s.drop_drag();
        assert!(s.measure.as_ref().is_some_and(|m| m.from.is_none()), "still on, with nothing set");
        s.drag_measure(Phase::Down, [500.0, 300.0]);
        s.drag_measure(Phase::Move, [700.0, 300.0]);
        s.drop_drag();
        assert!(s.measured().is_some() && !s.drag_measure(Phase::Move, [100.0, 100.0]), "it has let go");
    }

    #[test]
    fn an_alert_without_a_shape_opens_without_moving_the_map() {
        let mut s = State::new();
        s.size = [1280.0, 820.0];
        s.warnings.list = Arc::new(alerts::examples());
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
    fn storm_motion_comes_only_from_an_alert_that_has_one() {
        let mut s = State::new();
        s.site = geo::site("KJAX").unwrap();
        let motion = |s: &State| s.storm_motion().map(|m| match m {
            Motion::Storm(v) | Motion::Nearest(v) => v,
            Motion::Cell(_) | Motion::Wind(_) => panic!("no radar data"),
        });
        let all = alerts::examples();
        s.warnings.list = Arc::new(all.iter().filter(|w| w.motion.is_none()).cloned().collect());
        assert_eq!(s.warnings.list.len(), 4);
        assert_eq!(motion(&s), None);
        s.warnings.list = Arc::new(all.clone());
        // The flash flood and the watch are nearby but still: the nearest storm's motion stands in.
        for still in all.iter().filter(|w| w.motion.is_none()) {
            s.selected = Some(still.key.clone());
            assert_eq!(motion(&s), all[0].motion);
            assert!(matches!(s.storm_motion(), Some(Motion::Nearest(_))), "said to be another storm's");
        }
    }

    #[test]
    fn zones_found_reach_every_place_there_and_no_other() {
        let mut s = State::new();
        let (home, away) = (Point::from_lat_lon(31.45, -82.885), Point::from_lat_lon(35.4676, -97.5164));
        s.location.at = Some(home);
        s.places = vec![Place::new("Home", home), Place::new("Away", away)];
        s.hear_zones("31.4500,-82.8850", None);
        assert!(s.watched().iter().all(|p| p.zones.is_empty()), "a failure leaves them unknown");
        s.hear_zones("31.4500,-82.8850", Some(vec!["GAC069".into()]));
        let zones: Vec<_> = s.watched().into_iter().map(|p| (p.name, p.zones.len())).collect();
        assert_eq!(zones, [("Home".into(), 1), ("Away".into(), 0), ("Your location".into(), 1)]);
    }

    #[test]
    fn hiding_the_other_watches_closes_the_one_being_read() {
        let mut s = State::new();
        s.places.clear();
        s.warnings.list = Arc::new(alerts::examples());
        s.selected = Some("KCHS.TO.A.0740".into());
        s.show_elsewhere(false);
        assert_eq!(s.selected, None);
        s.selected = Some(s.warnings.list[0].key.clone());
        s.show_elsewhere(false);
        assert!(s.selected.is_some(), "a warning isn't among them");
    }
}
