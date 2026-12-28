//! The settings window.

use rune::{Key, KeyEvent, SharedWindowSpec, WindowOptions};

use super::*;
use crate::prefs;
use crate::theme::Appearance;

pub const KEY: &str = "settings";
const W: f32 = 440.0;
/// Each unit as written and as spoken.
pub const DISTANCES: [(Distance, &str, &str); 2] = [(Distance::Miles, "mi", "Miles"), (Distance::Kilometres, "km", "Kilometres")];
pub const HEIGHTS: [(Height, &str, &str); 2] = [(Height::Feet, "ft", "Feet"), (Height::Metres, "m", "Metres")];
pub const WINDS: [(Wind, &str, &str); 4] = [
    (Wind::Knots, "kt", "Knots"),
    (Wind::MilesPerHour, "mph", "Miles per hour"),
    (Wind::KilometresPerHour, "km/h", "Kilometres per hour"),
    (Wind::MetresPerSecond, "m/s", "Metres per second"),
];
pub const TEMPERATURES: [(Temperature, &str, &str); 2] = [(Temperature::Fahrenheit, "\u{b0}F", "Fahrenheit"), (Temperature::Celsius, "\u{b0}C", "Celsius")];

const SWITCHES: [Command; 2] = [Command::Smooth, Command::Dealias];

pub fn window() -> SharedWindowSpec<State> {
    SharedWindowSpec::new(KEY, "Settings", (W, 412.0), view)
        .options(WindowOptions::default().resizable(false))
        .fit_content_height()
        .centered()
        .on_key(on_key)
        .on_close(|s, _| {
            s.settings_open = false;
            // The map may have been hidden while this window followed macOS, so it's asked afresh.
            s.heard_dark = Default::default();
        })
}

fn on_key(s: &mut State, e: &KeyEvent, tx: &mut Tx) -> bool {
    if e.is_command(',') {
        return true;
    }
    if e.mods.cmd || e.mods.ctrl {
        return false;
    }
    match &e.key {
        Key::Escape => tx.close_window(),
        // The map's other keys would change what can't be seen from here.
        Key::Text(t) => match Command::for_key(t) {
            Some(command) if SWITCHES.contains(&command) => s.run(command, tx),
            _ => return false,
        },
        _ => return false,
    }
    true
}

fn view(s: &State, cx: &mut Cx<State>) -> El {
    prefs::follow_system(s, &s.heard_dark[1], cx);
    let t = s.theme;
    let maps = [
        (Appearance::System, "Match system", "Match system, dark or white"),
        (Appearance::Dark, "Dark", "Dark"),
        (Appearance::Light, "White", "White"),
        (Appearance::Satellite, "Satellite", "Satellite"),
    ];
    let map = [choice(t, "Map", &maps, s.appearance, State::set_appearance)];
    let units = [
        choice(t, "Distance and rainfall", &DISTANCES, s.units.distance, set_distance),
        choice(t, "Height", &HEIGHTS, s.units.height, set_height),
        choice(t, "Wind and radar velocity", &WINDS, s.units.wind, set_wind),
        choice(t, "Temperature", &TEMPERATURES, s.units.temperature, set_temperature),
    ];
    let radar = SWITCHES.map(|command| switch_row(s, command));
    let note = "Doppler reopens with the radar, view and layers you left. Wording quoted from the Weather Service keeps its own units.";
    col()
        .w_full()
        .fill(t.surface())
        .px(14.0)
        .pt(8.0)
        .pb(16.0)
        .child(group(t, None, map.into()))
        .child(group(t, Some("Units"), units.into()))
        .child(group(t, Some("Radar"), radar.into()))
        .child(text(note).font(SMALL).color(t.soft()).wrap().w_full().px(10.0).pt(12.0))
}

pub fn set_distance(s: &mut State, distance: Distance) {
    s.units = Units { distance, ..s.units };
}

pub fn set_height(s: &mut State, height: Height) {
    s.units = Units { height, ..s.units };
}

pub fn set_wind(s: &mut State, wind: Wind) {
    s.units = Units { wind, ..s.units };
}

pub fn set_temperature(s: &mut State, temperature: Temperature) {
    s.units = Units { temperature, ..s.units };
}

fn group(t: Theme, name: Option<&'static str>, rows: Vec<El>) -> El {
    let rows = col().w_full().padding(4.0).gap(1.0).radius(10.0).fill(t.tint(0.04)).border(1.0, t.tint(0.07)).children(rows);
    let group = col().w_full().pt(6.0).gap(3.0);
    match name {
        Some(name) => group.child(heading(t, name)).child(rows),
        None => group.child(rows),
    }
}

fn switch_row(s: &State, command: Command) -> El {
    let (t, on, can) = (s.theme, s.is_on(command) == Some(true), s.can(command));
    row()
        .key(command.name())
        .role("switch")
        .label(command.name())
        .checked(on)
        .disabled(!can)
        .w_full()
        .h(34.0)
        .px(10.0)
        .items_center()
        .radius(8.0)
        .hover(t.tint(0.05))
        .focusable(true)
        .on_press(move |s: &mut State, tx: &mut Tx| s.run(command, tx))
        .child(text(command.name()).font(STRONG).color(if can { t.ink() } else { t.soft().alpha(0.5) }))
        .child(spacer())
        .child(knob(t, on))
}

/// One of a few, each with its name as shown and as spoken. A press applies it and saves it.
pub fn choice<T: Copy + PartialEq + 'static>(t: Theme, name: &'static str, options: &[(T, &'static str, &'static str)], now: T, set: fn(&mut State, T)) -> El {
    let mut group = segments(t, name, name).focus_group();
    for &(option, shown, spoken) in options {
        group = group.child(segment(t, shown, spoken, option == now).h(23.0).px(11.0).on_press(move |s: &mut State| {
            set(s, option);
            s.save_prefs();
        }));
    }
    row().w_full().h(36.0).pl(10.0).pr(4.0).items_center().child(text(name).font(STRONG).color(t.ink())).child(spacer()).child(group)
}
