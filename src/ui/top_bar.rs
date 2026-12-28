//! The bar along the top: what the map shows, the radar it's from, the menus, and the warnings.

use super::*;

const GAP: f32 = 8.0;

/// The room the views' names take.
fn showing_w(s: &State) -> f32 {
    if is_narrow(s) { 264.0 } else { 288.0 }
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
        .child(showing(s))
        .children(names_radar(s).then(|| site_button(s)))
        .child(spacer())
        .child(menus::buttons(s))
        .children(warnings::button(s))
}

/// Where the radar's button is, for the search that opens under it.
pub fn site_at(s: &State, cx: &Cx<State>) -> f32 {
    lead(cx) + showing_w(s) + GAP
}

/// The radar's name is of use in its own view, and over rainfall seen from there. A forecast and the clouds aren't any radar's.
pub fn names_radar(s: &State) -> bool {
    s.layers.radar && !s.forecast.on
}

/// The four things the map can show, one at a time.
fn showing(s: &State) -> El {
    let t = s.theme;
    let raining = s.rainfall.shown.is_some();
    let choice = |name: &'static str, on: bool, chosen: Color, words: Color, show: fn(&mut State)| {
        row()
            .key(name)
            .role("radio")
            .label(name)
            .checked(on)
            .h(28.0)
            .px(if is_narrow(s) { 8.0 } else { 11.0 })
            .grow(1.0)
            .items_center()
            .justify_center()
            .radius(14.0)
            .fill(if on { chosen } else { t.tint(0.0) })
            .hover(t.tint(if on { 0.0 } else { 0.05 }))
            .focusable(true)
            .on_press(move |s: &mut State| {
                s.close_menu();
                if !on {
                    show(s);
                }
            })
            .child(text(name).font(STRONG).color(if on { words } else { t.soft() }))
    };
    let words = row()
        .key("showing")
        .role("radiogroup")
        .label("What the map shows")
        .w(showing_w(s))
        .h(34.0)
        .px(3.0)
        .items_center()
        .child(choice("Radar", !s.is_radar_hidden(), t.tint(0.13), t.ink(), State::show_radar))
        .child(choice("Satellite", s.is_satellite_view(), t.tint(0.13), t.ink(), State::show_satellite))
        .child(choice("Rainfall", raining, t.tint(0.13), t.ink(), State::show_last_rainfall))
        .child(choice("Forecast", s.forecast.on, t.forecast(), Color::srgb(0xffffff), State::show_forecast));
    glass(t, words).radius(17.0)
}

/// How the radar is doing. Trouble comes with `last`, when the last scan was.
fn site_status(s: &State, last: &str) -> (Color, String) {
    let (t, narrow) = (s.theme, is_narrow(s));
    match (s.shown_link(), s.age()) {
        (Link::Connecting, None) => (Color::srgb(0x7c8698), "Connecting".to_owned()),
        (Link::Connecting, _) => (t.amber(), format!("{}{last}", if narrow { "Retrying" } else { "Reconnecting" })),
        (Link::Offline, _) => (t.amber(), format!("{}{last}", if s.is_online() { "No signal" } else { "Offline" })),
        (Link::Live, Some(age)) if s.is_live() => (t.live(), ago(age)),
        (Link::Live, age) => (t.amber(), age.map_or_else(|| if narrow { "No echoes" } else { "No echoes yet" }.to_owned(), ago)),
    }
}

/// The radar's name and how it's doing. A press opens the search for another.
fn site_button(s: &State) -> El {
    let t = s.theme;
    // A narrow window has the scan's age by the timeline instead, and only room here for short words when there's trouble.
    let narrow = is_narrow(s);
    let last = s.newest_ms().filter(|_| !narrow).map(|ms| format!(" \u{b7} last scan {}", clock(ms))).unwrap_or_default();
    let (color, status) = site_status(s, &last);
    let (name, detail) = if s.national { ("United States", "All radars") } else { (s.site.name, s.site.id) };
    let mut button = row()
        .key("site")
        .role("button")
        .label(format!("{name}, {status}. Change radar"))
        .h(34.0)
        .px(13.0)
        .gap(9.0)
        .items_center()
        .child(dot(7.0, color))
        .child(text(name).font(TITLE).color(t.ink()).shrink().min_w(48.0).truncate());
    if !narrow {
        // When the last scan was matters more than the radar's code, and there may not be room for both.
        let code = (s.shown_link() == Link::Live || last.is_empty()).then(|| text(detail).font(SMALL).color(t.soft()));
        button = button.children(code).child(el().w(1.0).h(13.0).fill(t.tint(0.12)));
    }
    if !narrow || s.shown_link() != Link::Live || !s.is_live() {
        button = button.child(text(status).font(SMALL).color(t.soft()).shrink().min_w(56.0).truncate());
    }
    let button = button
        .child(chevron(t))
        .hover(t.tint(0.05))
        .press(t.tint(0.09))
        .focusable(true)
        .on_press(|s: &mut State, tx: &mut Tx| if s.picker.is_some() { s.picker = None } else { s.open_picker(tx) });
    // In a narrow window this gives way, so that the warnings never have to.
    glass(t, button).radius(17.0).shrink().min_w(0.0)
}
