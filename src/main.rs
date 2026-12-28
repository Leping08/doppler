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
use radar::Radar;
use recovery::Machine;
use rotation::Meter;
use theme::{Appearance, Theme};
use units::Units;

const FADE_SECONDS: f64 = 0.35;
const NOTICE_SECONDS: f64 = 7.0;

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
            cells: Default::default(),
            satellite: satellite::Satellite::new(limits::HERE.saves_mobile_data),
            stations: Default::default(),
            fires: Default::default(),
            hurricanes: Default::default(),
            rainfall: Default::default(),
            forecast: forecast::view::Forecast::kept(&prefs.forecast),
            soundings: Default::default(),
            week: Default::default(),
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
            editing: None,
            headed: None,
            notifications: Notifications::kept(),
            location: Location::default(),
            // The clock starts at nought.
            notice: kept.unreadable.then_some(("Couldn\u{2019}t read your settings, so they\u{2019}re back to the usual ones", NOTICE_SECONDS)),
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

    /// Puts a line at the top of the map for a few seconds.
    pub fn say(&mut self, notice: &'static str) {
        self.notice = Some((notice, self.now + NOTICE_SECONDS));
    }

    pub fn notice(&self) -> Option<&'static str> {
        let empty = self.measure.as_ref().is_some_and(|m| m.from.is_none());
        let picking = self.is_picking().then(|| ui::press("Click the map where the place is", "Tap the map where the place is"));
        // On a computer the week's panel says it.
        let picking = picking.or((ui::on_a_phone() && self.is_picking_week()).then_some("Tap the map where you want the next 7 days"));
        let unset = !self.national && self.rotation.as_ref().is_some_and(|r| r.at.is_none());
        let hint = empty.then(|| ui::press("Click two points to measure between them", "Tap two points to measure between them"));
        let hint = hint.or(self.sectioning().and_then(|s| match (s.line.from, s.line.to) {
            (None, _) => Some(ui::press("Click two points to slice the storm between them", "Tap two points to slice the storm between them")),
            (_, None) => Some(ui::press("Click where the slice ends", "Tap where the slice ends")),
            _ => None,
        }));
        let hint = hint.or(self
            .soundings
            .on
            .as_ref()
            .filter(|on| on.at.is_none())
            .map(|_| ui::press("Click the map to see the air above that spot", "Tap the map to see the air above that spot")));
        let undrawn = self.undrawn.then_some("The graphics card can\u{2019}t draw the map. Warnings and alerts still work");
        self.notice
            .map(|n| n.0)
            .or(undrawn)
            .or(picking)
            .or(hint)
            .or(unset.then(|| ui::press("Click where inbound meets outbound to measure rotation", "Tap where inbound meets outbound to measure rotation")))
    }

    /// The feed behind what's on show.
    pub fn shown_link(&self) -> Link {
        if self.national { self.mosaics.link } else { self.radar.link }
    }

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
            self.open = Some(Open::Places);
            self.visit(index);
        } else if let Some(id) = ui::cell_at(self, at).map(|c| c.id.clone()) {
            self.close_cards();
            self.cells.selected = Some(id);
        } else if let Some(id) = ui::hurricane_at(self, at).map(|h| h.id.clone()) {
            self.select_hurricane(id);
        } else if let Some(id) = ui::fire_at(self, at).map(|fire| fire.id.clone()) {
            self.close_cards();
            self.fires.selected = Some(id);
        } else if let Some(key) = self.warning_at(ground, |w| !w.kind.is_other()) {
            self.read_warning(key);
        } else if let Some(id) = ui::burned_at(self, ground).map(|fire| fire.id.clone()) {
            self.close_cards();
            self.fires.selected = Some(id);
        } else if let Some(id) = ui::cone_at(self, ground).map(|h| h.id.clone()) {
            self.select_hurricane(id);
        } else if let Some(key) = self.warning_at(ground, |w| w.kind.is_other() && Some(&w.key) != self.selected.as_ref()) {
            // These can cover half the map, so anything smaller comes first, and a second click puts one away.
            self.read_warning(key);
        } else {
            self.close_cards();
            self.selected = None;
        }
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
        // Ages and expiry times count along while nothing else moves.
        let ticked = now.floor() != self.now.floor();
        self.now = now;
        if ticked {
            self.find_zones();
            self.find_sun_zone();
            self.keep_prefs();
            self.tend_week();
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
        self.steer_sounding();
        let mixing = self.fade_national(dt);
        let turned = self.play_loop() | self.play_on();
        let resting = self.rest_clouds();
        self.notice = self.notice.filter(|n| now < n.1);
        let fading = self.is_radar_fading() || self.is_tiles_fading();
        if moving || refitted || turned {
            tx.instant();
        }
        self.refresh_menu();
        if moving || fading || mixing || resting {
            tx.wake_after(Duration::ZERO);
        } else {
            let due = [self.playback.next_frame, self.forecast.next_frame.filter(|at| *at > now), self.sounding_due()].into_iter().flatten();
            tx.wake_at(due.fold(now.floor() + 1.0, f64::min));
        }
        moving || refitted || fading || mixing || resting || ticked || turned || was_national != self.national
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
            Key::Text(t) => match Command::for_key(t) {
                Some(command) => self.run_or_explain(command, tx),
                None => return false,
            },
            Key::Left => self.run(Command::StepBack, tx),
            Key::Right => self.run(Command::StepForward, tx),
            Key::Up => self.run_or_explain(Command::HigherTilt, tx),
            Key::Down => self.run_or_explain(Command::LowerTilt, tx),
            Key::Escape if self.picker.is_some() => self.picker = None,
            Key::Escape if self.close_menu() => {}
            Key::Escape if self.nearby_card().is_some() => self.close_nearby_card(),
            Key::Escape if self.metering().is_some() => self.rotation = None,
            Key::Escape if self.sectioning().is_some() => self.section = None,
            Key::Escape if self.measure.is_some() => self.measure = None,
            Key::Escape if self.soundings.on.is_some() => self.close_sounding(),
            Key::Escape if self.editing.is_some() => self.editing = None,
            Key::Escape if self.is_open(Open::Places) || self.is_open(Open::Week) => self.open = None,
            Key::Escape if self.forecast.credit_open => self.forecast.credit_open = false,
            Key::Escape if self.selected_fire().is_some() => self.fires.selected = None,
            Key::Escape if self.selected_hurricane().is_some() => self.hurricanes.selected = None,
            Key::Escape if self.is_replaced() => self.show_live(),
            Key::Escape if self.selected_cell().is_some() => self.cells.selected = None,
            Key::Escape if self.selected.is_some() => self.selected = None,
            Key::Escape if self.list_open => self.list_open = false,
            _ => return false,
        }
        true
    }
}

fn start_feeds(app: AppHandle<State>) {
    let radar = app.clone();
    let feed = feed::start(move |site, update| {
        radar.update(move |s, _| {
            s.hear_radar(site, update);
            s.refresh_menu();
        })
    });
    let [storms_feed, others_feed] = [Source::Storms, Source::Others].map(|source| {
        let warnings = app.clone();
        alerts::start(source, move |asked_ms, list| {
            warnings.update(move |s, _| {
                if !s.staged {
                    s.hear_alerts(source, asked_ms, list);
                }
            })
        })
    });
    let national = app.clone();
    let national_feed = mosaic::start(move |update| {
        national.update(move |s, _| {
            s.hear_national(update);
            s.refresh_menu();
        })
    });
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
    sounding::start(&app);
    week::start(&app);
    tiles::start(&app);
    let located = app.clone();
    let permitted = app.clone();
    let own = app.clone();
    app.update(move |s, _| {
        s.location.locator = Some(Locator::new(move |found| located.update(move |s, _| s.hear_location(found))));
        // A snapshot shows the permission its scene sets, and never posts.
        s.notifications.notifier = (!rune::is_headless()).then(|| Notifier::new(move |p| permitted.update(move |s, _| s.hear_permission(p))));
        s.check_alerts();
        s.zone_finder = Some(zone_finder);
        s.app = Some(own);
        s.radar.feed = Some(feed);
        (s.warnings.storms.feed, s.warnings.others.feed) = (Some(storms_feed), Some(others_feed));
        s.mosaics.feed = Some(national_feed);
        s.tell_national(polling::Show::of(s.mosaics.wanted));
        s.ask();
    });
}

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
        .settle_ready(Duration::from_secs(20), |s: &State| {
            // Without a network there is nothing to wait for.
            !s.is_online()
                || s.warnings.link() == Link::Live
                    && (!s.layers.radar || (!s.national || !s.mosaics.list.is_empty()) && s.is_radar_settled())
                    && Layer::ALL.into_iter().all(|layer| s.is_layer_settled(layer))
                    && s.rainfall.is_settled()
                    && s.is_forecast_settled()
                    && s.is_sounding_settled()
                    && s.is_week_settled()
                    && s.is_tiles_settled()
        });
    // Edit and Window. `menu` adds the rest.
    let app = if platform::HAS_MENU_BAR { app.standard_menus() } else { app };
    app.handle().set_color_scheme(prefs::Kept::load().saved.appearance.scheme());
    notify::on_click(app.handle());
    platform::stay_prompt();
    if platform::HAS_MENU_BAR {
        menu::start(app.handle());
    }
    start_feeds(app.handle());
    platform::run(app);
}
