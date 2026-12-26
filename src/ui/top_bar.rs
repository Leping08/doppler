//! The bar along the top: the radar's name, a row of round buttons, and the warnings.

use super::*;

pub fn view(s: &State, cx: &mut Cx<State>) -> El {
    row()
        .key("top")
        .absolute(0.0, 0.0)
        .w_full()
        .h(52.0)
        .pl(lead(cx))
        .pr(MARGIN)
        .items_center()
        .window_drag()
        .gap(8.0)
        .child(if s.forecast.on { forecast::back_button(s) } else { site_button(s) }.on_layout(|s: &mut State, [x, ..]| s.lead = x))
        .child(locate_button(s))
        .child(national_button(s))
        .child(measure_button(s))
        // It reads the radar.
        .children((!s.forecast.on).then(|| rotation_button(s)))
        .child(places::button(s))
        .child(layers::button(s))
        .child(theme_button(s))
        .child(spacer())
        .child(warnings::button(s))
}

fn site_button(s: &State) -> El {
    let t = s.theme;
    let last = s.newest_ms().map(|ms| format!(" \u{b7} last scan {}", clock(ms)));
    let (color, status) = match (s.shown_link(), s.age()) {
        (Link::Connecting, None) => (Color::srgb(0x7c8698), "Connecting".to_owned()),
        (Link::Connecting, _) => (t.amber(), format!("Reconnecting{}", last.unwrap_or_default())),
        (Link::Offline, _) => (t.amber(), format!("{}{}", if s.online() { "No signal" } else { "Offline" }, last.unwrap_or_default())),
        (Link::Live, Some(age)) if s.is_live() => (t.live(), ago(age)),
        (Link::Live, age) => (t.amber(), age.map_or_else(|| "No echoes yet".to_owned(), ago)),
    };
    let (name, detail) = if s.national { ("United States", "All radars") } else { (s.site.name, s.site.id) };
    let button = row()
        .key("site")
        .role("button")
        .label(format!("{name}, {status}. Change radar"))
        .h(34.0)
        .px(13.0)
        .gap(9.0)
        .items_center()
        .child(dot(7.0, color))
        .child(text(name).font(TITLE).color(t.ink()).shrink().min_w(48.0).truncate())
        .child(text(detail).font(SMALL).color(t.soft()))
        .child(el().w(1.0).h(13.0).fill(t.tint(0.12)))
        .child(text(status).font(SMALL).color(t.soft()).shrink().min_w(56.0).truncate())
        .child(chevron(t))
        .hover(t.tint(0.05))
        .press(t.tint(0.09))
        .focusable(true)
        .on_press(|s: &mut State, tx: &mut Tx| if s.picker.is_some() { s.picker = None } else { s.open_picker(tx) });
    // In a narrow window this gives way, so that the warnings never have to.
    glass(t, button).radius(17.0).shrink().min_w(0.0)
}

fn locate_button(s: &State) -> El {
    let t = s.theme;
    let color = if s.location.at.is_some() { t.accent() } else { t.ink() };
    let arrow = Shape::new().fill(vec![[12.7, 1.3], [8.1, 12.9], [6.5, 7.5], [1.1, 5.9]], if s.location.asking { t.soft() } else { color });
    round_button(t, "locate", if s.location.asking { "Finding your location" } else { "Go to my location" }, arrow, |s, _| s.locate())
}

/// A globe: out to the whole country, and back.
fn national_button(s: &State) -> El {
    let globe = "M7 1A6 6 0 1 1 7 13A6 6 0 1 1 7 1ZM7 1A2.7 6 0 1 1 7 13A2.7 6 0 1 1 7 1ZM1 7H13";
    let name = match (s.national, s.forecast.on) {
        (true, true) => "Zoom back in",
        (true, false) => "Back to the radar",
        (false, _) => "Show the whole country",
    };
    round_button(s.theme, "national", name, icon(s.theme, globe, s.national), |s, _| s.toggle_national())
}

/// Two points and the line between them.
fn measure_button(s: &State) -> El {
    let on = s.measure.is_some();
    let points = "M2.9 9.3A1.8 1.8 0 1 1 2.9 12.9A1.8 1.8 0 1 1 2.9 9.3ZM11.1 1.1A1.8 1.8 0 1 1 11.1 4.7A1.8 1.8 0 1 1 11.1 1.1ZM4.6 9.4L9.4 4.6";
    round_button(s.theme, "measure", if on { "Stop measuring" } else { "Measure a distance" }, icon(s.theme, points, on), |s, _| s.toggle_measure())
}

/// A spiral.
fn rotation_button(s: &State) -> El {
    let on = s.metering().is_some();
    let spiral = "M7 7A1.3 1.3 0 0 1 9.6 7A2.6 2.6 0 0 1 4.4 7A3.9 3.9 0 0 1 12.2 7A5.2 5.2 0 0 1 1.8 7";
    round_button(s.theme, "rotation-meter", if on { "Stop measuring rotation" } else { "Measure rotation" }, icon(s.theme, spiral, on), |s, _| s.toggle_rotation())
}

/// A sun, a picture or a moon: the map a press changes to.
fn theme_button(s: &State) -> El {
    let (name, path) = match s.theme {
        Theme::Dark => ("Use the white map", "M7 4.4A2.6 2.6 0 1 1 7 9.6A2.6 2.6 0 1 1 7 4.4ZM7 0.8V1.9M7 12.1V13.2M0.8 7H1.9M12.1 7H13.2M2.6 2.6L3.4 3.4M10.6 10.6L11.4 11.4M2.6 11.4L3.4 10.6M10.6 3.4L11.4 2.6"),
        Theme::Light => ("Use the satellite map", "M2.6 1.6H11.4A1.4 1.4 0 0 1 12.8 3V11A1.4 1.4 0 0 1 11.4 12.4H2.6A1.4 1.4 0 0 1 1.2 11V3A1.4 1.4 0 0 1 2.6 1.6ZM1.4 10.4L4.6 6.6L7.2 9.6L9 7.8L12.6 11M9.4 4.6V4.7"),
        Theme::Satellite => ("Use the dark map", "M12.2 8.6A5.6 5.6 0 1 1 5.4 1.8A4.4 4.4 0 0 0 12.2 8.6Z"),
    };
    round_button(s.theme, "theme", name, icon(s.theme, path, false), |s, _| s.next_map())
}
