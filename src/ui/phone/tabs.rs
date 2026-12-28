//! The controls: the views as tabs along the bottom, which is where phones have them, with the timeline and the colours right
//! above, and four buttons at the side that open the rest.

use super::parts::{HERE, LAYERS, MORE, SIDE, VIEWS, badge, icon, side};
use super::*;

const TAB_H: f32 = 56.0;
pub const RAIL_W: f32 = 72.0;

fn has_key(s: &State) -> bool {
    parts::key(s).is_some()
}

pub fn rooms(s: &State) -> [f32; 2] {
    let pads = glass_now().pads;
    let grown = (glass_now().words.min(1.25) - 1.0) * 16.0;
    let bar = 6.0 + TOUCH + 4.0 + TOUCH + 4.0;
    if is_sideways(s) {
        return [pads[0] + EDGE + SIDE, EDGE + pads[2] + 6.0 + TOUCH + 6.0];
    }
    let place = if warned::stands_out(s) { TOUCH + EDGE } else { 0.0 };
    [pads[0] + 4.0 + TOUCH + place, bar + TAB_H + grown + pads[2]]
}

const BUTTONS: f32 = 4.0;

/// Where the side buttons start, clear of the lowest note. Two lines of credits or one, they stay where they are.
fn side_top(s: &State) -> f32 {
    s.window[1] - rooms(s)[1] - 62.0 - BUTTONS * SIDE - (BUTTONS - 1.0) * EDGE
}

/// Where the side buttons start, if there are any under the map's cards.
pub fn buttons_top(s: &State) -> f32 {
    if is_on() && !is_sideways(s) { side_top(s) - EDGE } else { f32::INFINITY }
}

/// What the side buttons hide of the map.
pub fn beside(s: &State) -> [f32; 4] {
    let ([w, h], bottom) = (s.window, rooms(s)[1]);
    if is_sideways(s) { [0.0, 0.0, left(s) - EDGE, h] } else { [w - SIDE - EDGE, side_top(s), w, h - bottom] }
}

fn tab(s: &State, view: usize) -> El {
    let (t, (name, path)) = (s.theme, VIEWS[view]);
    let on = parts::view_shown(s) == view;
    let (fill, words) = parts::view_colors(t, view, on);
    let mark = row().w(60.0).h(30.0).items_center().justify_center().radius(15.0).fill(fill).child(icon(path, words));
    let named = text(name).font(bar_font(12.0, if on { 680.0 } else { 560.0 })).color(if on { t.ink() } else { t.soft() });
    col()
        .key(name)
        .role("radio")
        .label(name)
        .checked(on)
        .min_h(TAB_H)
        .items_center()
        .justify_center()
        .gap(1.0)
        .focusable(true)
        .on_press(move |s: &mut State| parts::show_view(s, view))
        .child(mark)
        .child(named)
}

/// What the view shows and its colours.
fn second(s: &State, width: f32) -> El {
    const LEAST_KEY: f32 = 100.0;
    let shows = s.rainfall.shown.is_none();
    // About how wide the button is, which leaves the rest for the colours. The longest names are cut short for them.
    let named = if shows {
        (parts::shown_name(s).len() as f32 * 8.4 * glass_now().words.min(1.25) + 44.0).clamp(84.0, (width - LEAST_KEY - 28.0).max(84.0))
    } else {
        0.0
    };
    let shows = shows.then(|| parts::shows(s).max_w(named.max(width * 0.4)));
    let key = Some(width - named - 28.0).filter(|room| *room >= LEAST_KEY).and_then(|room| parts::key_across(s, room));
    row()
        .w(width)
        .min_h(TOUCH)
        .items_center()
        .justify_between()
        .children(shows)
        .children(key.map(|key| el().pr(12.0).pl(if s.rainfall.shown.is_some() { 12.0 } else { 0.0 }).child(key)))
}

fn side_buttons(s: &State) -> El {
    let t = s.theme;
    let layers = el()
        .child(side(t, "layers", "Layers", "Layers", icon(LAYERS, t.ink())).on_press(|s: &mut State| toggle(s, Open::Layers)))
        .children(badge(layers::how_many_on(s)).map(|badge| badge.absolute(40.0, -5.0).inert()));
    let here = side(t, "go-to", "Go to", "Go to a place or a radar", icon(HERE, t.ink())).on_press(|s: &mut State| toggle(s, Open::GoTo));
    let more = side(t, "more", "More", "Tools and settings", icon(MORE, t.ink())).on_press(|s: &mut State| toggle(s, Open::Map));
    let buttons = if is_sideways(s) { row() } else { col() };
    let week = side(t, "week", "7 days", "Next 7 days", week::sign(t, 25.0)).on_press(|s: &mut State| {
        (s.list_open, s.selected) = (false, None);
        s.toggle_week();
    });
    buttons.key("side").gap(EDGE).child(week).child(layers).child(here).child(more)
}

/// Where the tabs along the side end, when the phone is on its side.
pub fn left(s: &State) -> f32 {
    if is_sideways(s) { RAIL_W + glass_now().pads[3] + EDGE } else { EDGE }
}

/// The controls with the phone on its side: the tabs down the left, and the rest along the top and the bottom, as far as an open
/// sheet leaves them.
fn sideways(s: &State) -> Vec<El> {
    let (t, pads, [w, h]) = (s.theme, glass_now().pads, s.window);
    let left = left(s);
    let rail = col()
        .key("views")
        .role("radiogroup")
        .label("What the map shows")
        .absolute(0.0, 0.0)
        .w(left - EDGE)
        .h(h)
        .pl(pads[3])
        .pb(pads[2])
        .justify_center()
        .gap(4.0)
        .fill(t.surface().alpha(0.92));
    let rail = (0..4).fold(rail, |rail, view| rail.child(tab(s, view)));
    let sheet = sheets::room(s).map(|[from, ..]| from);
    let room = sheet.unwrap_or(w) - left - EDGE;
    let mut top = row().key("top").absolute(left, pads[0] + EDGE).w(room).gap(EDGE).items_center();
    // The radar's name gives way to warnings, whose words matter more.
    let buttons = if sheet.is_none() { BUTTONS * (SIDE + EDGE) } else { 0.0 };
    let named = (room - buttons - EDGE).min(560.0) * if warned::stands_out(s) { 0.36 } else { 0.5 };
    let whence = parts::whence(s).map(|whence| whence.max_w(named.max(120.0)));
    let rest = room - buttons - EDGE - if whence.is_some() { named.max(120.0) } else { 0.0 };
    top = top.children(whence);
    // The sheet has the warnings, or covers where they'd be.
    let warned = (sheet.is_none() || rest > 150.0).then(|| match warned::at_a_place(s, rest.min(330.0)) {
        Some(line) => Some(line),
        None if warned::stands_out(s) => Some(warned::blocks(s, rest.min(430.0))),
        None => warned::button(s, rest),
    });
    top = top.child(spacer()).children(warned.flatten()).children(sheet.is_none().then(|| side_buttons(s)));
    // The colours go first where there isn't room for them.
    let line = if room > 560.0 { room * 0.52 } else { room - 12.0 };
    let second = (room > 560.0).then(|| second(s, room - line - 20.0));
    let bar = row().w(room).h(TOUCH + 12.0).px(6.0).gap(8.0).items_center().child(parts::timeline(s, line)).children(second);
    // One at a saved place has the line, and what else there is to say goes under it.
    let at_a_place = sheet.is_none() && warned::is_at_a_place(s);
    let more = at_a_place.then(|| warned::button(s, rest)).flatten();
    let more = more.map(|more| row().key("more-warnings").absolute(left, pads[0] + EDGE + SIDE + 4.0).w(room - buttons).justify_end().child(more));
    let bar = solid(glass(t, bar)).key("bar").absolute(left, h - TOUCH - 12.0 - pads[2]);
    [Some(solid(rail)), Some(top), more, Some(bar)].into_iter().flatten().collect()
}

pub fn controls(s: &State) -> Vec<El> {
    if is_sideways(s) {
        return sideways(s);
    }
    let (t, pads, w, h) = (s.theme, glass_now().pads, s.window[0], s.window[1]);
    // The ones that stand out are named on a line of their own. One at a saved place has that line, and the count stays above it.
    let whole = w - 2.0 * EDGE;
    let at_a_place = warned::at_a_place(s, whole);
    let counted = at_a_place.is_some() || !warned::stands_out(s);
    let line = at_a_place.or_else(|| warned::stands_out(s).then(|| warned::blocks(s, whole)));
    let place = line.map(|line| line.absolute(EDGE, pads[0] + 4.0 + TOUCH + EDGE));
    let top =
        row().key("top").absolute(EDGE, pads[0] + 4.0).w(whole).gap(EDGE).items_center().children(parts::whence(s).map(|whence| whence.max_w(whole * 0.58)));
    let top = top.child(spacer()).children(if counted { warned::button(s, whole * 0.45) } else { None });
    let bottom = rooms(s)[1];
    let tabs = (0..4).fold(row().key("views").role("radiogroup").label("What the map shows").w(w), |tabs, view| tabs.child(tab(s, view).w(w / 4.0)));
    let second = (has_key(s) || s.rainfall.shown.is_none()).then(|| second(s, w - 16.0));
    let bar = col()
        .w(w)
        .h(bottom + 20.0)
        .px(8.0)
        .pt(6.0)
        .gap(4.0)
        .child(parts::timeline(s, w - 16.0))
        .children(second)
        .child(el().absolute(0.0, bottom - pads[2] - TAB_H - (glass_now().words.min(1.25) - 1.0) * 16.0).child(tabs));
    let bar = solid(glass(t, bar)).fill(t.surface().alpha(0.93)).key("bar").radius(18.0).absolute(0.0, h - bottom);
    let side = el().key("side-place").absolute(w - SIDE - EDGE, side_top(s)).child(side_buttons(s));
    let side = (!sheets::is_over_the_map(s)).then_some(side);
    // Two of these have the timeline in them, over where it is in the bar.
    let bar = (s.open.is_some() || s.list_open || !panels::is_open(s)).then_some(bar);
    vec![top].into_iter().chain(bar).chain(side).chain(place).collect()
}
