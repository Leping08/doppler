//! Doppler: live NEXRAD radar and National Weather Service warnings.
//!
//! Threads follow the radar, national and warning feeds and hand results to [`State`]; `ui` lays out the
//! interface over the map, which `gpu` draws from the same state.

// Windows would open a console beside the window.
#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]
// The map check has the map and none of the controls.
#![cfg_attr(feature = "check", allow(dead_code))]

mod alerts;
mod areas;
mod aside;
mod basemap;
mod cells;
#[cfg(feature = "check")]
mod check;
mod command;
mod compare;
mod dealias;
mod feed;
mod files;
mod fires;
mod forecast;
mod geo;
mod gpu;
mod hurricanes;
mod kinds;
mod layers;
mod level3;
mod limits;
mod location;
mod measuring;
#[cfg(target_os = "macos")]
mod memory;
mod menu;
mod menus;
mod mosaic;
mod motion;
mod moving;
mod names;
mod national;
mod nearby;
mod net;
mod notify;
mod palette;
mod panel;
mod picker;
mod places;
mod platform;
mod playback;
mod polling;
mod prefs;
mod radar;
mod rainfall;
mod recovery;
mod rotation;
mod satellite;
mod section;
mod sounding;
mod stations;
mod sun;
mod sweep;
mod theme;
mod threads;
mod tiles;
mod track;
mod ui;
mod units;
mod week;
mod widgets;
mod zones;

use std::cell::Cell;
use std::sync::mpsc::Sender;
use std::time::Duration;

use rune::{App, AppHandle, AppSpec, Key, KeyEvent, PointerEvent, Titlebar, Tx};

use alerts::{Source, Warning, Warnings};
use command::Command;
use compare::Side;
use geo::{Camera, Point, SITES, Site};
use layers::{Layer, Layers};
use location::Location;
use measuring::Measure;
use menus::Open;
use moving::Moving;
use national::Mosaics;
use notify::{Notifications, Notifier};
use palette::Product;
use picker::Picker;
use places::{Editing, Place};
use platform::Locator;
use playback::Playback;
use polling::Show;
use radar::Radar;
use recovery::Machine;
use rotation::Meter;
use theme::{Appearance, Theme};
use units::Units;

const FADE_SECONDS: f64 = 0.35;
const NOTICE_SECONDS: f64 = 7.0;
const SETTINGS_UNREADABLE: &str = "Couldn\u{2019}t read your settings, so they\u{2019}re back to the usual ones";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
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

pub struct State {
    /// The window clock, in seconds.
    now: f64,
    /// The window's size, for what's laid out in it.
    pub window: [f32; 2],
    /// Where the menus' buttons start in the top bar.
    pub menus_at: f32,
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

    playback: Playback,

    pub warnings: Warnings,
    /// A snapshot's made-up warnings stand in for the feed's.
    pub staged: bool,
    pub selected: Option<String>,
    pub list_open: bool,
    /// The list shows watches that cover none of the user's places.
    pub elsewhere_open: bool,
    /// The kinds of warning whose every one is listed, however many there are.
    pub open_groups: Vec<String>,
    pub picker: Option<Picker>,
    /// The menu, card or panel that's open.
    pub open: Option<Open>,
    /// The layer whose own choices show under it in the layers menu.
    pub options_of: Option<Layer>,
    /// How solid the clouds are is being set, which a phone puts the rest of its sheet out of the way for.
    pub clouds_held: bool,
    pub measure: Option<Measure>,
    pub rotation: Option<Meter>,
    pub section: Option<section::Section>,
    /// The map is split in two, with a product in each half.
    pub compare: Option<compare::Compare>,
    /// The half of the map the pointer is in.
    pub over: Option<Side>,
    /// What's drawn on the map.
    pub layers: Layers,
    pub cells: cells::Cells,
    pub satellite: satellite::Satellite,
    pub stations: stations::Stations,
    pub fires: fires::Fires,
    pub hurricanes: hurricanes::Hurricanes,
    pub rainfall: rainfall::Rainfall,
    pub forecast: forecast::view::Forecast,
    /// The air above a spot, as a forecast has it.
    pub soundings: sounding::Soundings,
    /// The next seven days somewhere.
    pub week: week::Week,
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
    /// What the main and settings windows last heard about the system being dark.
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
    pub editing: Option<Editing>,
    /// Where a tapped widget leads, until the map is laid out.
    headed: Option<widgets::Headed>,
    pub notifications: Notifications,
    pub location: Location,
    /// Something to tell the user, and when to stop.
    notice: Option<(&'static str, f64)>,
    /// The graphics card can't be used, and without it there's no map.
    pub undrawn: bool,

    app: Option<AppHandle<State>>,
    machine: Machine,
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
        let system_dark = platform::system_dark();
        let (places, places_unreadable) = places::file().map(|f| places::load(&f)).unwrap_or_default();
        let saved_places = places.clone();
        Self {
            now: 0.0,
            window: [0.0; 2],
            menus_at: 0.0,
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
            playback: Playback { pace: prefs.pace, ..Playback::default() },
            warnings: Warnings::default(),
            staged: false,
            selected: None,
            list_open: false,
            elsewhere_open: false,
            open_groups: Vec::new(),
            picker: None,
            // Nothing is being watched then, which the panel says.
            open: places_unreadable.then_some(Open::Places),
            options_of: None,
            clouds_held: false,
            measure: None,
            rotation: None,
            section: None,
            compare: None,
            over: None,
            layers: prefs.layers,
            cells: cells::Cells::default(),
            satellite: satellite::Satellite::new(limits::HERE.saves_mobile_data),
            stations: stations::Stations::default(),
            fires: fires::Fires::default(),
            hurricanes: hurricanes::Hurricanes::default(),
            rainfall: rainfall::Rainfall::default(),
            forecast: forecast::view::Forecast::kept(&prefs.forecast),
            soundings: sounding::Soundings::default(),
            week: week::Week::default(),
            aside: aside::Aside::default(),
            sun: sun::Layer::default(),
            tiles: tiles::Tiles::default(),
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
            editing: None,
            headed: None,
            notifications: Notifications::kept(),
            location: Location::default(),
            // The clock starts at nought.
            notice: kept.unreadable.then_some((SETTINGS_UNREADABLE, NOTICE_SECONDS)),
            undrawn: false,
            kept,
            app: None,
            machine: Machine::new(),
            zone_finder: None,
            menu: None,
        }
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

    /// The feed behind what's on show.
    pub fn shown_link(&self) -> Link {
        if self.national { self.mosaics.link } else { self.radar.link }
    }

    // ---- the line at the top

    /// Puts a line at the top of the map for a few seconds.
    pub fn say(&mut self, notice: &'static str) {
        self.notice = Some((notice, self.now + NOTICE_SECONDS));
    }

    pub fn notice(&self) -> Option<&'static str> {
        let said = self.notice.map(|(words, _)| words);
        said.or(self.undrawn.then_some("The graphics card can\u{2019}t draw the map. Warnings and alerts still work"))
            .or_else(|| self.place_hint())
            .or_else(|| self.tool_hint())
    }

    /// What to click while a place is being chosen.
    fn place_hint(&self) -> Option<&'static str> {
        if self.is_picking() {
            return Some(ui::press("Click the map where the place is", "Tap the map where the place is"));
        }
        // On a computer the week's panel says it.
        (ui::on_a_phone() && self.is_picking_week()).then_some("Tap the map where you want the next 7 days")
    }

    /// What to click for the tool in use, until it has all it needs.
    fn tool_hint(&self) -> Option<&'static str> {
        if self.measure.as_ref().is_some_and(|m| m.from.is_none()) {
            return Some(ui::press("Click two points to measure between them", "Tap two points to measure between them"));
        }
        let slice = self.sectioning().map(|s| &s.line);
        if slice.is_some_and(|line| line.from.is_none()) {
            return Some(ui::press("Click two points to slice the storm between them", "Tap two points to slice the storm between them"));
        }
        if slice.is_some_and(|line| line.to.is_none()) {
            return Some(ui::press("Click where the slice ends", "Tap where the slice ends"));
        }
        if self.soundings.on.as_ref().is_some_and(|on| on.at.is_none()) {
            return Some(ui::press("Click the map to see the air above that spot", "Tap the map to see the air above that spot"));
        }
        let unset = self.metering().is_some_and(|meter| meter.at.is_none());
        unset.then(|| ui::press("Click where inbound meets outbound to measure rotation", "Tap where inbound meets outbound to measure rotation"))
    }

    // ---- the pointer

    fn site_at(&self, at: [f32; 2]) -> Option<&'static Site> {
        // A forecast isn't any radar's, and in the satellite's view there's none to choose between.
        if self.forecast.on || !self.layers.radar {
            return None;
        }
        let away = |s: &Site| self.away(s.at, at);
        // Over the whole country an airport's is hidden, and would only be in the way of the one beside it.
        let reach = ui::reach(10.0);
        SITES.iter().filter(|s| away(s) < reach && !(self.national && s.is_airport())).min_by(|a, b| away(a).total_cmp(&away(b)))
    }

    /// Puts away whatever takes the map's clicks, since only one thing can at a time.
    pub fn end_tools(&mut self) {
        (self.picker, self.editing, self.measure, self.rotation, self.section) = (None, None, None, None, None);
        self.close_sounding();
        if self.is_picking_week() {
            self.close_week();
        }
        self.aside.forget_tools();
    }

    /// Only one thing on the map has its card open at a time.
    pub fn close_cards(&mut self) {
        (self.cells.selected, self.fires.selected, self.hurricanes.selected) = (None, None, None);
    }

    fn click(&mut self, at: [f32; 2], clicks: u32) {
        if self.close_menu() {
            return;
        }
        // A phone's sheet leaves too little of the map to do anything else there.
        if ui::on_a_phone() && self.is_open(Open::Week) && !self.is_picking_week() {
            return self.close_week();
        }
        let ground = self.camera.unproject(at, self.size);
        if self.use_tool(at, ground) {
            return;
        }
        if clicks == 2 {
            let mut to = self.camera;
            to.zoom_about(1.0, at, self.size);
            return self.fly(to);
        }
        if !self.open_mark(at) && !self.open_area(ground) {
            self.close_cards();
            self.selected = None;
        }
    }

    /// Gives a click to whatever is waiting for a spot on the map, and says whether anything was.
    fn use_tool(&mut self, at: [f32; 2], ground: Point) -> bool {
        let snapped = self.snap(at);
        if self.is_picking() {
            // Never a radar's dot: a place saved miles off would be watched in the wrong spot.
            self.name_place(self.location.at.filter(|&p| self.away(p, at) < 10.0).unwrap_or(ground));
        } else if self.is_picking_week() {
            self.open_week_at(ground);
        } else if self.metering().is_some() {
            self.rotation = Some(Meter::at(ground));
        } else if self.soundings.on.is_some() {
            self.sound(ground);
            ui::show_clear(self, ground);
        } else if let Some(line) = self.ruling_mut() {
            // With both points set, a click starts over from there.
            *line = match line.to {
                None => Measure { to: Some(snapped), ..std::mem::take(line) },
                Some(_) => Measure { from: Some(snapped), ..Measure::default() },
            };
        } else {
            return false;
        }
        true
    }

    /// Opens the mark at a point, if there's one: a radar, a place, a storm cell, a hurricane or a fire.
    fn open_mark(&mut self, at: [f32; 2]) -> bool {
        if let Some(site) = self.site_at(at) {
            self.open_site(site);
        } else if let Some(index) = ui::place_at(self, at) {
            self.open = Some(Open::Places);
            self.visit(index);
        } else if let Some(id) = ui::cell_at(self, at).map(|cell| cell.id.clone()) {
            self.close_cards();
            self.cells.selected = Some(id);
        } else if let Some(id) = ui::hurricane_at(self, at).map(|hurricane| hurricane.id.clone()) {
            self.select_hurricane(id);
        } else if let Some(id) = ui::fire_at(self, at).map(|fire| fire.id.clone()) {
            self.select_fire(id);
        } else {
            return false;
        }
        true
    }

    /// Opens whatever covers the ground at a point, if anything does: a warning, burned land or a hurricane's cone.
    fn open_area(&mut self, ground: Point) -> bool {
        if let Some(key) = self.warning_at(ground, |w| !w.kind.is_other()) {
            self.read_warning(key);
        } else if let Some(id) = ui::burned_at(self, ground).map(|fire| fire.id.clone()) {
            self.select_fire(id);
        } else if let Some(id) = ui::cone_at(self, ground).map(|hurricane| hurricane.id.clone()) {
            self.select_hurricane(id);
        } else if let Some(key) = self.warning_at(ground, |w| w.kind.is_other() && Some(&w.key) != self.selected.as_ref()) {
            // These can cover half the map, so anything smaller comes first, and a second click puts one away.
            self.read_warning(key);
        } else {
            return false;
        }
        true
    }

    fn select_fire(&mut self, id: String) {
        self.close_cards();
        self.fires.selected = Some(id);
    }

    /// The most pressing warning on the map at a point.
    fn warning_at(&self, ground: Point, wanted: impl Fn(&Warning) -> bool) -> Option<String> {
        self.warnings.list.iter().find(|w| wanted(w) && self.is_on_map(w) && w.contains(ground)).map(|w| w.key.clone())
    }

    /// Shows the details of a warning that's already in view, without moving the map.
    fn read_warning(&mut self, key: String) {
        self.close_cards();
        self.selected = Some(key);
        self.list_open = true;
    }

    pub fn on_pointer(&mut self, e: PointerEvent, tx: &mut Tx) {
        tx.instant();
        self.pointer = Some([e.x, e.y]);
        self.hovered_site = self.site_at([e.x, e.y]);
    }

    pub fn on_resize(&mut self, [_, _, w, h]: [f32; 4]) {
        let first = self.size[0] == 0.0;
        self.window = [w, h];
        // Halves of an upright phone would be slivers.
        if ui::on_a_phone() && w < h && self.is_split() {
            self.toggle_compare();
        }
        self.size = self.map_size();
        if first {
            self.camera = self.left_at().unwrap_or_else(|| if self.national { geo::country(self.size) } else { self.home() });
            self.open_clicked();
            self.go_where_headed();
        }
    }

    // ---- frames and keys

    fn poll(&mut self, now: f64, tx: &mut Tx) -> bool {
        let dt = (now - self.now).clamp(0.0, 0.05);
        let ticked = self.tick(now);
        let moving = self.moving.step(&mut self.camera, self.size, now, dt);
        let was_national = self.national;
        self.update_view();
        let refitted = self.fit();
        self.check_nearby();
        self.keep_up(tx.window_visible());
        self.steer_feeds();
        let mixing = self.fade_national(dt);
        let turned = self.play_loop() | self.play_on();
        let resting = self.rest_clouds();
        self.notice = self.notice.filter(|(_, ends)| now < *ends);
        let fading = self.is_radar_fading() || self.are_tiles_fading();
        let jumped = moving || refitted || turned;
        if jumped {
            tx.instant();
        }
        self.refresh_menu();
        let animating = moving || fading || mixing || resting;
        self.wake_again(animating, tx);
        jumped || animating || ticked || was_national != self.national
    }

    /// Moves the clock on, and says whether a new second began: ages and expiry times count along while nothing else moves.
    fn tick(&mut self, now: f64) -> bool {
        let ticked = now.floor() != self.now.floor();
        self.now = now;
        if ticked {
            self.find_zones();
            self.find_sun_zone();
            self.keep_prefs();
            self.tend_week();
        }
        ticked
    }

    /// Tells the feeds that follow the view what it needs now.
    fn steer_feeds(&mut self) {
        self.steer_satellite();
        self.steer_tiles();
        self.steer_forecast();
        self.steer_sounding();
    }

    /// Asks for the next poll: at once while something moves, or else when something is next due.
    fn wake_again(&self, animating: bool, tx: &mut Tx) {
        if animating {
            return tx.wake_after(Duration::ZERO);
        }
        let next_second = self.now.floor() + 1.0;
        let due = [self.playback.next_frame, self.forecast.next_frame.filter(|at| *at > self.now), self.sounding_due()];
        tx.wake_at(due.into_iter().flatten().fold(next_second, f64::min));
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
        // Android's Back comes as Escape.
        if e.key == Key::Escape && ui::on_a_phone() && ui::go_back(self) {
            return true;
        }
        match &e.key {
            Key::Text(text) => {
                let Some(command) = Command::for_key(text) else { return false };
                self.run_or_explain(command, tx);
            }
            Key::Left => self.run(Command::StepBack, tx),
            Key::Right => self.run(Command::StepForward, tx),
            Key::Up => self.run_or_explain(Command::HigherTilt, tx),
            Key::Down => self.run_or_explain(Command::LowerTilt, tx),
            Key::Escape => return self.close_topmost(),
            _ => return false,
        }
        true
    }

    /// Closes one thing, the topmost first, and says whether there was anything to close.
    fn close_topmost(&mut self) -> bool {
        if self.picker.is_some() {
            self.picker = None;
        } else if self.close_menu() {
            return true;
        } else if self.nearby_card().is_some() {
            self.close_nearby_card();
        } else if self.metering().is_some() {
            self.rotation = None;
        } else if self.sectioning().is_some() {
            self.section = None;
        } else if self.measure.is_some() {
            self.measure = None;
        } else if self.soundings.on.is_some() {
            self.close_sounding();
        } else if self.editing.is_some() {
            self.editing = None;
        } else if self.has_side_panel() {
            self.open = None;
        } else if self.forecast.credit_open {
            self.forecast.credit_open = false;
        } else if self.selected_fire().is_some() {
            self.fires.selected = None;
        } else if self.selected_hurricane().is_some() {
            self.hurricanes.selected = None;
        } else if self.is_replaced() {
            self.show_live();
        } else if self.selected_cell().is_some() {
            self.cells.selected = None;
        } else if self.selected.is_some() {
            self.selected = None;
        } else if self.list_open {
            self.list_open = false;
        } else {
            return false;
        }
        true
    }

    /// There's nothing more to wait for, for a snapshot.
    fn is_settled(&self) -> bool {
        // Without a network there is nothing to wait for.
        if !self.is_online() {
            return true;
        }
        let has_radar = !self.layers.radar || (!self.national || !self.mosaics.list.is_empty()) && self.is_radar_settled();
        self.warnings.link() == Link::Live
            && has_radar
            && Layer::ALL.into_iter().all(|layer| self.is_layer_settled(layer))
            && self.rainfall.is_settled()
            && self.is_forecast_settled()
            && self.is_sounding_settled()
            && self.is_week_settled()
            && self.are_tiles_settled()
    }
}

// ---- the feeds

fn start_feeds(app: AppHandle<State>) {
    let radar = start_radar(&app);
    let [storms, others] = [Source::Storms, Source::Others].map(|source| start_warnings(source, &app));
    let national = start_national(&app);
    let zone_finder = start_zone_finder(&app);
    Layer::ALL.into_iter().for_each(|layer| layer.start(&app));
    rainfall::start(&app);
    forecast::feed::start(&app);
    sounding::start(&app);
    week::start(&app);
    tiles::start(&app);
    let own = app.clone();
    app.update(move |s, _| {
        s.location.locator = Some(locator(&own));
        // A snapshot shows the permission its scene sets, and never posts.
        s.notifications.notifier = (!rune::is_headless()).then(|| notifier(&own));
        s.check_alerts();
        s.zone_finder = Some(zone_finder);
        s.app = Some(own);
        s.radar.feed = Some(radar);
        (s.warnings.storms.feed, s.warnings.others.feed) = (Some(storms), Some(others));
        s.mosaics.feed = Some(national);
        s.tell_national(Show::of(s.mosaics.wanted));
        s.ask();
    });
}

fn start_radar(app: &AppHandle<State>) -> feed::Feed {
    let app = app.clone();
    feed::start(move |site, update| {
        app.update(move |s, _| {
            s.hear_radar(site, update);
            s.refresh_menu();
        })
    })
}

fn start_warnings(source: Source, app: &AppHandle<State>) -> Sender<alerts::Ask> {
    let app = app.clone();
    alerts::start(source, move |asked_ms, list| {
        app.update(move |s, _| {
            if !s.staged {
                s.hear_alerts(source, asked_ms, list);
            }
        })
    })
}

fn start_national(app: &AppHandle<State>) -> Sender<Show> {
    let app = app.clone();
    mosaic::start(move |update| {
        app.update(move |s, _| {
            s.hear_national(update);
            s.refresh_menu();
        })
    })
}

fn start_zone_finder(app: &AppHandle<State>) -> zones::Finder {
    let app = app.clone();
    zones::Finder::start(move |at, found, time_zone| {
        app.update(move |s, _| {
            if found.is_some() || time_zone.is_some() {
                s.hear_time_zone(&at, time_zone.as_deref());
            }
            s.hear_zones(&at, found);
        })
    })
}

fn locator(app: &AppHandle<State>) -> Locator {
    let app = app.clone();
    Locator::new(move |found| app.update(move |s, _| s.hear_location(found)))
}

fn notifier(app: &AppHandle<State>) -> Notifier {
    let app = app.clone();
    Notifier::new(move |permission| app.update(move |s, _| s.hear_permission(permission)))
}

// ---- the app

#[cfg(target_os = "macos")]
#[global_allocator]
static MEMORY: memory::Memory = memory::Memory;

#[cfg(all(target_os = "android", not(feature = "check")))]
rune::android_main!(main);
#[cfg(all(target_os = "android", feature = "check"))]
rune::android_main!(check::main);

fn main() {
    if !platform::begin() {
        return;
    }
    #[cfg(feature = "check")]
    if std::env::args().any(|arg| arg == "--map-check") {
        return check::main();
    }
    let app = app();
    app.handle().set_color_scheme(prefs::Kept::load().saved.appearance.scheme());
    notify::on_click(app.handle());
    platform::stay_prompt();
    if platform::HAS_MENU_BAR {
        menu::start(app.handle());
    }
    start_feeds(app.handle());
    platform::run(app);
}

/// The app and its window, with nothing started yet.
fn app() -> App<State> {
    let spec = AppSpec {
        // On a small screen, the controls at the bottom matter more than room between them and the top.
        min_size: Some((ui::LEAST_W, platform::that_fits((ui::LEAST_W, 560.0)).1)),
        poll: Some(State::poll),
        on_key: Some(State::on_key),
        scenes: ui::SCENES,
        ..AppSpec::new("Doppler", platform::that_fits((1280.0, 820.0)), State::new, ui::view)
    };
    let app = App::new(spec)
        .titlebar(Titlebar::new(52.0).traffic_lights(20.0, 19.0))
        // Alerts go on with the window closed. The Dock, or Windows' icon by the clock, brings it back.
        .keep_running()
        .compositor(gpu::Map::default())
        .on_quit(|s: &mut State, _: &mut Tx| s.save_prefs())
        .on_power(State::on_power)
        .on_network_change(State::on_network)
        .on_open_url(|s: &mut State, link: &str, _: &mut Tx| s.hear_link(link))
        .settle_ready(Duration::from_secs(20), State::is_settled);
    // Edit and Window. `menu` adds the rest.
    if platform::HAS_MENU_BAR { app.standard_menus() } else { app }
}
