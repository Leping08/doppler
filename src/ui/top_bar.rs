//! The bar along the top: what the map shows, the radar it's from, and the warnings. The views' names and pictures are the phone's
//! tabs too.

use super::icons::{AHEAD, CLOUD, DROP, RADAR, small};
use super::*;

/// The room the views' names take.
const VIEWS_W: f32 = 396.0;
const GAP: f32 = 8.0;
/// How wide the window has to be for the last scan's time beside what's wrong.
const ROOMY_W: f32 = 1040.0;

/// The four things the map can show, one at a time.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Showing {
    Radar,
    Satellite,
    Rainfall,
    Forecast,
}

impl Showing {
    pub const ALL: [Self; 4] = [Self::Radar, Self::Satellite, Self::Rainfall, Self::Forecast];

    pub fn now(s: &State) -> Self {
        if s.forecast.on {
            Self::Forecast
        } else if s.rainfall.shown.is_some() {
            Self::Rainfall
        } else if s.is_satellite_view() {
            Self::Satellite
        } else {
            Self::Radar
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Radar => "Radar",
            Self::Satellite => "Satellite",
            Self::Rainfall => "Rainfall",
            Self::Forecast => "Forecast",
        }
    }

    pub fn picture(self) -> &'static str {
        match self {
            Self::Radar => RADAR,
            Self::Satellite => CLOUD,
            Self::Rainfall => DROP,
            Self::Forecast => AHEAD,
        }
    }

    pub fn show(self, s: &mut State) {
        s.close_menu();
        if Self::now(s) == self {
            return;
        }
        match self {
            Self::Radar => s.show_radar(),
            Self::Satellite => s.show_satellite(),
            Self::Rainfall => s.show_last_rainfall(),
            Self::Forecast => s.show_forecast(),
        }
    }

    /// Its own colour and that of what's on it. Forecasts are violet wherever they're named.
    pub fn colors(self, t: Theme, on: bool) -> (Color, Color) {
        match self {
            _ if !on => (t.tint(0.0), t.soft()),
            Self::Forecast => (t.forecast(), Color::srgb(0xffffff)),
            _ => (t.tint(0.14), t.ink()),
        }
    }
}

/// What of the view is on show, for the button that opens the choice of others.
pub fn shown_name(s: &State) -> String {
    match Showing::now(s) {
        Showing::Forecast => s.forecast.field().short_name().to_owned(),
        Showing::Rainfall => format!("{} hours", s.rainfall.shown.map_or(24, Period::hours)),
        Showing::Satellite => s.layers.clouds.name().to_owned(),
        Showing::Radar => s.shown_product().name().to_owned(),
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
    let choices = Showing::ALL.map(|view| {
        let (name, on) = (view.name(), Showing::now(s) == view);
        let (fill, ink) = view.colors(t, on);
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
            .on_press(move |s: &mut State| view.show(s))
            .child(small(view.picture(), 17.0, ink))
            .child(text(name).font(STRONG).color(ink))
    });
    glass(t, row().key("showing").role("radiogroup").label("What the map shows").w(VIEWS_W).h(34.0).px(3.0).items_center().children(choices)).radius(17.0)
}

/// How the radar is doing, and in short what's wrong if something is.
fn site_status(s: &State) -> (Color, Option<&'static str>) {
    let t = s.theme;
    match (s.shown_link(), s.age()) {
        (Link::Connecting, None) => (Color::srgb(0x7c8698), Some("Connecting")),
        (Link::Connecting, _) => (t.amber(), Some("Reconnecting")),
        (Link::Offline, _) => (t.amber(), Some(if s.is_online() { "No signal" } else { "Offline" })),
        (Link::Live, Some(_)) if s.is_live() => (t.live(), None),
        (Link::Live, Some(_)) => (t.amber(), Some("Late")),
        (Link::Live, None) => (t.amber(), Some("No echoes yet")),
    }
}

/// The radar's name, and if something's wrong, what that is and when the last scan was. Otherwise the bar at the bottom says how old
/// the scan is, beside the time. A press opens the search for another.
fn site_button(s: &State) -> El {
    let t = s.theme;
    let (color, trouble) = site_status(s);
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
