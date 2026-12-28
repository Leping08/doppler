//! What there is to choose from, on a computer and a phone alike: the layers, the places to go, the tools and settings, what a view
//! shows, a forecast's model, and how time goes by. `side.rs` puts it in panels, and `phone/sheets.rs` in sheets.

use super::icons::{DOWN, HERE, UP, small};
use super::rows::{button, by, chip, chips, choice, font, group, icon, line, note, onward, stepper, switch, title};
use super::top_bar::Showing;
use super::*;
use crate::forecast::MODELS;
use crate::forecast::ensemble::View;
use crate::layers::Layer;
use crate::playback::{Ending, Speed};
use crate::theme::Appearance;

/// Room for a forecast's fields or its models in two columns, which at its narrowest the window has beside the warnings.
pub const FIELDS_W: f32 = 462.0;

/// Each unit as written and as spoken.
const DISTANCES: [(Distance, &str, &str); 2] = [(Distance::Miles, "mi", "Miles"), (Distance::Kilometres, "km", "Kilometres")];
const HEIGHTS: [(Height, &str, &str); 2] = [(Height::Feet, "ft", "Feet"), (Height::Metres, "m", "Metres")];
const TEMPERATURES: [(Temperature, &str, &str); 2] = [(Temperature::Fahrenheit, "\u{b0}F", "Fahrenheit"), (Temperature::Celsius, "\u{b0}C", "Celsius")];
const WINDS: [(Wind, &str, &str); 4] = [
    (Wind::Knots, "kt", "Knots"),
    (Wind::MilesPerHour, "mph", "Miles per hour"),
    (Wind::KilometresPerHour, "km/h", "Kilometres per hour"),
    (Wind::MetresPerSecond, "m/s", "Metres per second"),
];

fn list() -> El {
    col().w_full().gap(6.0)
}

/// Puts away what a row was chosen from.
fn done(s: &mut State) {
    if phone::is_on() {
        phone::close(s);
    } else {
        s.close_menu();
    }
}

/// Puts it away and does what was chosen in it.
fn close_and_run(command: Command) -> impl Fn(&mut State, &mut Tx) + 'static {
    move |s, tx| {
        done(s);
        s.run(command, tx);
    }
}

// ---- layers

const WEATHER: [(Layer, &str); 6] = [
    (Layer::Warnings, ""),
    (Layer::Cells, "Storms the radar is following"),
    (Layer::Satellite, "Under the radar"),
    (Layer::Stations, "Wind and temperature at airports"),
    (Layer::Hurricanes, "Where they are and where they\u{2019}re heading"),
    (Layer::Fires, "Wildfires burning now"),
];
const ON_THE_MAP: [(Layer, &str); 3] =
    [(Layer::Names, "Counties and highways"), (Layer::Sun, "Day, night and where the sun is"), (Layer::Values, "Numbers across the map")];
/// What adds to the sun's layer, listed while that's on.
const SUN: [(Layer, &str); 2] = [(Layer::SunCard, "On a card over the map"), (Layer::SunRing, "Which way it rises and sets from there")];

/// How many of the layers are on the map now, besides the radar or the clouds that the view is of.
pub fn how_many_on(s: &State) -> usize {
    WEATHER.into_iter().chain(ON_THE_MAP).filter(|(layer, _)| s.is_layer_on(*layer) && s.can_toggle_layer(*layer)).count()
}

pub fn layers(s: &State) -> El {
    let t = s.theme;
    let row = |(layer, about): (Layer, &'static str)| {
        let about = if layer == Layer::Warnings { crate::panel::switch_note(s.layers.warnings) } else { about };
        gives_way(s, switch(s, Command::Layer(layer), Some(about.to_owned())))
    };
    let can = |part: &(Layer, &str)| s.can_toggle_layer(part.0);
    let mut weather = with_solidity(s);
    for part in WEATHER.into_iter().filter(can) {
        weather = weather.child(row(part));
        if part.0 == Layer::Satellite && s.is_layer_on(Layer::Satellite) {
            weather = weather.child(gives_way(s, el().w_full().px(by(12.0, 8.0)).child(clouds(s)))).child(solidity(s));
        }
    }
    let sun = SUN.into_iter().filter(|_| s.layers.sun);
    let on_map = ON_THE_MAP.into_iter().chain(sun).filter(can).map(row);
    let all = list().child(weather).children(left_out(s).map(|words| gives_way(s, note(t, words))));
    all.child(gives_way(s, title(t, "On the map"))).child(gives_way(s, group(t).children(on_map)))
}

/// The layers that this view has no use for, and why, rather than rows that do nothing.
fn left_out(s: &State) -> Option<String> {
    let names: Vec<String> = WEATHER
        .into_iter()
        .map(|(layer, _)| layer)
        .filter(|layer| !s.can_toggle_layer(*layer) && !(*layer == Layer::Satellite && s.is_satellite_view()))
        .map(|layer| layer.name().to_lowercase())
        .collect();
    let why = if s.forecast.on {
        "Of now, so not over a forecast"
    } else if s.is_satellite_view() {
        "Only with the radar"
    } else {
        "Only closer in"
    };
    (!names.is_empty()).then(|| format!("{why}: {}", names.join(", ")))
}

fn clouds(s: &State) -> El {
    Clouds::ALL.into_iter().fold(chips(s.theme, "Cloud picture"), |group, kind| {
        group.child(chip(s.theme, kind.name(), kind.name(), s.layers.clouds == kind).on_press(move |s: &mut State| s.show_clouds(kind)))
    })
}

/// A phone's sheet covers the clouds, so it's out of sight while their slider is held.
fn is_giving_way(s: &State) -> bool {
    s.clouds_held && phone::is_on()
}

pub fn gives_way(s: &State, el: El) -> El {
    el.opacity(if is_giving_way(s) { 0.0 } else { 1.0 })
}

/// A group that leaves only its slider in sight while that's held.
fn with_solidity(s: &State) -> El {
    group(s.theme).fill(s.theme.tint(if is_giving_way(s) { 0.0 } else { 0.045 }))
}

/// How solid the clouds are, which has a surface of its own while it's the only thing left of the sheet.
fn solidity(s: &State) -> El {
    let t = s.theme;
    let word = |word: &'static str| text(word).font(font(12.0, 10.5, 520.0)).color(t.soft());
    let ends = row().absolute(0.0, by(3.0, 0.0)).w_full().justify_between().inert().child(word("Clear")).child(word("Solid"));
    let slider = satellite::slider(s, by(phone::TOUCH, 36.0), by(4.0, 3.0), by(20.0, 12.0));
    let slider = el().grow(1.0).shrink().min_w(0.0).child(slider.w_full().pt(12.0)).child(ends);
    let line = row().key("solidity").w_full().px(by(14.0, 11.0)).py(4.0).gap(16.0).items_center().radius(14.0);
    let line = if is_giving_way(s) { line.fill(t.surface().alpha(0.96)) } else { line };
    line.child(text("Clouds").font(font(16.0, 13.0, 540.0)).color(t.ink())).child(slider)
}

// ---- places to go

pub fn go_to(s: &State) -> El {
    let t = s.theme;
    let go = |command: Command, name: &'static str| line(t, command.name(), name, None, s.can(command)).on_press(close_and_run(command));
    let here = go(Command::Locate, if s.location.asking { "Finding your location" } else { "Your location" }).child(icon(HERE, t.accent()));
    let saved = s.places.iter().enumerate().map(|(i, place)| go_to_place(s, i, place));
    let edit = if s.places.is_empty() { "Save a place\u{2026}" } else { "Edit places and alerts\u{2026}" };
    let edit = onward(t, "edit-places", edit, None).on_press(|s: &mut State| s.open = Some(Open::Places));
    let find =
        line(t, "find-radar", "Find a radar\u{2026}", Some("By city or its letters".into()), true).on_press(|s: &mut State, tx: &mut Tx| s.open_picker(tx));
    let another = s.can(Command::NextRadar).then(|| go(Command::NextRadar, "See this spot from another radar"));
    let radars = group(t).child(find).children(another);
    list()
        .child(group(t).child(here).child(go(Command::National, country(s))))
        .child(title(t, "Your places"))
        .child(group(t).children(saved).child(edit))
        .child(title(t, "Radars"))
        .child(radars)
}

/// The way out to the whole country, or back from it.
fn country(s: &State) -> &'static str {
    if !s.national {
        "The whole country"
    } else if s.forecast.on || !s.layers.radar {
        "Zoom back in"
    } else {
        "Back to one radar"
    }
}

fn go_to_place(s: &State, index: usize, place: &Place) -> El {
    let status = dot(by(10.0, 8.0), places::color(s.theme, &s.status(place)));
    line(s.theme, format!("go-{index}"), place.name.clone(), None, true).child(status).on_press(move |s: &mut State| {
        done(s);
        s.visit(index);
    })
}

// ---- tools and settings

pub fn more(s: &State) -> El {
    col().w_full().gap(4.0).child(title(s.theme, "Tools")).child(tools(s)).child(settings(s))
}

fn tools(s: &State) -> El {
    let t = s.theme;
    let brings_back = s.is_radar_hidden().then(|| "Shows the radar".to_owned());
    let tool = |command: Command, about: &str| {
        // Halves of an upright phone would be slivers.
        let upright = command == Command::Compare && phone::is_on() && s.window[0] < s.window[1];
        let about = match command {
            Command::Compare if upright => "Turn your phone on its side first".to_owned(),
            Command::Compare if s.forecast.on => "Two models that move together".to_owned(),
            Command::Sounding if !s.forecast.on => "Shows the forecast, for the air above a spot".to_owned(),
            Command::Measure | Command::Sounding => about.to_owned(),
            _ => brings_back.clone().unwrap_or_else(|| about.to_owned()),
        };
        let on = s.is_on(command) == Some(true);
        let row = line(t, command.name(), command.name(), Some(about), !upright).fill(t.tint(if on { 0.08 } else { 0.0 }));
        // One that's on is put away by the same press.
        let row = if on { row.child(text("On").font(font(14.0, 11.5, 600.0)).color(t.accent())) } else { row.child(icon(icons::ONWARD, t.soft())) };
        row.on_press(close_and_run(command))
    };
    group(t)
        .child(tool(Command::Measure, press("Click two points on the map", "Tap two points on the map")))
        .child(tool(Command::Rotation, press("Click a storm to see how fast it turns", "Tap a storm to see how fast it turns")))
        .child(tool(Command::Section, "Draw a line to see a storm from the side"))
        .child(tool(Command::Sounding, press("Click a spot for the air above it", "Tap a spot for the air above it")))
        .child(tool(Command::Compare, "Two maps that move together"))
}

/// How the map looks, the way to the alerts, and the units.
fn settings(s: &State) -> El {
    let t = s.theme;
    let looks = [(Appearance::Dark, "Dark"), (Appearance::Light, "White"), (Appearance::Satellite, "Photos")];
    let map = looks.into_iter().fold(chips(t, "Map"), |group, (look, name)| {
        let on = s.appearance == look || s.theme == look.theme(s.system_dark);
        group.child(chip(t, name, name, on).grow(1.0).on_press(move |s: &mut State| s.keep_appearance(look)))
    });
    let matching = s.appearance == Appearance::System;
    let system = (!phone::is_on()).then(|| {
        rows::flip_line(t, "match-system", "Match your computer", Some("Dark or white, as it is".into()), matching, true).on_press(move |s: &mut State| {
            let fixed = if s.theme == Theme::Light { Appearance::Light } else { Appearance::Dark };
            s.keep_appearance(if matching { fixed } else { Appearance::System });
        })
    });
    let alerts = onward(t, "alerts", "Places and alerts", Some(press("When a warning covers one of your places", "Only while Doppler is open").into()))
        .on_press(|s: &mut State| s.open = Some(Open::Places));
    col()
        .w_full()
        .gap(4.0)
        .child(title(t, "Map"))
        .child(map)
        .children(system.map(|system| group(t).child(system)))
        .child(title(t, "Alerts"))
        .child(group(t).child(alerts))
        .child(title(t, "Units"))
        .child(unit_choice(t, "Distance and rain", &DISTANCES, s.units.distance, |s, distance| s.units = Units { distance, ..s.units }))
        .child(unit_choice(t, "Height", &HEIGHTS, s.units.height, |s, height| s.units = Units { height, ..s.units }))
        .child(unit_choice(t, "Temperature", &TEMPERATURES, s.units.temperature, |s, temperature| s.units = Units { temperature, ..s.units }))
        .child(unit_choice(t, "Wind", &WINDS, s.units.wind, |s, wind| s.units = Units { wind, ..s.units }))
        .child(note(t, "Doppler reopens as you left it. Wording quoted from the Weather Service keeps its own units."))
        .children((!platform::HAS_MENU_BAR && !phone::is_on()).then(|| in_place_of_menu_bar(t)))
}

/// One of a few units, each as written and as spoken. A press applies it and saves it.
fn unit_choice<T: Copy + PartialEq + 'static>(t: Theme, name: &'static str, all: &[(T, &'static str, &'static str)], now: T, set: fn(&mut State, T)) -> El {
    let group = row().role("radiogroup").label(name).padding(by(3.0, 2.0)).radius(by(13.0, 8.0)).fill(t.tint(0.06));
    let group = group.children(all.iter().map(|&(unit, shown, spoken)| {
        chip(t, shown, spoken, unit == now).on_press(move |s: &mut State| {
            set(s, unit);
            s.save_prefs();
        })
    }));
    let name = text(name).font(font(16.0, 13.0, 520.0)).color(t.ink()).grow(1.0);
    row().w_full().px(by(6.0, 8.0)).py(by(3.0, 1.0)).gap(8.0).items_center().flex_wrap().child(name).child(group)
}

/// What a Mac has only in its menu bar.
fn in_place_of_menu_bar(t: Theme) -> El {
    let links = crate::menu::LINKS.map(|(name, open)| {
        line(t, name, name, None, true).role("link").on_press(move |s: &mut State, tx: &mut Tx| {
            done(s);
            open(s, tx);
        })
    });
    let quit = line(t, "quit", "Quit Doppler", None, true).on_press(|_: &mut State, tx: &mut Tx| tx.quit());
    col().w_full().child(title(t, "Doppler")).child(group(t).children(links).child(quit))
}

// ---- what a view shows

/// A button in the bar at the bottom that opens a card of choices over it.
pub fn opener(s: &State, key: &'static str, spoken: String, what: Open, words: El) -> El {
    let (t, open) = (s.theme, s.is_open(what));
    let button = button(t, key, spoken).pl(by(12.0, 10.0)).pr(by(4.0, 6.0)).gap(by(2.0, 5.0)).radius(by(12.0, 8.0));
    button.fill(t.tint(if open { 0.16 } else { 0.08 })).on_press(move |s: &mut State| side::toggle(s, what)).child(words).child(small(
        UP,
        by(24.0, 14.0),
        t.soft(),
    ))
}

/// What the view shows now, which opens the choice of others.
pub fn shows(s: &State) -> El {
    let name = top_bar::shown_name(s);
    let font = if phone::is_on() { phone::bar_font(14.0, 600.0) } else { STRONG };
    let apart = unusual(s);
    let spoken = format!("Showing {name}{}. Choose something else", apart.as_ref().map_or_else(String::new, |apart| format!(", {apart}")));
    // Beside all of that, a long name is better short than cut off.
    let name = if apart.is_some() && Showing::now(s) == Showing::Radar { s.shown_product().short_name().to_owned() } else { name };
    let name = text(name).font(font).color(s.theme.ink()).shrink().min_w(0.0).truncate();
    let apart = apart.map(|apart| text(apart).key("unusual").font(SMALL).color(s.theme.amber()));
    opener(s, "shows", spoken, Open::Fields, row().gap(8.0).items_center().shrink().min_w(0.0).child(name).children(apart)).shrink().min_w(0.0)
}

/// What was changed in the card and still changes the picture, so that it's never forgotten once the card is closed. A phone's
/// button has only the room for a name.
fn unusual(s: &State) -> Option<String> {
    let of_a_radar = Showing::now(s) == Showing::Radar && !s.national;
    let is_raised = of_a_radar && s.radar.tilt > crate::radar::LOWEST_TILT + 0.2;
    let is_wrapped = of_a_radar && !s.unfold && s.products().iter().any(|product| product.moment() == Moment::Velocity);
    let is_raw = !s.smooth && !s.is_satellite_view();
    let said =
        [is_raised.then(|| format!("{:.1}\u{b0} tilt", s.radar.tilt)), is_wrapped.then(|| "dealias off".to_owned()), is_raw.then(|| "smooth off".to_owned())];
    let said: Vec<String> = said.into_iter().flatten().collect();
    (!said.is_empty() && !phone::is_on()).then(|| said.join(" \u{b7} "))
}

/// The products, cloud pictures, rainfall or forecast fields, whichever the view has.
pub fn choices(s: &State) -> El {
    let smooth = group(s.theme).child(switch(s, Command::Smooth, Some("Blends the squares that the data comes in".into())));
    match Showing::now(s) {
        Showing::Forecast => list().children(many(s)).child(fields(s)).child(smooth),
        Showing::Rainfall => list().child(periods(s)).child(smooth),
        Showing::Satellite => list().child(with_solidity(s).child(solidity(s))).child(gives_way(s, pictures(s))),
        Showing::Radar => {
            let dealias = switch(s, Command::Dealias, Some("Corrects winds too fast for the radar to read".into()));
            let reading = group(s.theme).children((!s.national).then(|| tilt(s))).child(dealias);
            list().child(products(s)).child(reading).child(smooth)
        }
    }
}

fn periods(s: &State) -> El {
    group(s.theme).children(Period::ALL.map(|period| {
        choice(s.theme, period.name(), None, s.rainfall.shown == Some(period), true).on_press(move |s: &mut State| {
            s.show_rainfall(period);
            s.close_menu();
        })
    }))
}

fn pictures(s: &State) -> El {
    group(s.theme).children(Clouds::ALL.map(|kind| {
        let (meaning, on) = (satellite::meaning(kind).to_owned(), s.layers.clouds == kind);
        choice(s.theme, kind.name(), Some(meaning), on, true).on_press(move |s: &mut State| {
            s.show_clouds(kind);
            s.close_menu();
        })
    }))
}

fn products(s: &State) -> El {
    group(s.theme).children(Product::ALL.into_iter().map(|product| {
        let (on, can) = (s.is_on(Command::Show(product)) == Some(true), s.can(Command::Show(product)));
        let about = if can { explained(product) } else { "Not measured by airport radars" };
        choice(s.theme, product.name(), Some(about.to_owned()), on, can).on_press(move |s: &mut State| {
            s.choose(product);
            s.close_menu();
        })
    }))
}

/// What a product is good for, for someone who hasn't heard of it.
fn explained(product: Product) -> &'static str {
    match product {
        Product::Reflectivity => "How hard it\u{2019}s raining, snowing or hailing",
        Product::Velocity => "Wind toward the radar and away from it",
        Product::StormRelative => "Wind, less the storm\u{2019}s own movement",
        Product::Correlation => "How alike the drops are. Low can mean debris",
        Product::SpectrumWidth => "How turbulent the air is",
        Product::DifferentialReflectivity => "The shape of the drops, and signs of hail",
    }
}

/// A forecast's fields by what they're about, in two columns where there's a computer's room for them.
fn fields(s: &State) -> El {
    let t = s.theme;
    let mut parts: Vec<(usize, El)> = Vec::new();
    for of in crate::forecast::field::Group::ALL {
        let some: Vec<Field> = s.forecast.fields().into_iter().filter(|field| field.view() == s.forecast.field().view() && field.group() == of).collect();
        if some.is_empty() {
            continue;
        }
        let count = some.len();
        let rows = some.into_iter().map(|field| {
            choice(t, field.short_name(), Some(field.about().to_owned()), field == s.forecast.field(), true).on_press(move |s: &mut State| {
                s.choose_field(field);
                s.close_menu();
            })
        });
        parts.push((count, list().child(title(t, of.name())).child(group(t).children(rows))));
    }
    if phone::is_on() {
        return list().children(parts.into_iter().map(|part| part.1));
    }
    let half = parts.iter().map(|part| part.0).sum::<usize>().div_ceil(2);
    let mut before = 0;
    let (mut left, mut right) = (list().grow(1.0).w(0.0), list().grow(1.0).w(0.0));
    for (count, part) in parts {
        if before < half {
            left = left.child(part);
        } else {
            right = right.child(part);
        }
        before += count;
    }
    row().w_full().gap(8.0).child(left).child(right)
}

/// What to see of many forecasts together, and what that means. `None` for a single forecast.
fn many(s: &State) -> Option<El> {
    s.forecast.model().members()?;
    let (t, now, there) = (s.theme, s.forecast.field().view(), s.forecast.views());
    let ways = View::ALL.into_iter().filter(|view| there.contains(view)).fold(chips(t, "How to look at many forecasts"), |group, view| {
        group.child(chip(t, view.name(), view.name(), view == now).grow(1.0).on_press(move |s: &mut State| s.choose_view(view)))
    });
    Some(col().w_full().gap(4.0).child(title(t, "From many forecasts")).child(ways).child(note(t, now.about())))
}

fn tilt(s: &State) -> El {
    let t = s.theme;
    let words = col()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .child(text("Tilt").font(font(16.0, 13.0, 540.0)).color(t.ink()))
        .child(text("Higher looks further up").font(font(13.5, 11.5, 450.0)).color(t.soft()));
    let degrees = text(format!("{:.1}\u{b0}", s.radar.tilt)).key("tilt").font(font(16.0, 13.0, 640.0)).color(t.ink());
    row()
        .w_full()
        .min_h(by(60.0, 44.0))
        .pl(by(14.0, 11.0))
        .pr(8.0)
        .gap(8.0)
        .items_center()
        .child(words)
        .child(stepper(s, "tilt-down", Command::LowerTilt, DOWN))
        .child(degrees)
        .child(stepper(s, "tilt-up", Command::HigherTilt, UP))
}

// ---- a forecast's model

/// The forecast's models, and older runs of the one on show.
pub fn models(s: &State) -> El {
    let (t, now) = (s.theme, jiff::Zoned::now());
    let mut all = list();
    if s.forecast.is_split() && !phone::is_on() {
        let halves = Side::BOTH.into_iter().fold(chips(t, "Which half to choose for"), |group, side| {
            let name = side.pick("Left half", "Right half");
            group.child(chip(t, name, name, s.forecast.focus() == side).grow(1.0).on_press(move |s: &mut State| s.focus_half(side)))
        });
        all = all.child(halves);
    }
    let run = list().child(title(t, "Run")).child(forecast::runs_part(s, &now));
    if forecast::is_listing_runs(s) {
        return all.child(run);
    }
    let [single, together] = [("Models", false), ("Many forecasts together", true)].map(|(name, many)| {
        let rows = MODELS.iter().enumerate().filter(|(_, model)| model.members().is_some() == many).map(|(i, model)| {
            let can = s.forecast.can_choose(i);
            choice(t, model.name(), Some(forecast::model_in_short(s, i)), i == s.forecast.model, can)
                .help(forecast::about_model(*model))
                .key(model.id())
                .on_press(move |s: &mut State| {
                    s.choose_model(i);
                    s.close_menu();
                })
        });
        list().child(title(t, name)).child(group(t).children(rows))
    });
    if phone::is_on() {
        return all.child(run).child(single).child(together);
    }
    let half = || list().grow(1.0).w(0.0);
    all.child(row().w_full().gap(8.0).child(half().child(single)).child(half().child(together).child(run)))
}

// ---- time

/// How a timeline plays. A phone has the steps and the way back to now here too, for want of room beside its play button.
pub fn pace(s: &State) -> El {
    let (t, pace) = (s.theme, s.playback.pace);
    let step = |key: &'static str, name: &'static str, command: Command, path: &'static str| {
        let can = s.can(command);
        let press = button(t, key, name).grow(1.0).min_h(52.0).gap(4.0).radius(13.0).fill(t.tint(0.08)).disabled(!can).opacity(if can { 1.0 } else { 0.4 });
        press
            .on_press(move |s: &mut State, tx: &mut Tx| s.run(command, tx))
            .child(icon(path, t.ink()))
            .child(text(name).font(phone::font(15.0, 560.0)).color(t.ink()))
    };
    let steps = phone::is_on().then(|| {
        row().w_full().gap(8.0).child(step("step-back", "Back", Command::StepBack, icons::BACK)).child(step(
            "step-forward",
            "Forward",
            Command::StepForward,
            icons::ONWARD,
        ))
    });
    let speeds = Speed::ALL.into_iter().fold(chips(t, "Speed"), |group, speed| {
        group.child(chip(t, speed.short_name(), speed.name(), pace.speed == speed).grow(1.0).on_press(move |s: &mut State| {
            s.set_speed(speed);
            s.save_prefs();
        }))
    });
    let endings = Ending::ALL.into_iter().fold(chips(t, "At the end"), |group, ending| {
        group.child(chip(t, ending.short_name(), ending.name(), pace.ending == ending).grow(1.0).on_press(move |s: &mut State| {
            s.set_ending(ending);
            s.save_prefs();
        }))
    });
    let newest = (phone::is_on() && !s.forecast.on).then(|| {
        group(t).child(line(t, "newest", "Back to now", None, !s.is_at_newest()).on_press(|s: &mut State| {
            s.show_newest();
            s.close_menu();
        }))
    });
    list().children(steps).children(newest).child(title(t, "Speed")).child(speeds).child(title(t, "At the end")).child(endings)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_layer_has_its_place_in_the_menu() {
        for layer in Layer::ALL {
            let places = WEATHER.iter().chain(&ON_THE_MAP).chain(&SUN).filter(|(listed, _)| *listed == layer).count();
            assert_eq!(places, 1, "{layer:?}");
        }
    }

    #[test]
    fn a_layer_that_cannot_be_shown_now_is_named_with_the_reason() {
        let mut s = State::new();
        assert_eq!(left_out(&s), None);
        s.show_satellite();
        assert_eq!(left_out(&s).unwrap(), "Only with the radar: storm cells", "the clouds are the view itself");
        s.show_forecast();
        let said = left_out(&s).unwrap();
        assert!(said.starts_with("Of now") && said.contains("satellite clouds") && said.contains("weather stations"), "{said}");
    }

    #[test]
    fn what_was_changed_in_the_card_still_shows_once_it_is_closed() {
        let mut s = State::new();
        (s.radar.tilt, s.unfold, s.smooth) = (0.48, true, true);
        assert_eq!(unusual(&s), None);
        (s.radar.tilt, s.unfold) = (1.8, false);
        assert_eq!(unusual(&s).unwrap(), "1.8\u{b0} tilt", "nothing is dealiased in reflectivity");
        (s.product, s.smooth) = (Product::Velocity, false);
        assert_eq!(unusual(&s).unwrap(), "1.8\u{b0} tilt \u{b7} dealias off \u{b7} smooth off");
        s.show_satellite();
        assert_eq!(unusual(&s), None, "none of it changes the clouds");
    }

    #[test]
    fn the_count_leaves_out_layers_that_a_forecast_hides() {
        let mut s = State::new();
        for layer in Layer::ALL {
            if s.is_layer_on(layer) {
                s.toggle_layer(layer);
            }
        }
        assert_eq!(how_many_on(&s), 0);
        s.show_satellite();
        assert_eq!(how_many_on(&s), 0, "the clouds are the view, not something on it");
        s.show_radar();
        (s.layers.stations, s.layers.names) = (true, true);
        assert_eq!(how_many_on(&s), 2);
        s.show_forecast();
        assert_eq!(how_many_on(&s), 1);
    }
}
