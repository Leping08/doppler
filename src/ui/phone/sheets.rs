//! What rises from the bottom of a phone when it's asked for, or comes in from the side when the phone is on its side: the layers,
//! the choices, the places, the warnings. Only one is open at a time, part of the map always stays in sight above it, and Back
//! puts it away.

use super::super::icons::{CLOSE, icon};
use super::super::rows::{group, line};
use super::parts::touch;
use super::*;
use crate::places::{Editing, NAME_MAX, Status, tidy};

pub const SIDE_W: f32 = 372.0;

/// What someone setting up alerts has to know, since nothing watches for them once this is closed.
pub const ONLY_WHILE_OPEN: &str = "Doppler checks for warnings only while it\u{2019}s open on your screen. Once you close it or lock your phone, it can\u{2019}t alert you.";
pub const KEEP_THE_PHONES_OWN: &str = "Keep your phone\u{2019}s own emergency alerts turned on. They\u{2019}re in your phone\u{2019}s Settings, usually under Safety and emergency.";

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
        Some(Open::Layers) => sheet(s, "Layers", None, menus::layers(s)),
        Some(Open::GoTo) => sheet(s, "Go to", None, menus::go_to(s)),
        Some(Open::More) => sheet(s, "More", None, menus::more(s)),
        Some(Open::Places) => sheet(s, "Your places", None, places(s)),
        Some(Open::Pace) => sheet(s, "Time", None, menus::pace(s)),
        Some(Open::Week) => headed(s, super::super::week::title(s), Some("Next 7 days"), None, super::super::week::body(s, panels::inner(s) + 4.0), close),
        Some(Open::Hour) => sheet(s, "The past hour of clouds", None, hour(s)),
        Some(Open::Fields) => sheet(s, "What to show", None, menus::choices(s)),
        Some(Open::Models) => sheet(s, "Forecast model", None, menus::models(s)),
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
    let names = col().grow(1.0).shrink().min_w(0.0).child(text(name).role("heading").font(bar_font(19.0, 680.0)).color(t.ink()).w_full().truncate()).children(more);
    let head = menus::gives_way(s, row()).w_full().pl(indent).pr(10.0).pt(8.0).pb(4.0).gap(2.0).items_center().children(before).child(names).child(shut);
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

/// What the clouds' past hour takes, before it's fetched over mobile data.
fn hour(s: &State) -> El {
    let t = s.theme;
    let words = |words: String, weight: f32, color: Color| text(words).font(font(15.5, weight)).color(color).wrap().w_full().px(6.0);
    let button = |key: &'static str, name: &'static str, fill: Color, ink: Color| touch(key, name).w_full().min_h(52.0).radius(14.0).fill(fill).press(t.tint(0.1)).child(text(name).font(font(16.0, 620.0)).color(ink));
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

/// That alerts stop when this closes. It comes before the places, where someone who is setting them up can't miss it.
fn only_while_open(t: Theme) -> El {
    let words = |words: &'static str, weight: f32| text(words).font(font(15.0, weight)).color(t.ink()).wrap().w_full();
    col().key("only-while-open").role("note").w_full().px(14.0).py(12.0).gap(6.0).radius(14.0).fill(t.amber().alpha(0.14)).border(1.5, t.amber()).child(words(ONLY_WHILE_OPEN, 620.0)).child(words(KEEP_THE_PHONES_OWN, 480.0))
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
        let tool = |key: &'static str, name: &'static str, press: fn(&mut State, usize)| touch(key, format!("{name} {}", place.name)).px(8.0).radius(11.0).press(t.tint(0.1)).on_press(move |s: &mut State| press(s, i)).child(text(name).font(font(14.5, 560.0)).color(t.accent()));
        let go = line(t, format!("saved-{i}"), place.name.clone(), Some(words), true).grow(1.0).shrink().min_w(0.0).pr(4.0).on_press(move |s: &mut State| s.visit(i));
        saved = saved.child(row().key(format!("place-row-{i}")).w_full().items_center().pr(6.0).child(el().pl(14.0).child(dot(10.0, places::color(t, &status)))).child(go).child(tool("rename", "Rename", State::rename_place)).child(tool("remove", "Remove", State::remove_place)));
    }
    if !s.places.is_empty() {
        all = all.child(saved);
    }
    let add = |key: &'static str, name: &'static str| touch(key, name).grow(1.0).px(12.0).radius(13.0).fill(t.tint(0.09)).press(t.tint(0.1)).child(text(name).font(font(15.0, 580.0)).color(t.ink()));
    let mut adds = row().w_full().gap(8.0).flex_wrap().child(add("pick-place", if s.is_picking() { "Cancel" } else { "Add from the map" }).on_press(State::pick_place));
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
    let save = touch("save-place", "Save").px(18.0).radius(13.0).fill(t.tint(0.12)).press(t.tint(0.1)).disabled(blank).opacity(if blank { 0.5 } else { 1.0 }).on_press(State::finish_editing);
    row().key("naming").w_full().gap(8.0).items_center().child(field).child(save.child(text("Save").font(font(15.0, 620.0)).color(t.ink())))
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
    let surface = solid(glass(t, col().child(row().w_full().items_center().child(field).child(shut)).child(rule(t)).child(rows))).fill(t.surface().alpha(0.96)).key("picker").w(wide).max_h(tall).radius(20.0).clip_rounded(20.0);
    el().key("picker-place").absolute(left, pads[0] + EDGE).child(surface)
}
