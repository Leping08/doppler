//! What Doppler remembers from one launch to the next, besides the user's places.

use std::cell::Cell;
use std::io;
use std::path::Path;

use rune::{Cx, Tx};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::geo::{self, Camera, Point};
use crate::layers::{CLOUD_SOLIDITY, Layers};
use crate::palette::Product;
use crate::playback::Pace;
use crate::radar::LOWEST_TILT;
use crate::theme::Appearance;
use crate::units::Units;
use crate::{State, files, forecast, ui};

const FILE: &str = "settings.json";
/// Where versions up to 0.2 kept the radar and the look.
const OLD_SITE_FILE: &str = "site";
const OLD_THEME_FILE: &str = "theme";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    pub appearance: Appearance,
    pub units: Units,
    pub smooth: bool,
    /// Velocities show with their folds undone.
    pub unfold: bool,
    pub layers: Layers,
    pub site: String,
    pub product: Product,
    pub tilt: f32,
    pub view: Option<View>,
    pub forecast: forecast::view::Kept,
    pub pace: Pace,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            appearance: Appearance::default(),
            units: Units::default(),
            smooth: true,
            unfold: true,
            layers: Layers::default(),
            site: "KTLX".into(),
            product: Product::Reflectivity,
            tilt: LOWEST_TILT,
            view: None,
            forecast: forecast::view::Kept::default(),
            pace: Pace::default(),
        }
    }
}

/// The ground the map covered, which holds in a window of any size.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct View {
    lat: f64,
    lon: f64,
    /// From the centre to the nearer edges.
    radius_m: f64,
    pub national: bool,
}

impl View {
    fn of(camera: Camera, size: [f32; 2], national: bool) -> Self {
        let radius_m = size[0].min(size[1]) as f64 / 2.0 / camera.scale() / camera.center.per_metre();
        // To about a metre: finer than that is only noise, which would look like a change.
        let round = |degrees: f64| (degrees * 1e5).round() / 1e5;
        Self { lat: round(camera.center.lat()), lon: round(camera.center.lon()), radius_m: radius_m.round(), national }
    }

    fn center(self) -> Point {
        Point::from_lat_lon(self.lat, self.lon)
    }

    /// The map can go there.
    fn makes_sense(self) -> bool {
        let mut camera = Camera { center: self.center(), zoom: geo::MIN_ZOOM };
        // Panning holds the centre to where the map goes.
        camera.pan(0.0, 0.0);
        camera.center == self.center() && (10.0..20_000_000.0).contains(&self.radius_m)
    }
}

/// Reads saved settings. A value that's missing, or that this version can't read, falls back to its
/// default without losing the others. `None` when nothing can be read at all.
fn parse(json: &str) -> Option<Prefs> {
    let saved: serde_json::Map<String, Value> = serde_json::from_str(json).ok()?;
    let mut whole = serde_json::to_value(Prefs::default()).expect("settings are plain data");
    merge(&mut whole, "", saved);
    let mut prefs: Prefs = serde_json::from_value(whole).ok()?;
    let usual = Prefs::default();
    if !(0.0..=90.0).contains(&prefs.tilt) {
        prefs.tilt = usual.tilt;
    }
    prefs.layers.cloud_solidity = prefs.layers.cloud_solidity.clamp(*CLOUD_SOLIDITY.start(), *CLOUD_SOLIDITY.end());
    prefs.view = prefs.view.filter(|v| v.makes_sense());
    // A radar that's gone gives way to the one nearest the map it left.
    if geo::site(&prefs.site).is_none() {
        prefs.site = prefs.view.map_or(usual.site, |v| geo::nearest_site(v.center()).id.into());
        prefs.tilt = usual.tilt;
    }
    Some(prefs)
}

/// Puts each saved value in its place under the JSON pointer `at`, where it fits.
fn merge(whole: &mut Value, at: &str, saved: serde_json::Map<String, Value>) {
    for (key, value) in saved {
        let place = format!("{at}/{key}");
        match (whole.pointer_mut(&place), value) {
            (Some(Value::Object(_)), Value::Object(inner)) => merge(whole, &place, inner),
            (Some(slot), value) => {
                let usual = std::mem::replace(slot, value);
                if Prefs::deserialize(&*whole).is_err() {
                    *whole.pointer_mut(&place).expect("it was just there") = usual;
                }
            }
            (None, _) => {}
        }
    }
}

/// Settings to save over a file that may hold some only a newer version knows, which stay.
fn to_json(prefs: &Prefs, over: Option<String>) -> String {
    let mut whole: Value = over.and_then(|json| serde_json::from_str(&json).ok()).filter(Value::is_object).unwrap_or(Value::Null);
    lay(&mut whole, serde_json::to_value(prefs).expect("settings are plain data"));
    serde_json::to_string_pretty(&whole).expect("settings are plain data")
}

fn lay(under: &mut Value, over: Value) {
    match (under, over) {
        (Value::Object(under), Value::Object(over)) => over.into_iter().for_each(|(key, value)| lay(under.entry(key).or_insert(Value::Null), value)),
        (under, over) => *under = over,
    }
}

/// The saved settings, and whether there's a file that couldn't be read.
fn load(folder: &Path) -> (Prefs, bool) {
    match std::fs::read_to_string(folder.join(FILE)) {
        Ok(json) => parse(&json).map_or_else(|| (old(folder), true), |prefs| (prefs, false)),
        Err(error) => (old(folder), error.kind() != io::ErrorKind::NotFound),
    }
}

/// What versions up to 0.2 remembered.
fn old(folder: &Path) -> Prefs {
    let read = |name: &str| std::fs::read_to_string(folder.join(name)).ok().map(|text| text.trim().to_owned());
    let usual = Prefs::default();
    Prefs {
        appearance: read(OLD_THEME_FILE).and_then(|id| serde_json::from_value(Value::String(id)).ok()).unwrap_or(usual.appearance),
        site: read(OLD_SITE_FILE).filter(|id| geo::site(id).is_some()).unwrap_or(usual.site),
        ..usual
    }
}

/// The settings as last saved, and what stands in the way of saving them again.
pub struct Kept {
    pub saved: Prefs,
    /// A change seen a moment ago, which may still be going on.
    changing: Option<Prefs>,
    pub unreadable: bool,
    /// The user has been told they can't be saved.
    failed: bool,
}

impl Kept {
    pub fn load() -> Self {
        let (saved, unreadable) = files::folder().map(|folder| load(&folder)).unwrap_or_default();
        Self { unreadable, ..Self::of(saved) }
    }

    fn of(saved: Prefs) -> Self {
        Self { saved, changing: None, unreadable: false, failed: false }
    }

    fn store(&self, file: &Path, prefs: &Prefs) -> io::Result<()> {
        let there = std::fs::read_to_string(file).ok();
        files::replace(file, &to_json(prefs, there), self.unreadable)
    }

    /// Whether to save, asked about once a second: only for a change that has held since last time.
    fn is_settled(&mut self, now: Prefs) -> bool {
        if now == self.saved {
            self.changing = None;
            return false;
        }
        let held = self.changing.as_ref() == Some(&now);
        self.changing = Some(now);
        held
    }
}

impl State {
    pub fn prefs(&self) -> Prefs {
        Prefs {
            appearance: self.appearance,
            units: self.units,
            smooth: self.smooth,
            unfold: self.unfold,
            layers: self.layers,
            site: self.site.id.into(),
            // What the user chose, even while an airport radar can't show it.
            product: self.put_away.map_or(self.product, |[left, right]| self.focus().pick(left, right)),
            tilt: self.radar.tilt,
            // Until the map is laid out, it's still where it was left.
            view: if self.size[0] == 0.0 { self.kept.saved.view } else { Some(View::of(self.bound_for(), self.size, self.national)) },
            forecast: self.forecast.to_keep(),
            pace: self.playback.pace,
        }
    }

    /// The view to reopen at, in a window of this size. A scene may have gone somewhere else.
    pub fn left_at(&self) -> Option<Camera> {
        let view = self.kept.saved.view.filter(|v| v.national == self.national && self.kept.saved.site == self.site.id)?;
        Some(Camera::around(view.center(), view.radius_m, self.size))
    }

    /// Saves any change that has settled. The map can move for a while, so this waits for it to stop.
    pub fn keep_prefs(&mut self) {
        let now = self.prefs();
        if self.kept.is_settled(now) {
            self.save_prefs();
        }
    }

    /// Saves any change now.
    pub fn save_prefs(&mut self) {
        // As with places: tests have no feed, and snapshots must leave the user's settings alone.
        if self.radar.feed.is_none() || rune::is_headless() {
            return;
        }
        let now = self.prefs();
        if now == self.kept.saved && !self.kept.failed {
            return;
        }
        let stored = files::folder().is_some_and(|folder| self.kept.store(&folder.join(FILE), &now).is_ok());
        // A failure waits for the next change, or for quitting, before trying again.
        self.kept.saved = now;
        if stored {
            (self.kept.unreadable, self.kept.failed) = (false, false);
        } else if !std::mem::replace(&mut self.kept.failed, true) {
            self.say("Couldn\u{2019}t save your settings. Changes will be lost when Doppler quits");
        }
    }

    // ---- the look

    /// Goes to the white map, or from it to the dark one. While matching the system that means this
    /// one from here on, until the user chooses to match again.
    pub fn toggle_theme(&mut self) {
        self.set_appearance(self.theme.other());
    }

    /// Goes round the dark, white and satellite maps.
    pub fn next_map(&mut self) {
        self.set_appearance(self.theme.next());
    }

    pub fn set_appearance(&mut self, appearance: Appearance) {
        self.appearance = appearance;
        self.theme = appearance.theme(self.system_dark);
        // Every window, and the menus.
        if let Some(app) = &self.app {
            app.set_color_scheme(appearance.scheme());
        }
    }

    fn hear_system(&mut self, dark: bool) {
        self.system_dark = dark;
        if self.appearance == Appearance::System {
            self.theme = self.appearance.theme(dark);
        }
    }

    // ---- the window

    /// Opens the settings window, or brings it forward.
    pub fn open_settings(&mut self, tx: &mut Tx) {
        if !std::mem::replace(&mut self.settings_open, true) {
            tx.open_shared_window(ui::settings::window());
        }
        tx.focus_window(ui::settings::KEY);
    }
}

/// Follows macOS between dark and light. Only a window's view hears of it, so each passes on what it
/// `heard`, once: a hidden window can be behind the times, and mustn't argue with the others.
pub fn follow_system(s: &State, heard: &Cell<Option<bool>>, cx: &Cx<State>) {
    let dark = cx.system_dark();
    if let Some(app) = s.app.as_ref().filter(|_| heard.get() != Some(dark)) {
        heard.set(Some(dark));
        app.update_if(move |s, _| {
            let was = s.theme;
            s.hear_system(dark);
            s.theme != was
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::playback::{Ending, Speed};
    use crate::theme::Theme;
    use crate::units::{Distance, Temperature, Wind};
    use rune::{App, AppSpec, Env, Key, KeyEvent, Mods, Runtime};
    use std::path::PathBuf;

    fn temporary(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("doppler-settings-{name}-{}", std::process::id()));
        std::fs::remove_dir_all(&folder).ok();
        std::fs::create_dir_all(&folder).unwrap();
        folder
    }

    fn changed() -> Prefs {
        Prefs {
            appearance: Appearance::System,
            units: Units { distance: Distance::Kilometres, wind: Wind::MetresPerSecond, ..Units::default() },
            smooth: false,
            unfold: false,
            layers: Layers { cells: true, names: false, cloud_solidity: 45, ..Layers::default() },
            site: "KBHX".into(),
            product: Product::StormRelative,
            tilt: 1.32,
            view: Some(View { lat: 40.5, lon: -124.3, radius_m: 90_000.0, national: false }),
            forecast: crate::forecast::view::Kept { model: "ifs".into(), field: crate::forecast::field::Field::Wind },
            pace: Pace { speed: Speed::Double, ending: Ending::Rock },
        }
    }

    #[test]
    fn the_other_warnings_show_for_someone_whose_settings_are_from_before_them() {
        assert!(serde_json::from_str::<crate::layers::Layers>(r#"{"cells":true}"#).unwrap().warnings);
    }

    #[test]
    fn clouds_are_as_solid_as_ever_until_someone_says_and_never_vanish() {
        let solidity = |json: &str| parse(json).unwrap().layers.cloud_solidity;
        assert_eq!(solidity(r#"{"layers": {"satellite": true}}"#), 100, "from before there was a choice");
        for (saved, opened) in [("45", 45), ("0", 20), ("250", 100), ("-3", 100), ("\"thin\"", 100)] {
            assert_eq!(solidity(&format!(r#"{{"layers": {{"cloud_solidity": {saved}}}}}"#)), opened, "{saved}");
        }
        assert_eq!(Layers::default().cloud_opacity(), 1.0, "exactly, so that they look as they did");
    }

    /// The app as it opens with these settings.
    fn opened(saved: &str) -> State {
        let mut s = State::new();
        s.layers = parse(saved).unwrap().layers;
        s
    }

    #[test]
    fn settings_from_older_versions_open_where_they_say() {
        assert!(!opened(r#"{"layers": {"cells": true}}"#).is_radar_hidden(), "from before the satellite had a view");
        let s = opened(r#"{"layers": {"satellite": true, "clouds": "visible"}}"#);
        assert!(!s.is_radar_hidden() && s.layers.satellite && s.layers.clouds == crate::satellite::kind::Kind::Visible, "clouds under the radar stay there");
        // The radar could be turned off by itself, with or without clouds.
        for clouds in [false, true] {
            let mut s = opened(&format!(r#"{{"layers": {{"radar": false, "satellite": {clouds}}}}}"#));
            assert!(s.is_satellite_view() && s.is_layer_on(crate::layers::Layer::Satellite));
            s.show_radar();
            assert_eq!(s.layers.satellite, clouds);
        }
    }

    #[test]
    fn the_app_reopens_with_the_radar_or_the_satellite_whichever_was_on_last() {
        let views = [State::show_radar as fn(&mut State), State::show_satellite];
        let over = [(|_| {}) as fn(&mut State), |s| s.show_rainfall(crate::rainfall::Period::Day), State::show_forecast];
        for (satellite, show) in [false, true].into_iter().zip(views) {
            for cover in over {
                let mut s = State::new();
                show(&mut s);
                cover(&mut s);
                let again = opened(&to_json(&s.prefs(), None));
                assert_eq!((again.is_satellite_view(), again.is_replaced(), again.layers.satellite), (satellite, false, false));
            }
        }
    }

    #[test]
    fn settings_come_back_as_they_were_saved() {
        let folder = temporary("round");
        assert_eq!(load(&folder), (Prefs::default(), false), "a first launch");
        let file = folder.join(FILE);
        files::replace(&file, &serde_json::to_string(&changed()).unwrap(), false).unwrap();
        assert_eq!(load(&folder), (changed(), false));
        std::fs::remove_dir_all(folder).ok();
    }

    #[test]
    fn a_partial_or_newer_file_keeps_what_can_be_read() {
        assert_eq!(parse("{}"), Some(Prefs::default()));
        let prefs = parse(
            r#"{"smooth": false, "appearance": "sepia", "radar_loops": [1, 2], "tilt": "high", "product": "velocity",
            "units": {"distance": "leagues", "temperature": "celsius", "pressure": "mb"}, "layers": {"cells": true, "lightning": true}, "pace": {"speed": "double", "ending": "shuffle"}, "a/b~": 1}"#,
        );
        let expected = Prefs {
            smooth: false,
            product: Product::Velocity,
            units: Units { temperature: Temperature::Celsius, ..Units::default() },
            layers: Layers { cells: true, ..Layers::default() },
            pace: Pace { speed: Speed::Double, ..Pace::default() },
            ..Prefs::default()
        };
        assert_eq!(prefs, Some(expected));
        assert_eq!(parse(r#"{"units": 4, "layers": null, "view": {"lat": 40}}"#), Some(Prefs::default()));
    }

    #[test]
    fn a_radar_tilt_or_view_that_makes_no_sense_is_ignored() {
        let json = r#"{"site": "KXXX", "tilt": -4, "smooth": false}"#;
        assert_eq!(parse(json), Some(Prefs { smooth: false, ..Prefs::default() }));
        for (lat, lon, radius) in
            [("91", "-97", "90000"), ("35", "97", "90000"), ("0", "-97", "90000"), ("35", "-97", "0"), ("35", "-97", "1e300"), ("35", "-97", "-5")]
        {
            let json = format!(r#"{{"view": {{"lat": {lat}, "lon": {lon}, "radius_m": {radius}, "national": false}}}}"#);
            assert_eq!(parse(&json).unwrap().view, None, "{json}");
        }
    }

    #[test]
    fn a_damaged_file_is_kept_beside_the_new_one() {
        let folder = temporary("damaged");
        let file = folder.join(FILE);
        for (i, damage) in ["", "{\"smooth\": fal", "[]", "null"].into_iter().enumerate() {
            std::fs::write(&file, damage).unwrap();
            assert_eq!(load(&folder), (Prefs::default(), true), "from {damage:?}");
            files::replace(&file, &serde_json::to_string(&changed()).unwrap(), true).unwrap();
            let kept = folder.join(if i == 0 { "settings-unreadable.json".into() } else { format!("settings-unreadable-{}.json", i + 1) });
            assert_eq!(std::fs::read_to_string(kept).unwrap(), damage);
            assert_eq!(load(&folder), (changed(), false));
        }
        std::fs::write(&file, [0xff, 0xfe, 0x00]).unwrap();
        assert!(load(&folder).1, "not even text");
        std::fs::remove_dir_all(folder).ok();
    }

    #[test]
    fn the_radar_and_look_move_over_from_the_old_files() {
        let folder = temporary("old");
        std::fs::write(folder.join(OLD_SITE_FILE), "KBHX\n").unwrap();
        std::fs::write(folder.join(OLD_THEME_FILE), "light").unwrap();
        let moved = Prefs { appearance: Appearance::Light, site: "KBHX".into(), ..Prefs::default() };
        assert_eq!(load(&folder), (moved, false));
        std::fs::write(folder.join(FILE), r#"{"site": "KFWS"}"#).unwrap();
        assert_eq!(load(&folder).0, Prefs { site: "KFWS".into(), ..Prefs::default() }, "the new file has the last word");
        std::fs::remove_file(folder.join(FILE)).unwrap();
        std::fs::write(folder.join(OLD_SITE_FILE), "nowhere").unwrap();
        std::fs::write(folder.join(OLD_THEME_FILE), "").unwrap();
        assert_eq!(load(&folder), (Prefs::default(), false));
        std::fs::remove_dir_all(folder).ok();
    }

    /// The app as it opens with these settings, in a window of this size.
    fn reopened(prefs: Prefs, size: [f32; 2]) -> State {
        let mut s = State::opened(Kept::of(prefs));
        s.on_resize([0.0, 0.0, size[0], size[1]]);
        s
    }

    #[test]
    fn the_map_reopens_over_the_same_ground_in_a_window_of_any_size() {
        let first = reopened(changed(), [1280.0, 820.0]);
        assert_eq!((first.site.id, first.product, first.radar.tilt), ("KBHX", Product::StormRelative, 1.32));
        assert_eq!(first.prefs(), changed(), "reopening changes nothing");
        let small = reopened(changed(), [920.0, 560.0]);
        assert_eq!(small.prefs(), changed());
        assert!(small.camera.zoom < first.camera.zoom);
        let fresh = reopened(Prefs::default(), [1280.0, 820.0]);
        assert_eq!(fresh.camera, fresh.home());
    }

    #[test]
    fn the_national_view_reopens_as_the_national_view() {
        let mut s = reopened(Prefs { product: Product::Velocity, ..changed() }, [1280.0, 820.0]);
        s.camera = geo::country(s.size);
        s.update_view();
        let left = s.prefs();
        for size in [[1280.0, 820.0], [920.0, 560.0], [2560.0, 1300.0]] {
            let mut s = reopened(left.clone(), size);
            assert!(s.national);
            s.update_view();
            assert!(s.national && s.site.id == "KBHX" && s.product == Product::Velocity, "in {size:?}");
        }
    }

    #[test]
    fn a_clicked_alert_still_opens_its_warning() {
        let mut s = State::opened(Kept::of(changed()));
        s.warnings.list = std::sync::Arc::new(crate::alerts::examples());
        let key = s.warnings.list.iter().find(|w| w.center().is_some()).unwrap().key.clone();
        s.notifications.clicked = Some(key.clone());
        s.on_resize([0.0, 0.0, 1280.0, 820.0]);
        assert!(s.selected == Some(key) && s.moving.flight.is_some());
    }

    #[test]
    fn a_change_is_saved_once_it_settles() {
        let mut kept = Kept::of(Prefs::default());
        let moved = |tilt: f32| Prefs { tilt, ..Prefs::default() };
        assert!(!kept.is_settled(moved(1.0)));
        assert!(!kept.is_settled(moved(2.0)), "still going");
        assert!(kept.is_settled(moved(2.0)));
        kept.saved = moved(2.0);
        assert!(!kept.is_settled(moved(2.0)));
        assert!(!kept.is_settled(moved(3.0)));
        assert!(!kept.is_settled(moved(2.0)), "it went back");
        assert!(!kept.is_settled(moved(3.0)));
    }

    #[test]
    fn a_radar_that_is_gone_gives_way_to_the_nearest() {
        let saved = parse(r#"{"site": "KXXX", "tilt": 4.0, "view": {"lat": 40.7, "lon": -74.0, "radius_m": 90000, "national": false}}"#).unwrap();
        assert_eq!((saved.site.as_str(), saved.tilt), ("KDIX", Prefs::default().tilt));
        assert!(saved.view.is_some());
        assert_eq!(parse(r#"{"site": "KXXX"}"#).unwrap().site, Prefs::default().site);
    }

    #[test]
    fn what_a_newer_version_saved_is_kept() {
        let newer = r#"{"site": "KICT", "lightning": true, "layers": {"cells": true, "lightning": true}}"#;
        let mut prefs = parse(newer).unwrap();
        prefs.site = "KFWS".into();
        let saved: Value = serde_json::from_str(&to_json(&prefs, Some(newer.into()))).unwrap();
        assert_eq!(
            (&saved["lightning"], &saved["layers"]["lightning"], &saved["layers"]["cells"], &saved["site"]),
            (&true.into(), &true.into(), &true.into(), &"KFWS".into())
        );
        assert_eq!(parse(&to_json(&prefs, Some("not json".into()))), Some(prefs));
    }

    /// The whole app with no window, and none of its feeds.
    fn app() -> Runtime<State> {
        let spec = AppSpec { on_key: Some(State::on_key), ..AppSpec::new("Doppler", (1280.0, 820.0), State::new, ui::view) };
        let app = App::new(spec).keep_running();
        let handle = app.handle();
        app.handle().update(move |s, _| s.app = Some(handle));
        let mut rt = app.headless_runtime((1280.0, 820.0), Env::new(true, 1.0));
        frames(&mut rt, 0.0);
        rt
    }

    fn frames(rt: &mut Runtime<State>, from: f64) {
        for i in 0..4 {
            rt.frame(from + i as f64 / 60.0);
        }
    }

    #[test]
    fn the_settings_window_opens_once_and_closes_without_the_app() {
        let mut rt = app();
        rt.update(|s, tx| s.open_settings(tx));
        frames(&mut rt, 1.0);
        rt.update(|s, tx| s.open_settings(tx));
        frames(&mut rt, 2.0);
        assert_eq!(rt.shared_window_keys(), [ui::settings::KEY]);
        assert_eq!(rt.focused_window_key(), Some(ui::settings::KEY));
        assert!(rt.request_close_window(ui::settings::KEY));
        frames(&mut rt, 3.0);
        assert!(rt.shared_window_keys().is_empty() && !rt.state.settings_open);
        assert!(!rt.window_closed(), "the map stays");
        rt.update(|s, tx| s.open_settings(tx));
        frames(&mut rt, 4.0);
        assert_eq!(rt.shared_window_keys(), [ui::settings::KEY], "it can be opened again");
    }

    #[test]
    fn settings_apply_at_once_by_mouse_and_by_key() {
        let mut rt = app();
        rt.key(KeyEvent { key: Key::Command(','), mods: Mods { cmd: true, ..Mods::default() } });
        frames(&mut rt, 1.0);
        rt.with_window(ui::settings::KEY, |w| w.click("Kilometres per hour")).unwrap();
        // Keys wait for the window's own next frame.
        let press = |rt: &mut Runtime<State>, key: Key, at: f64| {
            rt.with_window(ui::settings::KEY, |w| {
                w.key(KeyEvent::from(key));
                frames(w, at);
            })
        };
        press(&mut rt, Key::Text("s".into()), 2.0);
        press(&mut rt, Key::Text("2".into()), 2.5);
        assert_eq!(rt.state.units, Units { wind: Wind::KilometresPerHour, ..Units::default() });
        assert_eq!((rt.state.smooth, rt.state.product), (false, Product::Reflectivity), "only the keys on show do anything");
        press(&mut rt, Key::Escape, 3.0);
        frames(&mut rt, 3.5);
        assert!(rt.shared_window_keys().is_empty());
    }

    #[test]
    fn matching_the_system_follows_it_while_running() {
        let mut rt = app();
        rt.update(|s, _| s.set_appearance(Appearance::System));
        frames(&mut rt, 1.0);
        assert_eq!(rt.state.theme, Theme::Dark);
        rt.set_system_dark(false);
        frames(&mut rt, 2.0);
        assert_eq!(rt.state.theme, Theme::Light);
        // T picks the other look, and stops matching.
        rt.update(|s, _| s.toggle_theme());
        assert_eq!((rt.state.theme, rt.state.appearance), (Theme::Dark, Appearance::Dark));
        rt.set_system_dark(true);
        rt.set_system_dark(false);
        frames(&mut rt, 3.0);
        assert_eq!(rt.state.theme, Theme::Dark);
    }
}
