//! The bar along the top: what the map shows, the radar it's from, and the warnings. The views' names and pictures are the phone's
//! tabs too.

use super::icons::{AHEAD, CLOUD, DROP, RADAR, small};
use super::*;

/// The four things the map can show, one at a time.
pub const VIEWS: [(&str, &str); 4] = [("Radar", RADAR), ("Satellite", CLOUD), ("Rainfall", DROP), ("Forecast", AHEAD)];
/// The room they take.
const VIEWS_W: f32 = 396.0;
const GAP: f32 = 8.0;
/// How wide the window has to be for the last scan's time beside what's wrong.
const ROOMY_W: f32 = 1040.0;

pub fn view_shown(s: &State) -> usize {
    match () {
        _ if s.forecast.on => 3,
        _ if s.rainfall.shown.is_some() => 2,
        _ if s.is_satellite_view() => 1,
        _ => 0,
    }
}

pub fn show_view(s: &mut State, view: usize) {
    s.close_menu();
    if view_shown(s) != view {
        [State::show_radar, State::show_satellite, State::show_last_rainfall, State::show_forecast][view](s);
    }
}

/// A view's own color, and its words'. Forecasts are violet wherever they're named.
pub fn view_colors(t: Theme, view: usize, on: bool) -> (Color, Color) {
    match (on, view) {
        (false, _) => (t.tint(0.0), t.soft()),
        (true, 3) => (t.forecast(), Color::srgb(0xffffff)),
        (true, _) => (t.tint(0.14), t.ink()),
    }
}

/// What of the view is on show, for the button that opens the choice of others.
pub fn shown_name(s: &State) -> String {
    match view_shown(s) {
        3 => s.forecast.field().short_name().to_owned(),
        2 => format!("{} hours", s.rainfall.shown.map_or(24, Period::hours)),
        1 => s.layers.clouds.name().to_owned(),
        _ => s.shown_product().name().to_owned(),
    }
}

pub fn view(s: &State, cx: &mut Cx<State>) -> El {
    // Windows' own buttons are drawn over the map, and have to stand out from it as the controls do.
    cx.caption_color(s.theme.ink());
    row()
        .key("top")
        .absolute(0.0, 0.0)
        .w_full()
        .h(52.0)
        .pl(lead(cx))
        .pr(cx.chrome_insets().trailing + MARGIN)
        .items_center()
        .window_drag()
        .gap(GAP)
        .child(views(s))
        .children(names_radar(s).then(|| site_button(s)))
        .child(spacer())
        .child(row().on_layout(|s: &mut State, [x, ..]| s.warnings_at = x).children(warnings::button(s)))
}

/// Where the radar's button is, for the search that opens under it.
pub fn site_at(cx: &Cx<State>) -> f32 {
    lead(cx) + VIEWS_W + GAP
}

/// The radar's name is of use in its own view, and over rainfall seen from there. A forecast and the clouds aren't any radar's.
pub fn names_radar(s: &State) -> bool {
    s.layers.radar && !s.forecast.on
}

fn views(s: &State) -> El {
    let t = s.theme;
    let choices = VIEWS.iter().enumerate().map(|(view, &(name, path))| {
        let on = view_shown(s) == view;
        let (fill, words) = view_colors(t, view, on);
        row()
            .key(name)
            .role("radio")
            .label(name)
            .checked(on)
            .h(28.0)
            .px(9.0)
            .gap(6.0)
            .grow(1.0)
            .items_center()
            .justify_center()
            .radius(14.0)
            .fill(fill)
            .hover(t.tint(if on { 0.0 } else { 0.05 }))
            .focusable(true)
            .on_press(move |s: &mut State| show_view(s, view))
            .child(small(path, 17.0, words))
            .child(text(name).font(STRONG).color(words))
    });
    glass(t, row().key("showing").role("radiogroup").label("What the map shows").w(VIEWS_W).h(34.0).px(3.0).items_center().children(choices)).radius(17.0)
}

/// The radar's name, and if something's wrong, what that is and when the last scan was. Otherwise the bar at the bottom says how old
/// the scan is, beside the time.
fn site_button(s: &State) -> El {
    let t = s.theme;
    let (color, trouble) = match (s.shown_link(), s.age()) {
        (Link::Connecting, None) => (Color::srgb(0x7c8698), Some("Connecting")),
        (Link::Connecting, _) => (t.amber(), Some("Reconnecting")),
        (Link::Offline, _) => (t.amber(), Some(if s.online() { "No signal" } else { "Offline" })),
        (Link::Live, Some(_)) if s.is_live() => (t.live(), None),
        (Link::Live, Some(_)) => (t.amber(), Some("Late")),
        (Link::Live, None) => (t.amber(), Some("No echoes yet")),
    };
    let is_lost = matches!(s.shown_link(), Link::Connecting | Link::Offline);
    // A narrow window has only the room to say what's wrong.
    let last = s.newest_ms().filter(|_| is_lost && s.window[0] >= ROOMY_W).map(|ms| format!(" \u{b7} last scan {}", clock(ms)));
    let trouble = trouble.map(|trouble| format!("{trouble}{}", last.unwrap_or_default()));
    let name = if s.national { "All radars" } else { s.site.name };
    let button = row()
        .key("site")
        .role("button")
        .label(format!("{name}, {}. Change radar", trouble.as_deref().unwrap_or("live")))
        .help("Choose another radar")
        .h(34.0)
        .px(13.0)
        .gap(9.0)
        .items_center()
        .child(dot(7.0, color))
        .child(text(name).font(TITLE).color(t.ink()).shrink().min_w(48.0).truncate())
        .children(trouble.map(|trouble| text(trouble).font(SMALL).color(t.soft()).shrink().min_w(48.0).truncate()))
        .child(chevron(t))
        .hover(t.tint(0.05))
        .press(t.tint(0.09))
        .focusable(true)
        .on_press(|s: &mut State, tx: &mut Tx| if s.picker.is_some() { s.picker = None } else { s.open_picker(tx) });
    // In a narrow window this gives way, so that the warnings never have to.
    glass(t, button).radius(17.0).shrink().min_w(0.0)
}
