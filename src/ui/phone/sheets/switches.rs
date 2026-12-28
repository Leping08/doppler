//! The sheets of what can be turned on or set: the layers and how solid the clouds are, the tools, the map's look and the units.

use super::super::parts::{ONWARD, chip};
use super::*;
use crate::layers::Layer;
use crate::theme::Appearance;
use crate::ui::settings::{self, DISTANCES, HEIGHTS, TEMPERATURES, WINDS};

const WEATHER: [(Layer, &str); 6] = [
    (Layer::Warnings, ""),
    (Layer::Cells, "Storms the radar is following"),
    (Layer::Satellite, "Under the radar"),
    (Layer::Stations, "Wind and temperature at airports"),
    (Layer::Hurricanes, "Their track and forecast"),
    (Layer::Fires, "Wildfires burning now"),
];
const ON_THE_MAP: [(Layer, &str); 3] =
    [(Layer::Names, "Counties and highways"), (Layer::Sun, "Day, night and where the sun is"), (Layer::Values, "Numbers across the map")];
/// What adds to the sun's layer, listed while that's on.
const SUN: [(Layer, &str); 2] = [(Layer::SunCard, "On a card over the map"), (Layer::SunRing, "Which way it rises and sets from there")];

/// Why a layer can't be turned on now.
fn why_not(s: &State, layer: Layer) -> Option<&'static str> {
    (!s.can(Command::Layer(layer))).then(|| match layer {
        Layer::Satellite if s.is_satellite_view() => "It\u{2019}s what this view shows",
        _ if s.is_satellite_view() => "Needs the radar",
        _ if s.forecast.on => "Of now, not of a forecast",
        _ => "Zoom in to use",
    })
}

pub fn layers(s: &State) -> El {
    let t = s.theme;
    let row = |(layer, about): (Layer, &'static str)| {
        let about = if layer == Layer::Warnings { crate::panel::switch_note(s.layers.warnings) } else { about };
        gives_way(s, switch(s, Command::Layer(layer), Some(why_not(s, layer).unwrap_or(about).to_owned())))
    };
    let mut weather = with_solidity(s);
    for part in WEATHER {
        weather = weather.child(row(part));
        if part.0 == Layer::Satellite && s.is_layer_on(Layer::Satellite) && s.can(Command::Layer(Layer::Satellite)) {
            weather = weather.child(gives_way(s, el().w_full().px(12.0).child(clouds(s)))).child(solidity(s));
        }
    }
    let sun = SUN.into_iter().filter(|_| s.layers.sun);
    let on_map = ON_THE_MAP.into_iter().filter(|(layer, _)| *layer != Layer::Values || s.can_toggle_layer(*layer)).chain(sun).map(row);
    col().w_full().gap(6.0).child(weather).child(gives_way(s, title(t, "On the map"))).child(gives_way(s, group(t).children(on_map)))
}

fn clouds(s: &State) -> El {
    Clouds::ALL.into_iter().fold(chips(s.theme, "Cloud picture"), |group, kind| {
        group.child(chip(s.theme, kind.name(), kind.name(), s.layers.clouds == kind).on_press(move |s: &mut State| s.show_clouds(kind)))
    })
}

/// A group that leaves only its slider in sight while that's held.
pub fn with_solidity(s: &State) -> El {
    group(s.theme).fill(s.theme.tint(if s.clouds_held { 0.0 } else { 0.045 }))
}

/// How solid the clouds are, which has a surface of its own while it's the only thing left of the sheet.
pub fn solidity(s: &State) -> El {
    let t = s.theme;
    let word = |word: &'static str| text(word).font(bar_font(12.0, 520.0)).color(t.soft());
    let ends = row().absolute(0.0, 3.0).w_full().justify_between().inert().child(word("Clear")).child(word("Solid"));
    let slider = el().grow(1.0).shrink().min_w(0.0).child(satellite::slider(s, TOUCH, 4.0, 20.0).w_full().pt(12.0)).child(ends);
    let line = row().key("solidity").w_full().px(14.0).py(4.0).gap(16.0).items_center().radius(14.0);
    let line = if s.clouds_held { line.fill(t.surface().alpha(0.96)) } else { line };
    line.child(text("Clouds").font(font(16.0, 540.0)).color(t.ink())).child(slider)
}

pub fn tools_and_settings(s: &State) -> El {
    col().w_full().gap(4.0).child(title(s.theme, "Tools")).child(tools(s)).child(settings(s))
}

fn tools(s: &State) -> El {
    let t = s.theme;
    let brings_back = s.is_radar_hidden().then(|| "Shows the radar".to_owned());
    let tool = |command: Command, about: &str| {
        let can = s.can(command) && (command != Command::Compare || is_sideways(s));
        let about = match command {
            Command::Compare if !is_sideways(s) => "Turn your phone on its side first".to_owned(),
            Command::Sounding if !can => "Only in a forecast".to_owned(),
            Command::Section if !can => "Zoom in to one radar first".to_owned(),
            Command::Measure | Command::Sounding => about.to_owned(),
            _ => brings_back.clone().unwrap_or_else(|| about.to_owned()),
        };
        let on = s.is_on(command) == Some(true);
        let row = line(t, command.name(), command.name(), Some(about), can).fill(t.tint(if on { 0.08 } else { 0.0 }));
        row.child(icon(ONWARD, t.soft())).on_press(close_and_run(command))
    };
    group(t)
        .child(tool(Command::Measure, "Tap two points on the map"))
        .child(tool(Command::Rotation, "Tap a storm to see how fast it turns"))
        .child(tool(Command::Section, "Draw a line to see a storm from the side"))
        .child(tool(Command::Sounding, "Tap a spot for the air above it"))
        .child(tool(Command::Compare, "Two maps that move together"))
}

/// How the map looks, the units, and the way to the alerts.
fn settings(s: &State) -> El {
    let t = s.theme;
    let looks = [(Appearance::Dark, "Dark"), (Appearance::Light, "White"), (Appearance::Satellite, "Satellite")];
    let map = looks.into_iter().fold(chips(t, "Map"), |group, (look, name)| {
        group.child(chip(t, name, name, s.appearance == look || s.theme == look.theme(s.system_dark)).grow(1.0).on_press(move |s: &mut State| {
            s.set_appearance(look);
            s.save_prefs();
        }))
    });
    let alerts = line(t, "alerts", "Places and alerts", Some("Only while Doppler is open".into()), true)
        .child(icon(ONWARD, t.soft()))
        .on_press(|s: &mut State| s.open = Some(Open::Places));
    col()
        .w_full()
        .gap(4.0)
        .child(title(t, "Map"))
        .child(map)
        .child(title(t, "Alerts"))
        .child(group(t).child(alerts))
        .child(title(t, "Units"))
        .child(unit_choice(t, "Distance", &DISTANCES, s.units.distance, settings::set_distance))
        .child(unit_choice(t, "Height", &HEIGHTS, s.units.height, settings::set_height))
        .child(unit_choice(t, "Temperature", &TEMPERATURES, s.units.temperature, settings::set_temperature))
        .child(unit_choice(t, "Wind", &WINDS, s.units.wind, settings::set_wind))
}

/// One of a few units, as they're written. A press applies it and saves it.
fn unit_choice<T: Copy + PartialEq + 'static>(t: Theme, name: &'static str, all: &[(T, &'static str, &'static str)], now: T, set: fn(&mut State, T)) -> El {
    let group = row().role("radiogroup").label(name).padding(3.0).radius(13.0).fill(t.tint(0.06));
    let group = group.children(all.iter().map(|&(unit, shown, _)| {
        chip(t, shown, shown, unit == now).on_press(move |s: &mut State| {
            set(s, unit);
            s.save_prefs();
        })
    }));
    row().w_full().px(6.0).py(3.0).gap(8.0).items_center().flex_wrap().child(text(name).font(font(16.0, 520.0)).color(t.ink()).grow(1.0)).child(group)
}
