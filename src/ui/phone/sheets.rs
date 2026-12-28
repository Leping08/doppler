//! What rises from the bottom of a phone when it's asked for, or comes in from the side when the phone is on its side: the layers,
//! the choices, the places, the warnings. Only one is open at a time, part of the map always stays in sight above it, and Back
//! puts it away.

mod hour;
mod saved;

use super::super::icons::{CLOSE, icon};
use super::super::rows::{group, line};
use super::parts::touch;
use super::*;
use crate::picker::Picker;

pub const SIDE_W: f32 = 372.0;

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

/// Whichever sheet was asked for, if any.
pub fn open(s: &State, cx: &mut Cx<State>) -> Option<El> {
    // The map is what's wanted then, and all of it.
    if s.is_picking() || s.is_picking_week() {
        return None;
    }
    if let Some(picker) = &s.picker {
        return Some(find(s, picker, cx));
    }
    let content = match s.open {
        Some(Open::Layers) => sheet(s, "Layers", None, menus::layers(s)),
        Some(Open::GoTo) => sheet(s, "Go to", None, menus::go_to(s)),
        Some(Open::More) => sheet(s, "More", None, menus::more(s)),
        Some(Open::Places) => sheet(s, "Your places", None, saved::places(s)),
        Some(Open::Pace) => sheet(s, "Time", None, menus::pace(s)),
        Some(Open::Week) => headed(s, week::title(s), Some("Next 7 days"), None, week::body(s, panels::inner(s) + 4.0), close),
        Some(Open::Hour) => sheet(s, "The past hour of clouds", None, hour::hour(s)),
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

/// A sheet that `close` puts away.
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

/// The search for a radar, at the top, since the keyboard has the bottom.
fn find(s: &State, picker: &Picker, cx: &Cx<State>) -> El {
    let t = s.theme;
    let pads = glass_now().pads;
    let field = picker::search(t, picker, font(17.0, 450.0), "City or letters").grow(1.0).px(16.0).py(15.0);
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
