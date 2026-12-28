//! What rises from the bottom of a phone when it's asked for, or comes in from the side when the phone is on its side: the layers,
//! the choices, the places, the warnings. Only one is open at a time, part of the map always stays in sight above it, and Back
//! puts it away.

use super::parts::{BACK, CLOSE, DOWN, HERE, ONWARD, chip, icon, touch, two_lines};
use super::*;
use crate::forecast::MODELS;
use crate::forecast::ensemble::View;
use crate::layers::Layer;
use crate::places::{Editing, NAME_MAX, Status, tidy};
use crate::playback::{Ending, Speed};
use crate::theme::Appearance;

pub const SIDE_W: f32 = 372.0;
const ROW: f32 = 54.0;

/// What someone setting up alerts has to know, since nothing watches for them once this is closed.
pub const ONLY_WHILE_OPEN: &str =
    "Doppler checks for warnings only while it\u{2019}s open on your screen. Once you close it or lock your phone, it can\u{2019}t alert you.";
pub const KEEP_THE_PHONES_OWN: &str =
    "Keep your phone\u{2019}s own emergency alerts turned on. They\u{2019}re in your phone\u{2019}s Settings, usually under Safety and emergency.";

/// The most of the screen that a sheet takes.
pub fn tallest(s: &State) -> f32 {
    let (h, glass) = (s.window[1], glass_now());
    let clear = h - glass.keys - glass.pads[0] - 2.0 * EDGE;
    if is_sideways(s) { clear } else { (h * 0.58).round().min(clear) }
}

/// Where the open sheet can be.
pub fn room(s: &State) -> Option<[f32; 4]> {
    let is_open = !s.is_picking() && !s.is_picking_week() && (s.open.is_some() || s.list_open || s.picker.is_some() || panels::is_open(s));
    let [w, h] = s.window;
    is_open.then(|| if is_sideways(s) { [w - SIDE_W - EDGE, 0.0, w, h] } else { [0.0, h - tallest(s), w, h] })
}

/// Whether a sheet covers the lower part of the map, with whatever would be behind it.
pub fn is_over_the_map(s: &State) -> bool {
    room(s).is_some() && !is_sideways(s)
}

pub fn open(s: &State, cx: &mut Cx<State>) -> Option<El> {
    // The map is what's wanted then, and all of it.
    if s.is_picking() || s.is_picking_week() {
        return None;
    }
    if s.picker.is_some() {
        return Some(find(s, cx));
    }
    let content = match s.open {
        Some(Open::Layers) => sheet(s, "Layers", None, layers(s)),
        Some(Open::GoTo) => sheet(s, "Go to", None, go_to(s)),
        // The Mac has a menu for each of these.
        Some(Open::Map | Open::Tools) => sheet(s, "More", None, col().w_full().gap(4.0).child(title(s.theme, "Tools")).child(tools(s)).child(settings(s))),
        Some(Open::Places) => sheet(s, "Your places", None, places(s)),
        Some(Open::Pace) => sheet(s, "Time", None, pace(s)),
        Some(Open::Week) => headed(s, super::super::week::title(s), Some("Next 7 days"), None, super::super::week::body(s, panels::inner(s) + 4.0), close),
        Some(Open::Hour) => sheet(s, "The past hour of clouds", None, hour(s)),
        Some(Open::Fields) => sheet(s, "What to show", None, choices(s)),
        Some(Open::Models) => sheet(s, "Forecast model", None, models(s)),
        None if s.list_open => match s.selected_warning() {
            Some(w) => sheet(s, "Warning", Some(warned::back(s.theme)), warned::opened(s, w)),
            None => sheet(s, warned::how_many(s), None, warned::list(s)),
        },
        None => return panels::open(s),
    };
    Some(content)
}

pub fn close(s: &mut State) {
    (s.open, s.list_open, s.selected, s.picker, s.editing, s.pointer) = (None, false, None, None, None, None);
}

/// A surface with a heading, a way to close it, and a list that scrolls.
pub fn sheet(s: &State, name: impl Into<String>, before: Option<El>, content: El) -> El {
    shut_by(s, name, before, content, close)
}

pub fn shut_by(s: &State, name: impl Into<String>, before: Option<El>, content: El, close: fn(&mut State)) -> El {
    headed(s, name, None, before, content, close)
}

/// With small print under its name.
fn headed(s: &State, name: impl Into<String>, more: Option<&'static str>, before: Option<El>, content: El, close: fn(&mut State)) -> El {
    let (t, pads) = (s.theme, glass_now().pads);
    let name = name.into();
    let shut = touch("close", "Close").radius(TOUCH / 2.0).fill(t.tint(0.07)).size(TOUCH, TOUCH).press(t.tint(0.1)).on_press(close).child(icon(CLOSE, t.ink()));
    let indent = if before.is_some() { 4.0 } else { 18.0 };
    let more = more.map(|more| text(more).font(bar_font(13.0, 480.0)).color(t.soft()));
    let names =
        col().grow(1.0).shrink().min_w(0.0).child(text(name).role("heading").font(bar_font(19.0, 680.0)).color(t.ink()).w_full().truncate()).children(more);
    let head = gives_way(s, row()).w_full().pl(indent).pr(10.0).pt(8.0).pb(4.0).gap(2.0).items_center().children(before).child(names).child(shut);
    // Nothing to read goes under the gesture bar, which the keyboard has under it.
    let foot = if glass_now().keys > 0.0 { 0.0 } else { pads[2] };
    let list = col().key("sheet-list").w_full().shrink().min_h(0.0).px(12.0).pb(12.0).scroll(ScrollSpec::default()).child(content);
    put(s, col().child(head).child(list).child(el().h(foot)))
}

/// Against the bottom of the screen, or against its right side.
pub fn put(s: &State, content: El) -> El {
    let t = s.theme;
    let [w, h] = s.window;
    let surface = |content: El| {
        let content = if s.clouds_held { content } else { glass(t, content).fill(t.surface().alpha(0.96)) };
        solid(content).key("sheet").radius(20.0).clip_rounded(20.0)
    };
    if is_sideways(s) {
        let place = el().key("sheet-place").absolute(w - SIDE_W - EDGE, glass_now().pads[0] + EDGE).frame_motion(Anim::INSTANT);
        return place.child(surface(content).w(SIDE_W).max_h(tallest(s)));
    }
    // Its lower corners are off the screen.
    const PAST: f32 = 22.0;
    let place = col().key("sheet-place").absolute(0.0, h - glass_now().keys - tallest(s)).w(w).h(tallest(s) + PAST).justify_end().frame_motion(Anim::INSTANT);
    place.child(surface(content.pb(PAST)).w(w).max_h(tallest(s) + PAST))
}

/// Out of sight while the clouds' slider is held, so that the map behind shows what it does.
fn gives_way(s: &State, el: El) -> El {
    el.opacity(if s.clouds_held { 0.0 } else { 1.0 })
}

pub fn title(t: Theme, name: &'static str) -> El {
    text(name).key(name).role("heading").font(font(13.5, 620.0)).color(t.soft()).px(6.0).pt(10.0).pb(3.0)
}

pub fn group(t: Theme) -> El {
    col().w_full().radius(14.0).fill(t.tint(0.045)).clip_rounded(14.0)
}

/// A row, with small print under its name and something at its end.
fn line(t: Theme, key: impl Into<String>, name: impl Into<String>, more: Option<String>, can: bool) -> El {
    let name = name.into();
    let ink = if can { t.ink() } else { t.soft().alpha(0.6) };
    let mut words = col().grow(1.0).shrink().min_w(0.0).py(6.0).child(text(name.clone()).font(font(16.0, 540.0)).color(ink).wrap().w_full());
    if let Some(more) = more {
        words = words.child(text(more).font(font(13.5, 450.0)).color(t.soft()).wrap().w_full());
    }
    touch(key, name).disabled(!can).w_full().min_h(ROW).justify_start().px(14.0).gap(12.0).press(t.tint(if can { 0.09 } else { 0.0 })).child(words)
}

pub fn flip(t: Theme, on: bool, can: bool) -> El {
    let knob = el().absolute(if on { 21.0 } else { 3.0 }, 3.0).size(20.0, 20.0).radius(10.0).fill(Color::srgb(0xffffff));
    el().size(44.0, 26.0).radius(13.0).fill(if on { t.accent() } else { t.tint(0.2) }).opacity(if can { 1.0 } else { 0.4 }).child(knob)
}

fn switch(s: &State, command: Command, more: Option<String>) -> El {
    let (t, on, can) = (s.theme, s.is_on(command) == Some(true), s.can(command));
    line(t, command.name(), command.name(), more, can)
        .role("switch")
        .checked(on)
        .child(flip(t, on, can))
        .on_press(move |s: &mut State, tx: &mut Tx| s.run(command, tx))
}

/// One to choose, with what it means under it, since a finger can't point at it to ask.
pub fn choice(t: Theme, name: impl Into<String>, more: Option<String>, on: bool, can: bool) -> El {
    let name = name.into();
    let mark = on.then(|| canvas(Shape::new().stroke(vec![[4.0, 12.5], [9.5, 18.0], [20.0, 6.0]], 2.4, t.accent())).size(24.0, 24.0));
    line(t, name.clone(), name, more, can).role("radio").checked(on).fill(t.tint(if on { 0.08 } else { 0.0 })).children(mark)
}

fn chips(t: Theme, label: &'static str) -> El {
    row().key(label).role("radiogroup").label(label).w_full().padding(3.0).gap(2.0).radius(13.0).fill(t.tint(0.05)).flex_wrap()
}

// ---- what there is to show

/// The products, cloud pictures, rainfall or forecast fields, whichever the view has.
fn choices(s: &State) -> El {
    let t = s.theme;
    let mut all = col().w_full().gap(6.0);
    match parts::view_shown(s) {
        3 => {
            all = all.children(many(s));
            for of in crate::forecast::field::Group::ALL {
                let some: Vec<Field> =
                    s.forecast.fields().into_iter().filter(|field| field.view() == s.forecast.field().view() && field.group() == of).collect();
                if some.is_empty() {
                    continue;
                }
                let rows = some.into_iter().map(|field| {
                    choice(t, field.name(), Some(field.about().to_owned()), field == s.forecast.field(), true).on_press(move |s: &mut State| {
                        s.choose_field(field);
                        s.close_menu();
                    })
                });
                all = all.child(title(t, of.name())).child(group(t).children(rows));
            }
        }
        2 => {
            let rows = Period::ALL
                .map(|period| choice(t, period.name(), None, s.rainfall.shown == Some(period), true).on_press(move |s: &mut State| s.show_rainfall(period)));
            all = all.child(group(t).children(rows));
        }
        1 => {
            let rows = Clouds::ALL.map(|kind| {
                choice(t, kind.name(), Some(satellite::meaning(kind).to_owned()), s.layers.clouds == kind, true)
                    .on_press(move |s: &mut State| s.show_clouds(kind))
            });
            all = all.child(with_solidity(s).child(solidity(s))).child(gives_way(s, group(t).children(rows)));
        }
        _ => {
            let rows = Product::ALL.into_iter().map(|product| {
                let (on, can) = (s.is_on(Command::Show(product)) == Some(true), s.can(Command::Show(product)));
                let about = if can { dock::about(s, product) } else { "Not measured by airport radars".to_owned() };
                choice(t, product.name(), Some(about), on, can).on_press(move |s: &mut State| s.choose(product))
            });
            all = all.child(group(t).children(rows));
            if !s.national {
                all = all.child(group(t).child(tilt(s)));
            }
            all = all.child(group(t).child(switch(s, Command::Dealias, None)));
        }
    }
    if parts::view_shown(s) != 1 {
        all = all.child(group(t).child(switch(s, Command::Smooth, None)));
    }
    all
}

/// What to see of many forecasts together, and what that means. `None` for a single forecast.
fn many(s: &State) -> Option<El> {
    s.forecast.model().members()?;
    let (t, now, there) = (s.theme, s.forecast.field().view(), s.forecast.views());
    let ways = View::ALL.into_iter().filter(|view| there.contains(view)).fold(chips(t, "How to look at many forecasts"), |group, view| {
        group.child(chip(t, view.name(), view.name(), view == now).grow(1.0).on_press(move |s: &mut State| s.choose_view(view)))
    });
    let about = text(now.about()).font(font(13.5, 450.0)).color(t.soft()).wrap().w_full().px(6.0);
    Some(col().w_full().gap(4.0).child(title(t, "From many forecasts")).child(ways).child(about))
}

fn tilt(s: &State) -> El {
    let t = s.theme;
    let step = |key: &'static str, command: Command, path: &'static str| {
        let can = s.can(command);
        touch(key, command.name())
            .size(TOUCH, TOUCH)
            .radius(12.0)
            .fill(t.tint(0.08))
            .disabled(!can)
            .opacity(if can { 1.0 } else { 0.4 })
            .on_press(move |s: &mut State, tx: &mut Tx| s.run(command, tx))
            .child(icon(path, t.ink()))
    };
    row()
        .w_full()
        .min_h(60.0)
        .pl(14.0)
        .pr(8.0)
        .gap(8.0)
        .items_center()
        .child(two_lines(text("Tilt").font(font(16.0, 540.0)).color(t.ink()), "Higher looks further up".to_owned(), t.soft()).grow(1.0))
        .child(step("tilt-down", Command::LowerTilt, DOWN))
        .child(text(format!("{:.1}\u{b0}", s.radar.tilt)).font(font(16.0, 640.0)).color(t.ink()))
        .child(step("tilt-up", Command::HigherTilt, parts::UP))
}

/// The forecast's models, and older runs of the one on show.
fn models(s: &State) -> El {
    let (t, now) = (s.theme, jiff::Zoned::now());
    let mut all = col().w_full().gap(6.0).child(title(t, "Run")).child(group(t).child(run(s, &now)));
    for (name, many) in [("Models", false), ("Many forecasts together", true)] {
        let rows = MODELS.iter().enumerate().filter(|(_, model)| model.members().is_some() == many).map(|(i, model)| {
            let about = format!("{}. {} ahead, {} apart", model.full_name(), forecast::reach_of(*model), forecast::cells_of(*model));
            choice(t, model.name(), Some(about), i == s.forecast.model, s.forecast.can_choose(i)).on_press(move |s: &mut State| {
                s.choose_model(i);
                s.close_menu();
            })
        });
        all = all.child(title(t, name)).child(group(t).children(rows));
    }
    all.children(many(s))
}

fn run(s: &State, now: &jiff::Zoned) -> El {
    let t = s.theme;
    let step = |key: &'static str, command: Command, path: &'static str| {
        let can = s.can(command);
        touch(key, command.name())
            .size(TOUCH, TOUCH)
            .radius(12.0)
            .fill(t.tint(0.08))
            .disabled(!can)
            .opacity(if can { 1.0 } else { 0.4 })
            .on_press(move |s: &mut State, tx: &mut Tx| s.run(command, tx))
            .child(icon(path, t.ink()))
    };
    let older = s.forecast.chosen_run().is_some();
    let (words, _) = forecast::source(s, Side::Left, now).unwrap_or(("Finding the newest run".to_owned(), false));
    let name = text(if older { "An older run" } else { "The newest run" }).font(font(16.0, 560.0)).color(if older { t.amber() } else { t.ink() });
    let words = two_lines(name, words, t.soft()).grow(1.0).items_center();
    row().w_full().min_h(64.0).px(8.0).gap(8.0).items_center().child(step("run-older", Command::OlderRun, BACK)).child(words).child(step(
        "run-newer",
        Command::NewerRun,
        ONWARD,
    ))
}

/// Steps, the way back to now, and how a timeline plays.
fn pace(s: &State) -> El {
    let (t, pace) = (s.theme, s.playback.pace);
    let step = |key: &'static str, name: &'static str, command: Command, path: &'static str| {
        let can = s.can(command);
        touch(key, name)
            .grow(1.0)
            .min_h(52.0)
            .gap(4.0)
            .radius(13.0)
            .fill(t.tint(0.08))
            .disabled(!can)
            .opacity(if can { 1.0 } else { 0.4 })
            .press(t.tint(0.1))
            .on_press(move |s: &mut State, tx: &mut Tx| s.run(command, tx))
            .child(icon(path, t.ink()))
            .child(text(name).font(font(15.0, 560.0)).color(t.ink()))
    };
    let steps =
        row().w_full().gap(8.0).child(step("step-back", "Back", Command::StepBack, BACK)).child(step("step-forward", "Forward", Command::StepForward, ONWARD));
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
    let newest = (!s.forecast.on).then(|| {
        group(t).child(line(t, "newest", "Back to now", None, !s.is_at_newest()).on_press(|s: &mut State| {
            s.show_newest();
            s.close_menu();
        }))
    });
    col().w_full().gap(6.0).child(steps).children(newest).child(title(t, "Speed")).child(speeds).child(title(t, "At the end")).child(endings)
}

/// What the clouds' past hour takes, before it's fetched over mobile data.
fn hour(s: &State) -> El {
    let t = s.theme;
    let words = |words: String, weight: f32, color: Color| text(words).font(font(15.5, weight)).color(color).wrap().w_full().px(6.0);
    let button = |key: &'static str, name: &'static str, fill: Color, ink: Color| {
        touch(key, name).w_full().min_h(52.0).radius(14.0).fill(fill).press(t.tint(0.1)).child(text(name).font(font(16.0, 620.0)).color(ink))
    };
    let play = |s: &mut State, tx: &mut Tx| {
        s.close_menu();
        s.start_playing();
        tx.request_poll();
    };
    let all = button("play-hour", "Play", t.accent(), Color::srgb(0xffffff)).on_press(move |s: &mut State, tx: &mut Tx| {
        s.allow_cloud_hour();
        play(s, tx);
    });
    // The radar's own hour is small, and plays without them.
    let radar = (!s.is_satellite_view()).then(|| button("play-radar", "Play the radar without them", t.tint(0.09), t.ink()).on_press(play));
    col()
        .w_full()
        .gap(10.0)
        .child(words(format!("About {} MB of mobile data", s.cloud_hour_mb()), 640.0, t.ink()))
        .child(words("Moving the map while it plays takes more. On Wi\u{2011}Fi it plays without asking.".to_owned(), 460.0, t.soft()))
        .child(all)
        .children(radar)
        .child(button("not-now", "Not now", t.tint(0.09), t.ink()).on_press(close))
}

// ---- layers, tools and places to go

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

fn layers(s: &State) -> El {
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
fn with_solidity(s: &State) -> El {
    group(s.theme).fill(s.theme.tint(if s.clouds_held { 0.0 } else { 0.045 }))
}

/// How solid the clouds are, which has a surface of its own while it's the only thing left of the sheet.
fn solidity(s: &State) -> El {
    let t = s.theme;
    let word = |word: &'static str| text(word).font(bar_font(12.0, 520.0)).color(t.soft());
    let ends = row().absolute(0.0, 3.0).w_full().justify_between().inert().child(word("Clear")).child(word("Solid"));
    let slider = el().grow(1.0).shrink().min_w(0.0).child(satellite::slider(s, TOUCH, 4.0, 20.0).w_full().pt(12.0)).child(ends);
    let line = row().key("solidity").w_full().px(14.0).py(4.0).gap(16.0).items_center().radius(14.0);
    let line = if s.clouds_held { line.fill(t.surface().alpha(0.96)) } else { line };
    line.child(text("Clouds").font(font(16.0, 540.0)).color(t.ink())).child(slider)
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
        line(t, command.name(), command.name(), Some(about), can).fill(t.tint(if on { 0.08 } else { 0.0 })).child(icon(ONWARD, t.soft())).on_press(
            move |s: &mut State, tx: &mut Tx| {
                close(s);
                s.run(command, tx);
            },
        )
    };
    group(t)
        .child(tool(Command::Measure, "Tap two points on the map"))
        .child(tool(Command::Rotation, "Tap a storm to see how fast it turns"))
        .child(tool(Command::Section, "Draw a line to see a storm from the side"))
        .child(tool(Command::Sounding, "Tap a spot for the air above it"))
        .child(tool(Command::Compare, "Two maps that move together"))
}

fn go_to(s: &State) -> El {
    let t = s.theme;
    let go = |command: Command, name: &'static str| {
        line(t, command.name(), name, None, s.can(command)).on_press(move |s: &mut State, tx: &mut Tx| {
            close(s);
            s.run(command, tx);
        })
    };
    let country = match (s.national, s.forecast.on || !s.layers.radar) {
        (true, true) => "Zoom back in",
        (true, false) => "Back to one radar",
        (false, _) => "The whole country",
    };
    let here = go(Command::Locate, if s.location.asking { "Finding your location" } else { "My location" })
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .child(icon(HERE, t.accent()));
    let first =
        group(t).child(row().w_full().items_center().child(here).child(week_button(t, |s, _| s.show_week_here()))).child(go(Command::National, country));
    let find =
        line(t, "find-radar", "Find a radar\u{2026}", Some("By city or its letters".into()), true).on_press(|s: &mut State, tx: &mut Tx| s.open_picker(tx));
    let mut all = col().w_full().gap(6.0).child(first).child(title(t, "Your places"));
    let mut saved = group(t);
    for (i, place) in s.places.iter().enumerate() {
        let go = line(t, format!("go-{i}"), place.name.clone(), None, true)
            .grow(1.0)
            .shrink()
            .min_w(0.0)
            .child(dot(10.0, places::color(t, &s.status(place))))
            .on_press(move |s: &mut State| {
                close(s);
                s.visit(i);
            });
        saved = saved.child(
            row().key(format!("go-row-{i}")).w_full().items_center().child(go).child(week_button(t, move |s, tx| super::super::week::show_place(s, tx, i))),
        );
    }
    let edit = line(t, "edit-places", if s.places.is_empty() { "Save a place\u{2026}" } else { "Edit places and alerts\u{2026}" }, None, true)
        .child(icon(ONWARD, t.soft()))
        .on_press(|s: &mut State| s.open = Some(Open::Places));
    let spot = line(t, "week-spot", "Next 7 days at another spot\u{2026}", None, true).child(icon(ONWARD, t.soft())).on_press(|s: &mut State| s.pick_week());
    all = all.child(saved.child(spot).child(edit)).child(title(t, "Radars"));
    all.child(group(t).child(find).child(go(Command::NextRadar, "See this spot from another radar")))
}

/// Opens the next seven days at the place it's beside.
fn week_button(t: Theme, press: impl Fn(&mut State, &mut Tx) + 'static) -> El {
    let words = text("7 days").font(bar_font(13.5, 600.0)).color(t.ink());
    el().px(6.0).child(
        touch("week", "Next 7 days")
            .px(12.0)
            .gap(6.0)
            .radius(12.0)
            .fill(t.tint(0.08))
            .press(t.tint(0.1))
            .on_press(move |s: &mut State, tx: &mut Tx| press(s, tx))
            .child(super::super::week::sign(t, 24.0))
            .child(words),
    )
}

/// That alerts stop when this closes. It comes before the places, where someone who is setting them up can't miss it.
fn only_while_open(t: Theme) -> El {
    let words = |words: &'static str, weight: f32| text(words).font(font(15.0, weight)).color(t.ink()).wrap().w_full();
    col()
        .key("only-while-open")
        .role("note")
        .w_full()
        .px(14.0)
        .py(12.0)
        .gap(6.0)
        .radius(14.0)
        .fill(t.amber().alpha(0.14))
        .border(1.5, t.amber())
        .child(words(ONLY_WHILE_OPEN, 620.0))
        .child(words(KEEP_THE_PHONES_OWN, 480.0))
}

fn places(s: &State) -> El {
    let t = s.theme;
    let naming = matches!(s.editing, Some(Editing::Naming { .. } | Editing::Renaming { .. }));
    // Large words would leave the name below the fold.
    let mut all = col().w_full().gap(8.0).children(naming.then(|| name_field(s))).child(only_while_open(t));
    for (note, color) in super::super::places::notes(s) {
        all = all.child(text(note).font(font(14.5, 480.0)).color(color).wrap().w_full().px(6.0));
    }
    let mut saved = group(t);
    for (i, place) in s.places.iter().enumerate() {
        let status = s.status(place);
        let words = match &status {
            Status::Clear => "No warnings".to_owned(),
            Status::Warned(w, more) => format!("{}{}", w.title(), if *more > 0 { format!(" and {more} more") } else { String::new() }),
            Status::Outside => "Not covered by the Weather Service".to_owned(),
            Status::Incomplete => "Some warnings are missing".to_owned(),
            Status::Unchecked => "Can\u{2019}t check every warning yet".to_owned(),
            Status::Unknown => "Checking for warnings".to_owned(),
        };
        let tool = |key: &'static str, name: &'static str, press: fn(&mut State, usize)| {
            touch(key, format!("{name} {}", place.name))
                .px(8.0)
                .radius(11.0)
                .press(t.tint(0.1))
                .on_press(move |s: &mut State| press(s, i))
                .child(text(name).font(font(14.5, 560.0)).color(t.accent()))
        };
        let go = line(t, format!("saved-{i}"), place.name.clone(), Some(words), true)
            .grow(1.0)
            .shrink()
            .min_w(0.0)
            .pr(4.0)
            .on_press(move |s: &mut State| s.visit(i));
        saved = saved.child(
            row()
                .key(format!("place-row-{i}"))
                .w_full()
                .items_center()
                .pr(6.0)
                .child(el().pl(14.0).child(dot(10.0, places::color(t, &status))))
                .child(go)
                .child(tool("rename", "Rename", State::rename_place))
                .child(tool("remove", "Remove", State::remove_place)),
        );
    }
    if !s.places.is_empty() {
        all = all.child(saved);
    }
    let add = |key: &'static str, name: &'static str| {
        touch(key, name).grow(1.0).px(12.0).radius(13.0).fill(t.tint(0.09)).press(t.tint(0.1)).child(text(name).font(font(15.0, 580.0)).color(t.ink()))
    };
    let mut adds =
        row().w_full().gap(8.0).flex_wrap().child(add("pick-place", if s.is_picking() { "Cancel" } else { "Add from the map" }).on_press(State::pick_place));
    if let Some(here) = s.location.at {
        adds = adds.child(add("add-here", "Add my location").on_press(move |s: &mut State| s.name_place(here)));
    }
    all.child(adds)
}

/// What to call a place.
fn name_field(s: &State) -> El {
    let t = s.theme;
    let Some(name) = s.editing.as_ref().and_then(Editing::name) else { return el() };
    let field = text_input(name, font(17.0, 480.0))
        .key("place-name")
        .label("Name")
        .placeholder("Name, such as Home", t.soft())
        .color(t.ink())
        .single_line()
        .max_len(NAME_MAX)
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .px(14.0)
        .py(13.0)
        .radius(13.0)
        .fill(t.tint(0.07))
        .on_edit_opt(|s: &mut State| s.editing.as_mut().and_then(Editing::name_mut))
        .on_submit(|s: &mut State, _: &mut Tx| s.finish_editing());
    let blank = tidy(&name.text).is_none();
    let save = touch("save-place", "Save")
        .px(18.0)
        .radius(13.0)
        .fill(t.tint(0.12))
        .press(t.tint(0.1))
        .disabled(blank)
        .opacity(if blank { 0.5 } else { 1.0 })
        .on_press(State::finish_editing);
    row().key("naming").w_full().gap(8.0).items_center().child(field).child(save.child(text("Save").font(font(15.0, 620.0)).color(t.ink())))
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
    fn units<T: Copy + PartialEq + 'static>(t: Theme, name: &'static str, now: T, all: &[(T, &'static str)], set: fn(&mut State, T)) -> El {
        let group = row().role("radiogroup").label(name).padding(3.0).radius(13.0).fill(t.tint(0.06));
        let group = all.iter().fold(group, |group, &(unit, shown)| {
            group.child(chip(t, shown, shown, unit == now).on_press(move |s: &mut State| {
                set(s, unit);
                s.save_prefs();
            }))
        });
        row().w_full().px(6.0).py(3.0).gap(8.0).items_center().flex_wrap().child(text(name).font(font(16.0, 520.0)).color(t.ink()).grow(1.0)).child(group)
    }
    let u = s.units;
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
        .child(units(t, "Distance", u.distance, &[(Distance::Miles, "mi"), (Distance::Kilometres, "km")], |s, distance| {
            s.units = Units { distance, ..s.units }
        }))
        .child(units(t, "Height", u.height, &[(Height::Feet, "ft"), (Height::Metres, "m")], |s, height| s.units = Units { height, ..s.units }))
        .child(units(t, "Temperature", u.temperature, &[(Temperature::Fahrenheit, "\u{b0}F"), (Temperature::Celsius, "\u{b0}C")], |s, temperature| {
            s.units = Units { temperature, ..s.units }
        }))
        .child(units(
            t,
            "Wind",
            u.wind,
            &[(Wind::Knots, "kt"), (Wind::MilesPerHour, "mph"), (Wind::KilometresPerHour, "km/h"), (Wind::MetresPerSecond, "m/s")],
            |s, wind| s.units = Units { wind, ..s.units },
        ))
}

/// The search for a radar, at the top, since the keyboard has the bottom.
fn find(s: &State, cx: &Cx<State>) -> El {
    let t = s.theme;
    let pads = glass_now().pads;
    let Some(picker) = &s.picker else { return el() };
    let field = text_input(&picker.query, font(17.0, 450.0))
        .key("search")
        .label("Find a radar")
        .placeholder("City or letters", t.soft())
        .color(t.ink())
        .grow(1.0)
        .px(16.0)
        .py(15.0)
        .on_edit(|s: &mut State| &mut s.picker.get_or_insert_default().query)
        .on_key(|s: &mut State, e, _: &mut Tx| s.on_picker_key(e));
    let shut = touch("close", "Close").on_press(close).child(icon(CLOSE, t.ink()));
    let found = s.matches();
    let mut rows = col().key("sheet-list").w_full().px(8.0).pb(8.0).shrink().min_h(0.0).scroll(ScrollSpec::default());
    if found.is_empty() {
        rows = rows.child(text("No radar by that name").font(font(15.0, 480.0)).color(t.soft()).px(12.0).py(12.0));
    }
    for site in found {
        let away = s.units.rough_distance(geo::distance_bearing(s.camera.center, site.at).0);
        let more = format!("{}{} \u{b7} {away} away", site.id, if site.is_airport() { ", airport radar" } else { "" });
        rows = rows.child(line(t, format!("site-{}", site.id), site.name, Some(more), true).on_press(move |s: &mut State| s.open_site(site)));
    }
    let [w, h] = s.window;
    let wide = if is_sideways(s) { SIDE_W } else { w - 2.0 * EDGE };
    let left = if is_sideways(s) { pads[3] + EDGE } else { EDGE };
    let tall = (h - pads[0] - 2.0 * EDGE - cx.keyboard_inset()).min(h * 0.55).max(180.0);
    let surface = solid(glass(t, col().child(row().w_full().items_center().child(field).child(shut)).child(rule(t)).child(rows)))
        .fill(t.surface().alpha(0.96))
        .key("picker")
        .w(wide)
        .max_h(tall)
        .radius(20.0)
        .clip_rounded(20.0);
    el().key("picker-place").absolute(left, pads[0] + EDGE).child(surface)
}
