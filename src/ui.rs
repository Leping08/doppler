//! The interface over the map: the radar's name, the warnings, and one bar of controls.

mod layers;
mod places;

pub use places::place_at;

use rune::tok::TextStyle;
use rune::{Anim, Color, Cursor, Cx, El, LineCap, ScrollSpec, Shape, Transition, Tx, canvas, col, effect, el, row, spacer, text, text_input};

use crate::alerts::{Kind, Warning};
use crate::geo::{self, PLACES, RANGE_M, Site};
use crate::palette::{Moment, Product};
use crate::places::Place;
use crate::rotation::{self, NEAREST_M, REACH_M, Reading};
use crate::theme::Theme;
use crate::track::{self, arrival_text};
use crate::{History, Link, Motion, State, gpu, panel};

const TITLE: TextStyle = TextStyle::new(13.5, 600.0);
const BODY: TextStyle = TextStyle::new(13.0, 450.0);
const STRONG: TextStyle = TextStyle::new(13.0, 550.0);
const SMALL: TextStyle = TextStyle::new(11.5, 450.0).features("\"tnum\"");
const NAMES: TextStyle = TextStyle::new(11.5, 600.0);
const CONTROL: TextStyle = TextStyle::new(11.0, 550.0);
const CLOCK: TextStyle = TextStyle::new(12.0, 550.0).features("\"tnum\"");
const VALUE: TextStyle = TextStyle::new(13.5, 600.0).features("\"tnum\"");
const TICK: TextStyle = TextStyle::new(10.0, 500.0).features("\"tnum\"");

const MARGIN: f32 = 14.0;
pub const PANEL_W: f32 = 320.0;
const DOCK_W: f32 = 806.0;
const DOCK_H: f32 = 76.0;
const DOCK_PAD: f32 = 8.0;
const LEGEND_W: f32 = 190.0;
/// About where the top bar's buttons are, as left, top, right and bottom.
const TOP_BAR: [f32; 4] = [0.0, 0.0, 644.0, 44.0];

fn rgb([r, g, b]: [u8; 3]) -> Color {
    Color::srgb((r as u32) << 16 | (g as u32) << 8 | b as u32)
}

/// The surface every control sits on.
fn glass(t: Theme, content: El) -> El {
    content.fill(t.surface().alpha(0.78)).backdrop_blur(22.0).border(1.0, t.tint(0.08)).radius(13.0).shadow(8.0, 28.0, t.shadow())
}

/// Keeps drags, scrolls and hovers on a surface from reaching the map under it.
fn solid(surface: El) -> El {
    surface.on_drag(|_: &mut State, _, _| {}).on_pointer_move_local(|s: &mut State, _, _| (s.pointer, s.hovered_site) = (None, None))
}

fn dot(size: f32, color: Color) -> El {
    el().size(size, size).radius(size / 2.0).fill(color)
}

pub fn view(s: &State, cx: &mut Cx<State>) -> El {
    let t = s.theme;
    let mut root = el().w_full().h_full().fill(t.water()).child(ground(s));
    // Coming back from System Settings, say.
    root = root.on_window_focus(|s: &mut State, focused, _: &mut Tx| if focused { s.check_alerts() });
    root = root.child(top_bar(s, cx)).child(dock(s));
    if s.list_open {
        root = root.child(warning_panel(s));
    }
    if s.layers_open {
        root = root.child(layers::panel(s, cx));
    }
    if s.places_open {
        root = root.child(places::panel(s, cx));
    }
    if let Some(notice) = s.notice() {
        root = root.child(notice_pill(t, notice));
    }
    if s.picker.is_some() {
        root = root.child(picker(s, cx));
    }
    root
}

// ---- the map

/// The map and everything placed by its camera. `s.size` is this element's, not the window's.
fn ground(s: &State) -> El {
    el().key("ground").w_full().h_full().child(map(s)).child(labels(s)).child(measure_pill(s)).child(rotation_card(s))
}

fn map(s: &State) -> El {
    let over_place = s.pointer.is_some_and(|at| place_at(s, at).is_some());
    let cursor = match (s.measuring_cursor(), s.hovered_site) {
        _ if s.is_picking() => Cursor::Crosshair,
        (Some(cursor), _) => cursor,
        (None, None) if over_place => Cursor::Pointer,
        (None, Some(_)) => Cursor::Pointer,
        (None, None) => Cursor::Default,
    };
    effect(gpu::MAP)
        .key("map")
        .label("Radar map")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .cursor(cursor)
        .on_layout(State::on_resize)
        .on_drag(State::on_drag)
        .on_wheel(State::on_wheel)
        .on_magnify(State::on_magnify)
        .on_pointer_move_local(State::on_pointer)
        .on_hover_change(|s: &mut State, inside, _: &mut Tx| {
            if !inside {
                (s.pointer, s.hovered_site) = (None, None);
            }
        })
}

/// City names, largest first, each placed only where it clears the ones before it.
fn labels(s: &State) -> El {
    let t = s.theme;
    const MOST: usize = 42;
    let mut layer = el().key("labels").absolute(0.0, 0.0).w_full().h_full().inert();
    let mut taken: Vec<[f32; 4]> = Vec::with_capacity(MOST);
    let label = |at: [f32; 2], size: f32, name: &str, color: Color, key: String| {
        text(name.to_owned())
            .key(key)
            .font(TextStyle::new(size, 550.0).tracking(0.1))
            .color(color)
            .text_stroke(1.6, t.name_halo())
            .absolute(at[0].round(), at[1].round())
            .frame_motion(Anim::INSTANT)
            .transition(Transition::none())
    };
    if let Some(site) = s.hovered_site {
        let [x, y] = s.camera.project(site.at, s.size);
        let name = format!("{}  {}", site.id, site.name);
        taken.push([x, y - 10.0, x + 20.0 + name.len() as f32 * 7.0, y + 10.0]);
        layer = layer.child(label([x + 11.0, y - 8.5], 12.5, &name, t.ink(), "hovered-site".into()));
    }
    // Names keep out from behind the top bar, where only pieces of them would show.
    taken.push(TOP_BAR);
    // Names keep off the ends of a measurement.
    let ends = s.measured().into_iter().flat_map(|(from, to)| [from, to]);
    for end in ends.chain(s.couplet().into_iter().flatten()) {
        let [x, y] = s.camera.project(end, s.size);
        taken.push([x - 9.0, y - 9.0, x + 9.0, y + 9.0]);
    }
    // Times along the selected storm's path hold their place before any town.
    for (time, [x, y]) in path_times(s) {
        let color = if time < jiff::Timestamp::now() { t.soft() } else { t.ink() };
        let clock = time.to_zoned(jiff::tz::TimeZone::system()).strftime("%-I:%M").to_string();
        taken.push([x - 18.0, y - 9.0, x + 18.0, y + 9.0]);
        layer = layer.child(label([x - clock.len() as f32 * 3.3, y - 8.5], 12.5, &clock, color, format!("path-{}", time.as_second())));
    }
    layer = layer.child(places::pins(s, &mut taken));
    // Smaller towns earn a name as the map gets closer.
    let least = (2.6e6 / ((s.camera.zoom - 12.6) * 1.9).exp2()) as u32;
    for (i, place) in PLACES.iter().enumerate().take_while(|(_, p)| p.population >= least) {
        let [x, y] = s.camera.project(place.at, s.size);
        if x < -80.0 || y < -20.0 || x > s.size[0] + 80.0 || y > s.size[1] + 20.0 {
            continue;
        }
        let size = match place.population {
            1_000_000.. => 13.0,
            200_000.. => 12.0,
            _ => 11.0,
        };
        let half = place.name.chars().count() as f32 * size * 0.29;
        let rect = [x - half - 16.0, y - size - 5.0, x + half + 16.0, y + size + 5.0];
        if taken.iter().any(|t| overlap(rect, *t)) {
            continue;
        }
        taken.push(rect);
        let color = if place.population >= 200_000 { t.ink().alpha(0.94) } else { t.ink().alpha(0.76) };
        layer = layer.child(label([x - half, y - size * 0.68], size, place.name, color, format!("place-{i}")));
        if taken.len() >= MOST {
            break;
        }
    }
    layer
}

/// Where to write the time beside each mark on the selected storm's path, as many as have room.
fn path_times(s: &State) -> Vec<(jiff::Timestamp, [f32; 2])> {
    const ROOM: f32 = 40.0;
    const BESIDE: f64 = 26.0;
    let Some((w, track)) = s.selected_warning().and_then(|w| Some((w, w.track.as_ref()?))) else { return Vec::new() };
    let [dx, dy] = track.direction();
    // A line of storms runs through its mark, so its time goes ahead of that.
    let ahead = if track.points.len() > 1 { 14.0 } else { 0.0 };
    let mut out: Vec<(jiff::Timestamp, [f32; 2])> = Vec::new();
    for time in track.marks(w.expires, s.camera.scale()) {
        let [x, y] = s.camera.project(track::middle(&track.at(time)), s.size);
        let at = [x + (dx * ahead - dy * BESIDE) as f32, y + (dy * ahead + dx * BESIDE) as f32];
        if out.last().is_none_or(|(_, last)| (last[0] - at[0]).hypot(last[1] - at[1]) > ROOM) {
            out.push((time, at));
        }
    }
    out
}

fn overlap(a: [f32; 4], b: [f32; 4]) -> bool {
    a[0] < b[2] && a[2] > b[0] && a[1] < b[3] && a[3] > b[1]
}

/// How far apart the measured points are, beside the second one and clear of the line.
fn measure_pill(s: &State) -> El {
    const W: f32 = 220.0;
    const H: f32 = 44.0;
    const CLEAR: f32 = 14.0;
    let (t, layer) = (s.theme, el().key("measured").inert());
    let Some((from, to)) = s.measured() else { return layer };
    let ([_, from_y], [x, y]) = (s.camera.project(from, s.size), s.camera.project(to, s.size));
    let (metres, bearing) = geo::distance_bearing(from, to);
    if metres < 1.0 || !(0.0..s.size[0]).contains(&x) || !(0.0..s.size[1]).contains(&y) {
        return layer;
    }
    let mut detail = format!("{} {:.0}\u{b0}", geo::compass(bearing), bearing.round() % 360.0);
    if let Some(up) = beam_m(s, to) {
        detail += &format!(" \u{b7} Beam {}", s.units.height(up));
    }
    let top = if y >= from_y { y + CLEAR } else { y - CLEAR - H };
    let top = top.clamp(56.0, (s.size[1] - DOCK_H - 2.0 * MARGIN - H).max(56.0));
    let left = (x - W / 2.0).clamp(0.0, (s.size[0] - W).max(0.0));
    let words = col()
        .role("status")
        .h(H)
        .px(12.0)
        .items_center()
        .justify_center()
        .child(text(s.units.distance(metres)).font(VALUE).color(t.ink()))
        .child(text(detail).font(SMALL).color(t.soft()));
    let place = row().w(W).justify_center().child(glass(t, words).radius(12.0));
    layer.absolute(left.round(), top.round()).frame_motion(Anim::INSTANT).child(place)
}

/// What the rotation meter found, clear of its marks.
fn rotation_card(s: &State) -> El {
    const W: f32 = 250.0;
    const CLEAR: f32 = 20.0;
    const LINE_H: f32 = 17.0;
    let (t, layer) = (s.theme, el().key("rotation").inert());
    let Some((at, report)) = s.rotation_report() else { return layer };
    let [x, y] = s.camera.project(at, s.size);
    if !(0.0..s.size[0]).contains(&x) || !(0.0..s.size[1]).contains(&y) {
        return layer;
    }
    let (title, lines) = rotation_words(s, &report);
    let h = 41.0 + lines.len() as f32 * LINE_H;
    let marks = s.couplet().map_or([y, y], |ends| ends.map(|end| s.camera.project(end, s.size)[1]));
    let (above, below) = (marks[0].min(marks[1]) - CLEAR - h, marks[0].max(marks[1]) + CLEAR);
    let lowest = (s.size[1] - DOCK_H - 2.0 * MARGIN - h).max(56.0);
    let top = if below <= lowest || above < 56.0 { below.min(lowest) } else { above };
    let left = (x - W / 2.0).clamp(0.0, (s.size[0] - W).max(0.0));
    let mut words = col().role("status").h(h).px(14.0).items_center().justify_center();
    words = words.child(text(title).font(VALUE).color(t.ink()));
    for (line, strong) in lines {
        let (font, color) = if strong { (TextStyle { weight: 600.0, ..SMALL }, t.ink()) } else { (SMALL, t.soft()) };
        words = words.child(text(line).font(font).color(color).h(LINE_H));
    }
    let place = row().w(W).justify_center().child(glass(t, words).radius(12.0));
    layer.absolute(left.round(), top.round()).frame_motion(Anim::INSTANT).child(place)
}

/// The card's title, then its lines and whether each stands out.
fn rotation_words(s: &State, report: &rotation::Report) -> (String, Vec<(String, bool)>) {
    let none = |title: &str, why: String| (title.to_owned(), vec![(why, false)]);
    let c = match report.reading {
        Reading::Couplet(couplet) => couplet,
        Reading::Nothing => return none("No clear rotation here", format!("Nothing stands out within {}", s.units.distance(REACH_M))),
        Reading::TooFewEchoes => return none("No clear rotation here", "Too little echo to tell".to_owned()),
        Reading::TooClose => return none("Too close to the radar to tell", format!("Part of this area is within {} of it", s.units.distance(NEAREST_M))),
        Reading::Unfinished => return none("No full scan here yet", "Rotation can\u{2019}t be measured".to_owned()),
    };
    let sense = if c.cyclonic { "Cyclonic" } else { "Anticyclonic" };
    let up = s.sweep_height_m(c.middle().ground_m).map(|m| s.units.height(m));
    let mut lines = vec![(format!("{sense} \u{b7} Peaks {} apart", apart(s, c.apart_m, c.row_m)), false)];
    lines.extend(up.map(|up| (format!("Beam {up} above the radar"), false)));
    let correlation = report.correlation.map(|cc| format!(" \u{b7} Correlation {}", Product::Correlation.format(cc)));
    lines.push((format!("Scanned {}{}", clock(c.ms), correlation.unwrap_or_default()), false));
    if report.low_correlation {
        lines.push(("Low correlation here".to_owned(), true));
    }
    if c.unfolded {
        lines.push(("Less certain: velocities were dealiased".to_owned(), false));
    }
    lines.push(("An estimate from radar".to_owned(), false));
    (format!("Rotational velocity {}", Product::Velocity.format(c.speed * Product::Velocity.per_unit())), lines)
}

/// A distance between gates, no finer than the rows are wide.
fn apart(s: &State, metres: f64, row_m: f64) -> String {
    const HALF_MILE: f64 = 804.672;
    if row_m < HALF_MILE / 2.0 {
        return s.units.distance(metres);
    }
    let halves = (metres / HALF_MILE).round().max(1.0);
    format!("about {} mi", halves / 2.0)
}

// ---- the top bar

/// Where the bar's content starts, clear of the window's own buttons.
fn lead(cx: &Cx<State>) -> f32 {
    cx.titlebar_inset().max(0.0) + MARGIN
}

fn top_bar(s: &State, cx: &mut Cx<State>) -> El {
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
        .child(site_button(s))
        .child(locate_button(s))
        .child(national_button(s))
        .child(measure_button(s))
        .child(rotation_button(s))
        .child(places::button(s))
        .child(layers::button(s))
        .child(theme_button(s))
        .child(spacer())
        .child(warning_button(s))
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
        .child(text(name).font(TITLE).color(t.ink()))
        .child(text(detail).font(SMALL).color(t.soft()))
        .child(el().w(1.0).h(13.0).fill(t.tint(0.12)))
        .child(text(status).font(SMALL).color(t.soft()))
        .child(chevron(t))
        .hover(t.tint(0.05))
        .press(t.tint(0.09))
        .focusable(true)
        .on_press(|s: &mut State, tx: &mut Tx| if s.picker.is_some() { s.picker = None } else { s.open_picker(tx) });
    glass(t, button).radius(17.0)
}

fn locate_button(s: &State) -> El {
    let t = s.theme;
    let color = if s.here.is_some() { t.accent() } else { t.ink() };
    let arrow = Shape::new().fill(vec![[12.7, 1.3], [8.1, 12.9], [6.5, 7.5], [1.1, 5.9]], if s.locating { t.soft() } else { color });
    round_button(t, "locate", if s.locating { "Finding your location" } else { "Go to my location" }, arrow, |s, _| s.locate())
}

/// A globe: out to the whole country, and back.
fn national_button(s: &State) -> El {
    let globe = "M7 1A6 6 0 1 1 7 13A6 6 0 1 1 7 1ZM7 1A2.7 6 0 1 1 7 13A2.7 6 0 1 1 7 1ZM1 7H13";
    let name = if s.national { "Back to the radar" } else { "Show the whole country" };
    round_button(s.theme, "national", name, icon(s.theme, globe, s.national), |s, _| s.toggle_national())
}

/// Two points and the line between them.
fn measure_button(s: &State) -> El {
    let on = s.measure.is_some();
    let points = "M2.9 9.3A1.8 1.8 0 1 1 2.9 12.9A1.8 1.8 0 1 1 2.9 9.3ZM11.1 1.1A1.8 1.8 0 1 1 11.1 4.7A1.8 1.8 0 1 1 11.1 1.1ZM4.6 9.4L9.4 4.6";
    round_button(s.theme, "measure", if on { "Stop measuring" } else { "Measure a distance" }, icon(s.theme, points, on), |s, _| s.toggle_measure())
}

/// Two arrows chasing each other round.
fn rotation_button(s: &State) -> El {
    let on = s.metering().is_some();
    let arrows = "M2 6.2A5.1 5.1 0 0 1 11.4 4.4M11.8 1.6V4.6H8.8M12 7.8A5.1 5.1 0 0 1 2.6 9.6M2.2 12.4V9.4H5.2";
    round_button(s.theme, "rotation-meter", if on { "Stop measuring rotation" } else { "Measure rotation" }, icon(s.theme, arrows, on), |s, _| s.toggle_rotation())
}

/// A sun or a moon: the look a press changes to.
fn theme_button(s: &State) -> El {
    let (name, path) = match s.theme {
        Theme::Dark => ("Use the light map", "M7 4.4A2.6 2.6 0 1 1 7 9.6A2.6 2.6 0 1 1 7 4.4ZM7 0.8V1.9M7 12.1V13.2M0.8 7H1.9M12.1 7H13.2M2.6 2.6L3.4 3.4M10.6 10.6L11.4 11.4M2.6 11.4L3.4 10.6M10.6 3.4L11.4 2.6"),
        Theme::Light => ("Use the dark map", "M12.2 8.6A5.6 5.6 0 1 1 5.4 1.8A4.4 4.4 0 0 0 12.2 8.6Z"),
    };
    round_button(s.theme, "theme", name, icon(s.theme, path, false), State::toggle_theme)
}

fn icon(t: Theme, path: &str, on: bool) -> Shape {
    Shape::new().stroke_svg(path, 1.2, LineCap::Round, if on { t.accent() } else { t.ink() })
}

fn round_button(t: Theme, key: &'static str, name: &'static str, icon: Shape, press: fn(&mut State, &mut Tx)) -> El {
    let button = row()
        .key(key)
        .role("button")
        .label(name)
        .help(name)
        .size(34.0, 34.0)
        .items_center()
        .justify_center()
        .hover(t.tint(0.05))
        .press(t.tint(0.09))
        .focusable(true)
        .on_press(move |s: &mut State, tx: &mut Tx| press(s, tx))
        .child(canvas(icon).size(14.0, 14.0));
    glass(t, button).radius(17.0)
}

fn notice_pill(t: Theme, notice: &'static str) -> El {
    let pill = glass(t, row().role("status").px(15.0).h(34.0).items_center().child(text(notice).font(BODY).color(t.ink()))).radius(17.0);
    row().key("notice").absolute(0.0, 58.0).w_full().justify_center().inert().child(pill)
}

fn chevron(t: Theme) -> El {
    canvas(Shape::new().stroke(vec![[1.5, 3.0], [4.5, 6.0], [7.5, 3.0]], 1.4, t.soft())).size(9.0, 9.0)
}

fn chevron_up(t: Theme) -> El {
    canvas(Shape::new().stroke(vec![[1.5, 6.0], [4.5, 3.0], [7.5, 6.0]], 1.4, t.soft())).size(9.0, 9.0)
}

/// A time of day, with the day unless it's today.
fn clock(ms: i64) -> String {
    let time = jiff::Timestamp::from_millisecond(ms).unwrap_or_default().to_zoned(jiff::tz::TimeZone::system());
    let today = time.date() == jiff::Zoned::now().date();
    time.strftime(if today { "%-I:%M %p" } else { "%a %-I:%M %p" }).to_string()
}

fn ago(seconds: i64) -> String {
    match seconds {
        ..60 => format!("{seconds}s ago"),
        60..5400 => format!("{} min ago", seconds / 60),
        _ => format!("{} hr ago", (seconds + 1800) / 3600),
    }
}

fn warning_button(s: &State) -> El {
    let t = s.theme;
    let mut button = row()
        .key("warnings")
        .role("button")
        .h(34.0)
        .px(13.0)
        .gap(9.0)
        .items_center()
        .hover(t.tint(0.05))
        .press(t.tint(0.09))
        .focusable(true)
        .on_press(|s: &mut State| s.list_open = !s.list_open);
    let fetched = s.warnings_ms.is_some();
    let doubtful = s.warnings_link == Link::Offline || s.warnings_link == Link::Connecting && fetched || s.warnings_incomplete;
    let (counts, words) = panel::button(s.warnings_link, fetched, s.warnings_incomplete, &s.warnings);
    for (kind, count) in counts {
        button = button.child(row().gap(5.0).items_center().child(mark(kind)).child(text(count.to_string()).font(STRONG).color(t.ink())));
    }
    if !words.is_empty() {
        button = button.child(text(words).font(BODY).color(if doubtful { t.amber() } else { t.soft() }));
    }
    glass(t, button.label(panel::button_spoken(s.warnings_link, fetched, s.warnings_incomplete, &s.warnings))).radius(17.0)
}

/// A dot for a warning, and a ring for a watch.
fn mark(kind: Kind) -> El {
    let color = rgb(kind.color());
    if kind.is_watch() { el().size(8.0, 8.0).radius(4.0).border(2.0, color) } else { dot(7.0, color) }
}

// ---- warnings

fn warning_panel(s: &State) -> El {
    let t = s.theme;
    let mut list = col().key("list").w_full().shrink().min_h(0.0).padding(6.0).gap(1.0).scroll(ScrollSpec::default());
    // Never let a lost connection read as an all-clear.
    let since = s.warnings_ms.map(|ms| match s.warnings.is_empty() {
        true => format!(" Last checked at {}. There may be new alerts since.", clock(ms)),
        false => format!(" These are from {} and may be out of date.", clock(ms)),
    });
    let note = match (s.warnings_link, since) {
        (Link::Connecting, None) => Some(("Loading warnings and watches".to_owned(), t.soft())),
        (Link::Connecting, Some(since)) => Some((format!("Checking for new alerts.{since}"), t.amber())),
        (Link::Offline, since) => {
            Some((format!("Can\u{2019}t reach the National Weather Service. Trying again.{}", since.unwrap_or_default()), t.amber()))
        }
        (Link::Live, _) if s.warnings_incomplete => {
            Some(("Doppler couldn\u{2019}t read some of the alerts in force, so this list is incomplete. Check weather.gov.".to_owned(), t.amber()))
        }
        (Link::Live, _) => panel::none_note(&s.warnings).map(|note| (note.to_owned(), t.soft())),
    };
    let say = |note: String, color: Color| text(note).font(BODY).color(color).wrap().w_full().padding(11.0);
    if let Some((note, color)) = note {
        list = list.child(say(note, color));
    }
    let watched = s.watched();
    let parts = panel::sections(&s.warnings, &watched);
    let is_open = |w: &Warning| Some(&w.key) == s.selected.as_ref();
    let unchecked = panel::unchecked_note(&s.warnings, &watched);
    let personal = !parts.yours.is_empty() || unchecked.is_some();
    if personal {
        list = list.child(heading(t, "Your places"));
    }
    for (warning, places) in &parts.yours {
        list = list.child(warning_row(s, warning, Some(places.as_str()), is_open(warning)));
    }
    if let Some(note) = unchecked {
        list = list.child(say(note, t.amber()));
    }
    if personal && !parts.warnings.is_empty() {
        list = list.child(heading(t, "Other warnings"));
    }
    for warning in &parts.warnings {
        list = list.child(warning_row(s, warning, None, is_open(warning)));
    }
    if !parts.watches.is_empty() {
        let open = s.elsewhere_open || parts.watches.iter().any(|w| is_open(w));
        list = list.child(watches_toggle(t, panel::watches_heading(&parts.watches, &watched), open));
        for warning in parts.watches.iter().filter(|_| open) {
            list = list.child(warning_row(s, warning, None, is_open(warning)));
        }
    }
    let panel = solid(glass(t, col().child(list))).key("warning-panel").w(PANEL_W).max_h(s.size[1] - 52.0 - DOCK_H - 2.0 * MARGIN).clip_rounded(13.0);
    el().key("warning-place").absolute((s.size[0] - PANEL_W - MARGIN).max(0.0), 52.0).frame_motion(Anim::INSTANT).child(panel)
}

/// When the storm comes near each of the user's places.
fn arrivals(s: &State, w: &Warning) -> Option<El> {
    let (now, zone) = (jiff::Timestamp::now(), jiff::tz::TimeZone::system());
    let lines: Vec<String> = s.watched().iter().filter_map(|place| arrival_text(w, place, now, &zone)).collect();
    let line = |line: String| text(line).font(STRONG).color(s.theme.ink()).wrap().w_full();
    (!lines.is_empty()).then(|| col().w_full().pt(8.0).gap(4.0).children(lines.into_iter().map(line)))
}

fn heading(t: Theme, name: &'static str) -> El {
    text(name).key(name).role("heading").font(CONTROL).color(t.soft()).px(10.0).pt(8.0).pb(3.0)
}

/// Shows or hides the watches that aren't at the user's places: on a stormy day there are dozens.
fn watches_toggle(t: Theme, name: String, open: bool) -> El {
    row()
        .key("watches")
        .role("button")
        .label(format!("{} {name}", if open { "Hide" } else { "Show" }))
        .w_full()
        .h(34.0)
        .px(10.0)
        .items_center()
        .radius(9.0)
        .hover(t.tint(0.05))
        .focusable(true)
        .on_press(move |s: &mut State| s.show_elsewhere(!open))
        .child(text(name).font(STRONG).color(t.soft()))
        .child(spacer())
        .child(if open { chevron_up(t) } else { chevron(t) })
}

/// `places` names those of the user's that it covers.
fn warning_row(s: &State, w: &Warning, places: Option<&str>, open: bool) -> El {
    let t = s.theme;
    let key = w.key.clone();
    let color = rgb(w.kind.color());
    let head = row()
        .w_full()
        .gap(8.0)
        .items_center()
        .child(text(w.title()).font(STRONG).color(t.ink()).grow(1.0).truncate())
        .child(text(remaining(w)).font(SMALL).color(t.soft()));
    let mut body = col().grow(1.0).shrink().min_w(0.0).gap(3.0).child(head);
    if let Some(places) = places {
        body = body.child(text(places.to_owned()).font(NAMES).color(t.ink()).w_full().truncate());
    }
    let areas = text(w.areas.clone()).font(SMALL).color(t.soft()).w_full();
    body = body.child(if open { areas.wrap() } else { areas.truncate() });
    if open {
        if !w.tags.is_empty() {
            let mut tags = row().pt(6.0).gap(5.0).flex_wrap();
            for tag in &w.tags {
                tags = tags.child(text(tag.clone()).font(SMALL).color(if t == Theme::Light { t.ink() } else { color }).px(7.0).py(2.5).radius(6.0).fill(color.alpha(if t == Theme::Light { 0.24 } else { 0.13 })));
            }
            body = body.child(tags);
        }
        if let Some(arrivals) = arrivals(s, w) {
            body = body.child(arrivals);
        }
        body = body
            .child(text(w.body.clone()).font(TextStyle::new(12.0, 420.0).lh(18.0)).color(t.prose()).wrap().w_full().pt(7.0))
            .child(text(w.office.clone()).font(SMALL).color(t.soft()).pt(6.0));
    }
    row()
        .key(format!("warning-{}", w.key))
        .role("button")
        .label(format!("{}{}, {}, {}", w.title(), places.map_or_else(String::new, |p| format!(" at {p}")), w.areas, remaining(w)))
        .w_full()
        .px(10.0)
        .py(9.0)
        .gap(10.0)
        .radius(9.0)
        .fill(t.tint(if open { 0.06 } else { 0.0 }))
        .hover(t.tint(0.05))
        .focusable(true)
        .on_press(move |s: &mut State| if s.selected.as_ref() == Some(&key) { s.selected = None } else { s.select(&key) })
        .child(el().w(3.0).radius(1.5).fill(color))
        .child(body)
}

fn remaining(w: &Warning) -> String {
    let minutes = (w.expires.as_second() - jiff::Timestamp::now().as_second()).div_euclid(60);
    match minutes {
        ..0 => "Expired".to_owned(),
        0 => "Expiring".to_owned(),
        1..60 => format!("{minutes} min left"),
        _ => {
            let local = w.expires.to_zoned(jiff::tz::TimeZone::system());
            let today = local.date() == jiff::Zoned::now().date();
            format!("Until {}", local.strftime(if today { "%-I:%M %p" } else { "%a %-I:%M %p" }))
        }
    }
}

// ---- the dock

fn dock(s: &State) -> El {
    let t = s.theme;
    let controls = row().w_full().h(34.0).items_center().child(products(s)).child(spacer()).child(legend(s)).child(spacer()).child(readout(s)).child(
        switch(t, "smooth", "Smooth", "Smooth radar bins", s.smooth, |s| s.smooth = !s.smooth),
    );
    let bar = col().key("dock").w(DOCK_W).h(DOCK_H).px(DOCK_PAD).pt(6.0).gap(3.0).child(timeline(s)).child(controls);
    row()
        .key("dock-place")
        .absolute(0.0, (s.size[1] - DOCK_H - MARGIN - 2.0).max(0.0))
        .frame_motion(Anim::INSTANT)
        .w_full()
        .justify_center()
        .child(solid(glass(t, bar).radius(14.0)).key("dock-surface").on_wheel(|_: &mut State, _, _| true))
}

fn switch(t: Theme, key: &'static str, name: &'static str, label: &'static str, on: bool, flip: fn(&mut State)) -> El {
    row()
        .key(key)
        .role("switch")
        .label(label)
        .checked(on)
        .h(24.0)
        .px(8.0)
        .items_center()
        .radius(7.0)
        .fill(t.tint(if on { 0.09 } else { 0.0 }))
        .hover(t.tint(0.04))
        .focusable(true)
        .on_press(move |s: &mut State| flip(s))
        .child(text(name).font(CONTROL).color(if on { t.ink() } else { t.soft() }))
}

/// Play, the past hour, the time on show, and one radar's tilt.
fn timeline(s: &State) -> El {
    let t = s.theme;
    const PLAY_W: f32 = 28.0;
    const TIME_W: f32 = 144.0;
    const TILT_W: f32 = 92.0;
    const UNFOLD_W: f32 = 58.0;
    const GAP: f32 = 10.0;
    let velocity = s.shown_product().moment() == Moment::Velocity;
    let extras = [(velocity, UNFOLD_W), (!s.national, TILT_W)].into_iter().filter(|e| e.0).map(|e| e.1 + GAP).sum::<f32>();
    let track = DOCK_W - 2.0 * DOCK_PAD - PLAY_W - TIME_W - 2.0 * GAP - extras;
    let mut bar = row()
        .key("timeline")
        .w_full()
        .h(28.0)
        .gap(GAP)
        .items_center()
        .child(play_button(s).w(PLAY_W))
        .child(scrubber(s, track))
        .child(shown_time(s).w(TIME_W));
    if velocity {
        bar = bar.child(switch(t, "unfold", "Dealias", "Correct velocities past the radar's limit", s.unfold, |s| s.unfold = !s.unfold).w(UNFOLD_W));
    }
    if s.national { bar } else { bar.child(tilt_stepper(s).w(TILT_W)) }
}

fn play_button(s: &State) -> El {
    let t = s.theme;
    let ready = s.times().len() > 1;
    let color = if ready { t.ink() } else { t.soft().alpha(0.5) };
    let icon = if s.is_playing() {
        Shape::new().rounded_rect([1.5, 1.0, 3.2, 10.0], 1.0, color).rounded_rect([7.3, 1.0, 3.2, 10.0], 1.0, color)
    } else {
        Shape::new().fill(vec![[2.0, 0.8], [11.0, 6.0], [2.0, 11.2]], color)
    };
    row()
        .key("play")
        .role("button")
        .label(if s.is_playing() { "Pause" } else { "Play the past hour" })
        .disabled(!ready)
        .h(28.0)
        .items_center()
        .justify_center()
        .radius(8.0)
        .hover(t.tint(0.06))
        .press(t.tint(0.1))
        .focusable(true)
        .on_press(|s: &mut State, tx: &mut Tx| s.toggle_play(tx))
        .child(canvas(icon).size(12.0, 12.0))
}

/// The past hour, with a mark for each frame. It fills in from the right as they load.
fn scrubber(s: &State, width: f32) -> El {
    let t = s.theme;
    const INSET: f32 = 7.0;
    let span = width - 2.0 * INSET;
    let place = |along: f32| INSET + along.clamp(0.0, 1.0) * span;
    let times = s.times();
    let count = times.len();
    let shown = s.shown_ms().map_or(1.0, |ms| s.along(ms));
    let mut track = el()
        .key("scrubber")
        .role("slider")
        .label("Time")
        .range_value(s.frame_index() as f64, 0.0, count.saturating_sub(1) as f64)
        .w(width)
        .h(28.0)
        .radius(8.0)
        .focusable(true)
        .on_step(|s: &mut State, by, _| s.step(by))
        .on_drag(|s: &mut State, d, tx| {
            tx.instant();
            s.scrub((d.x - INSET) / (d.w - 2.0 * INSET));
        });
    let note = match s.history() {
        History::Failed => Some(("Past scans unavailable. Trying again.", t.amber())),
        History::Loading => Some(("Loading the past hour", t.soft())),
        History::Complete => None,
    };
    track = match note.filter(|_| count < 2) {
        Some((note, color)) => track.child(text(note).font(SMALL).color(color).absolute(INSET, 6.5).inert()),
        None => track.child(el().absolute(INSET, 12.5).w(span).h(3.0).radius(1.5).fill(t.tint(0.09)).inert()),
    };
    for ms in times {
        let x = place(s.along(ms));
        let mark = el().key(format!("mark-{ms}")).absolute(x - 1.0, 10.0).w(2.0).h(8.0).radius(1.0);
        track = track.child(mark.fill(t.tint(0.38)).frame_motion(Anim::INSTANT).inert());
    }
    if count > 0 {
        let knob = el().key("knob").absolute(place(shown) - 5.5, 8.5).size(11.0, 11.0).radius(5.5).fill(t.ink());
        track = track.child(knob.outline(2.0, 0.0, t.surface()).frame_motion(Anim::INSTANT).inert());
    }
    track
}

/// When the frame on show began. Press it to return to the newest.
fn shown_time(s: &State) -> El {
    let t = s.theme;
    let Some(ms) = s.shown_ms() else { return el() };
    let time = jiff::Timestamp::from_millisecond(ms).unwrap_or_default();
    let clock = time.to_zoned(jiff::tz::TimeZone::system()).strftime("%-I:%M %p").to_string();
    let (color, note) = match (s.at_newest(), s.is_live()) {
        (true, true) => (t.live(), "Live".to_owned()),
        (true, false) => (t.amber(), s.age().map_or_else(|| "Latest".to_owned(), ago)),
        (false, _) => (t.amber(), ago((jiff::Timestamp::now().as_second() - time.as_second()).max(0))),
    };
    row()
        .key("time")
        .role("button")
        .label(format!("Showing {clock}, {note}. Return to the newest scan"))
        .h(28.0)
        .px(8.0)
        .gap(8.0)
        .items_center()
        .radius(8.0)
        .hover(t.tint(if s.at_newest() { 0.0 } else { 0.05 }))
        .focusable(true)
        .on_press(State::show_newest)
        .child(text(clock).font(CLOCK).color(t.ink()))
        .child(text(note).font(SMALL).color(color))
}

fn tilt_stepper(s: &State) -> El {
    let t = s.theme;
    let index = s.tilt_index();
    let (up, down) = (index.is_some_and(|i| i + 1 < s.tilts.len()), index.is_some_and(|i| i > 0));
    let arrow = |key: &'static str, label: &'static str, on: bool, points: Vec<[f32; 2]>, by: i32| {
        let color = if on { t.ink() } else { t.soft().alpha(0.35) };
        row()
            .key(key)
            .role("button")
            .label(label)
            .disabled(!on)
            .size(24.0, 20.0)
            .items_center()
            .justify_center()
            .radius(6.5)
            .hover(t.tint(if on { 0.07 } else { 0.0 }))
            .focusable(true)
            .on_press(move |s: &mut State| s.step_tilt(by))
            .child(canvas(Shape::new().stroke(points, 1.6, color)).size(10.0, 10.0))
    };
    row()
        .key("tilt")
        .role("group")
        .label(format!("Tilt {:.1} degrees", s.tilt))
        .h(24.0)
        .px(2.0)
        .items_center()
        .radius(7.0)
        .fill(t.tint(0.05))
        .child(arrow("tilt-down", "Lower tilt", down, vec![[1.5, 3.5], [5.0, 7.0], [8.5, 3.5]], -1))
        .child(row().grow(1.0).justify_center().child(text(format!("{:.1}\u{b0}", s.tilt)).font(CLOCK).color(t.ink())))
        .child(arrow("tilt-up", "Higher tilt", up, vec![[1.5, 6.5], [5.0, 3.0], [8.5, 6.5]], 1))
}

fn products(s: &State) -> El {
    let t = s.theme;
    let mut group = row().key("products").role("radiogroup").label("Product").padding(2.5).radius(8.0).fill(t.tint(0.05));
    for product in Product::ALL {
        let on = s.shown_product() == product;
        group = group.child(
            row()
                .key(product.name())
                .role("radio")
                .label(product.name())
                .help(product.name())
                .checked(on)
                .h(23.0)
                .px(8.0)
                .items_center()
                .radius(6.0)
                .fill(if on { t.chosen() } else { t.tint(0.0) })
                .hover(t.tint(if on { 0.0 } else { 0.04 }))
                .focusable(true)
                .on_press(move |s: &mut State| s.choose(product))
                .child(text(product.short_name()).font(CONTROL).color(if on { t.ink() } else { t.soft() })),
        );
    }
    group
}

fn legend(s: &State) -> El {
    let t = s.theme;
    const STEPS: usize = 84;
    let product = s.shown_product();
    let (lo, hi) = product.range();
    let place = |value: f32| ((value - lo) / (hi - lo)).clamp(0.0, 1.0) * LEGEND_W;
    let mut bar = row().key("bar").absolute(0.0, 9.0).w(LEGEND_W).h(8.0).clip_rounded(4.0);
    for i in 0..STEPS {
        let [r, g, b, a] = product.color(lo + (i as f32 + 0.5) / STEPS as f32 * (hi - lo));
        bar = bar.child(el().w(LEGEND_W / STEPS as f32).h(8.0).fill(rgb([r, g, b]).alpha(a as f32 / 255.0)));
    }
    let mut scale = el().key("legend").inert().w(LEGEND_W).h(34.0).child(bar);
    for tick in product.ticks() {
        scale = scale.child(
            row()
                .key(format!("tick-{tick}"))
                .absolute(place(*tick) - 15.0, 20.0)
                .w(30.0)
                .justify_center()
                .child(text(tick.to_string()).font(TICK).color(t.soft())),
        );
    }
    let value = match s.national {
        true => national_probe(s).and_then(|p| p.0),
        false => probe(s).and_then(|p| p.value),
    };
    if let Some(value) = value {
        let marker = el().w(3.0).h(16.0).radius(1.5).fill(t.ink()).outline(1.5, 0.0, t.surface());
        scale = scale.child(marker.key("marker").absolute(place(value) - 1.5, 5.0).frame_motion(Anim::INSTANT));
    }
    scale
}

/// What the radar sees under the pointer.
struct Probe {
    value: Option<f32>,
    metres: f64,
    bearing: f64,
    /// The beam's height above sea level.
    up_m: f64,
}

fn probe(s: &State) -> Option<Probe> {
    let at = s.camera.unproject(s.pointer?, s.size);
    let (metres, bearing) = geo::distance_bearing(s.site.at, at);
    let sweep = s.sweep().filter(|_| metres < RANGE_M)?;
    let [east, north] = s.motion_removed();
    let storm = (east as f64 * bearing.to_radians().sin() + north as f64 * bearing.to_radians().cos()) as f32;
    let value = sweep.sample(metres, bearing, s.unfold).map(|v| (v - storm) * s.product.per_unit());
    Some(Probe { value, metres, bearing, up_m: beam_m(s, at)? })
}

/// How high above sea level, in metres, the beam on show passes over a place, if it reaches there.
fn beam_m(s: &State, at: geo::Point) -> Option<f64> {
    let metres = geo::distance_bearing(s.site.at, at).0;
    let sweep = s.sweep().filter(|_| !s.national && metres < RANGE_M)?;
    Some(sweep.beam_height_m(metres) + s.site.elevation_m as f64)
}

/// The national reflectivity under the pointer, and the nearest city.
fn national_probe(s: &State) -> Option<(Option<f32>, &'static str)> {
    const CITY: u32 = 40_000;
    let (mosaic, at) = (s.mosaic()?, s.camera.unproject(s.pointer?, s.size));
    let away = |p: &geo::Place| (p.at.x - at.x).hypot(p.at.y - at.y);
    let city = PLACES.iter().take_while(|p| p.population >= CITY).min_by(|a, b| away(a).total_cmp(&away(b)))?;
    crate::mosaic::covers(at).then(|| (mosaic.half.sample(at), city.name))
}

fn readout(s: &State) -> El {
    let t = s.theme;
    let echo = |v: Option<f32>| v.map_or_else(|| "No echo".to_owned(), |v| s.shown_product().format(v));
    let (value, detail) = match (probe(s), s.sweep()) {
        _ if s.national => match (national_probe(s), s.mosaic()) {
            (Some((value, city)), _) => (echo(value), format!("Near {city}")),
            (None, Some(_)) => ("dBZ".to_owned(), "All radars".to_owned()),
            (None, None) => ("\u{2013}".to_owned(), "Waiting for radar".to_owned()),
        },
        (Some(p), _) => (
            echo(p.value),
            format!("{} {} \u{b7} {}", s.units.rough_distance(p.metres), geo::compass(p.bearing), s.units.height(p.up_m)),
        ),
        (None, Some(_)) => (s.product.unit().to_owned(), about(s)),
        (None, None) => ("\u{2013}".to_owned(), "Waiting for radar".to_owned()),
    };
    col()
        .key("readout")
        .w(128.0)
        .gap(1.0)
        .child(text(value).font(VALUE).color(t.ink()))
        .child(text(detail).font(SMALL).color(t.soft()).w_full().truncate())
}

/// What to know about the product on show while the pointer is elsewhere.
fn about(s: &State) -> String {
    match s.product {
        Product::Reflectivity => "Echo strength".to_owned(),
        Product::Velocity => if s.unfold { "Toward / away" } else { "As measured" }.to_owned(),
        Product::StormRelative => {
            let (name, [east, north]) = match s.storm_motion() {
                Some(Motion::Storm(v)) => ("Storm", v),
                Some(Motion::Wind(v)) => ("Wind", v),
                None => return "Motion unknown".to_owned(),
            };
            let toward = (east.atan2(north) as f64).to_degrees().rem_euclid(360.0);
            format!("{name} {} at {:.0} kt", geo::compass(toward), east.hypot(north) * s.product.per_unit())
        }
        Product::Correlation => "Low can mean debris".to_owned(),
        Product::SpectrumWidth => "Turbulence".to_owned(),
        Product::DifferentialReflectivity => "Drop shape".to_owned(),
    }
}

// ---- the radar picker

fn picker(s: &State, cx: &mut Cx<State>) -> El {
    let t = s.theme;
    let Some(picker) = &s.picker else { return el() };
    let field = text_input(&picker.query, TextStyle::new(14.5, 450.0))
        .key("search")
        .label("Find a radar")
        .placeholder("Find a radar by city or ID", t.soft())
        .color(t.ink())
        .w_full()
        .px(14.0)
        .py(12.0)
        .on_edit(|s: &mut State| &mut s.picker.get_or_insert_with(|| crate::Picker { query: Default::default(), index: 0 }).query)
        .on_key(|s: &mut State, e, _: &mut Tx| s.on_picker_key(e));
    let mut rows = col().w_full().padding(6.0).gap(1.0);
    let found = s.matches();
    if found.is_empty() {
        rows = rows.child(text("No radar by that name").font(BODY).color(t.soft()).px(10.0).py(9.0));
    }
    for (i, site) in found.into_iter().enumerate() {
        rows = rows.child(site_row(s, site, i == picker.index));
    }
    let panel = glass(t, col().w(PANEL_W).child(field).child(el().w_full().h(1.0).fill(t.tint(0.07))).child(rows))
        .key("picker")
        .clip_rounded(13.0);
    el().key("picker-layer")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .on_press(|s: &mut State| s.picker = None)
        .child(panel.absolute(lead(cx), 52.0).on_press(|_: &mut State| {}))
}

fn site_row(s: &State, site: &'static Site, highlighted: bool) -> El {
    let t = s.theme;
    let away = s.units.rough_distance(geo::distance_bearing(s.camera.center, site.at).0);
    row()
        .key(format!("site-{}", site.id))
        .role("option")
        .label(format!("{} {}", site.id, site.name))
        .w_full()
        .h(34.0)
        .px(10.0)
        .gap(8.0)
        .items_center()
        .radius(8.0)
        .fill(t.tint(if highlighted { 0.08 } else { 0.0 }))
        .hover(t.tint(0.05))
        .on_press(move |s: &mut State| s.open_site(site))
        .child(text(site.name).font(STRONG).color(t.ink()))
        .child(text(site.id).font(SMALL).color(t.soft()))
        .child(spacer())
        .child(text(away).font(SMALL).color(t.soft()))
}

// ---- states for headless snapshots

/// A made-up warning for a storm seen 11 minutes ago near the radar, with places in its way.
fn stage_storm(s: &mut State, points: &[(f64, f64)]) {
    let now = jiff::Timestamp::now();
    let after = |minutes: i64| now + jiff::SignedDuration::from_mins(minutes);
    let from = s.site.at;
    let place = |east_km: f64, north_km: f64| geo::destination(from, east_km.hypot(north_km) * 1000.0, east_km.atan2(north_km).to_degrees());
    let lat_lon = |p: geo::Point| format!("{:.2},{:.2}", p.lat(), p.lon());
    let seen: Vec<String> = points.iter().map(|&(e, n)| lat_lon(place(e, n))).collect();
    let reach = points.iter().fold(12.0, |most: f64, p| most.max(p.1.abs() + 10.0));
    let corners = [(-35.0, -reach), (35.0, -reach * 0.8), (45.0, reach * 1.5), (-30.0, reach * 1.1), (-35.0, -reach)];
    let ring: Vec<[f64; 2]> = corners.iter().map(|&(e, n)| place(e, n)).map(|p| [p.lon(), p.lat()]).collect();
    let json = format!(
        r#"{{"features":[{{"geometry":{{"type":"Polygon","coordinates":[{ring:?}]}},"properties":{{"id":"made-up","areaDesc":"Made-up County","event":"Severe Thunderstorm Warning",
        "expires":"{}","description":"A made-up storm for a snapshot.","parameters":{{"maxWindGust":["60 MPH"],"eventMotionDescription":["{}...storm...255DEG...38KT...{}"]}}}}}}]}}"#,
        after(37),
        after(-11),
        seen.join(" "),
    );
    s.warnings = std::sync::Arc::new(crate::alerts::parse(&json).expect("made-up warnings are well formed"));
    (s.warnings_link, s.staged) = (Link::Live, true);
    (s.selected, s.list_open) = (Some("made-up".into()), true);
    s.places = [("Home", 12.0, 4.0), ("School", 22.0, -7.0), ("Work", 90.0, 60.0)].map(|(name, e, n)| crate::places::Place::new(name, place(e, n))).into();
    s.size = [1280.0, 820.0];
    s.camera = geo::Camera::around(from, 60_000.0, s.size);
}

type Scene = (&'static str, fn(&mut State));

pub const SCENES: &[Scene] = &[
    ("velocity", |s| s.product = Product::Velocity),
    ("wrapped", |s| (s.product, s.unfold) = (Product::Velocity, false)),
    ("storm", |s| s.product = Product::StormRelative),
    ("correlation", |s| s.product = Product::Correlation),
    ("width", |s| s.product = Product::SpectrumWidth),
    ("zdr", |s| s.product = Product::DifferentialReflectivity),
    ("layers", |s| s.layers_open = true),
    ("layers-light", |s| (s.layers_open, s.theme) = (true, Theme::Light)),
    ("tilt", |s| s.tilt = 1.8),
    ("here", |s| s.here = Some(geo::Point::from_lat_lon(36.53, -87.36))),
    ("national", |s| (s.national, s.camera) = (true, geo::country(s.size))),
    ("light", |s| s.theme = Theme::Light),
    ("measure", |s| {
        let to = geo::destination(s.site.at, 120_000.0, 118.0);
        s.measure = Some(crate::Measure { from: Some(s.site.at), to: Some(to), grip: None });
    }),
    ("track", |s| stage_storm(s, &[(-28.0, -6.0)])),
    ("track-light", |s| {
        s.theme = Theme::Light;
        stage_storm(s, &[(-28.0, -6.0)]);
    }),
    ("track-line", |s| stage_storm(s, &[(-22.0, 34.0), (-14.0, 12.0), (-16.0, -8.0), (-25.0, -30.0)])),
    ("rotation", example_rotation),
    ("rotation-light", |s| {
        example_rotation(s);
        s.theme = Theme::Light;
    }),
    ("raw", |s| s.smooth = false),
    ("warnings", |s| s.list_open = true),
    ("places", places::scene),
    ("places-light", |s| {
        places::scene(s);
        s.theme = Theme::Light;
    }),
    ("places-off", |s| {
        places::scene(s);
        (s.warnings_link, s.permission) = (Link::Offline, Some(crate::notify::Permission::Denied));
        s.rename_place(1);
    }),
    ("places-empty", |s| (s.places, s.places_open, s.permission) = (Vec::new(), true, Some(crate::notify::Permission::NotDetermined))),
    ("watches", scene_watches),
    ("watches-light", |s| {
        scene_watches(s);
        s.theme = Theme::Light;
    }),
    ("watches-unchecked", |s| {
        scene_watches(s);
        s.places[0].zones.clear();
        s.elsewhere_open = true;
    }),
    ("offline", |s| {
        s.theme = Theme::Dark;
        crate::recovery::outage(s);
    }),
    ("offline-light", |s| {
        s.theme = Theme::Light;
        crate::recovery::outage(s);
    }),
    ("picker", |s| s.picker = Some(crate::Picker { query: Default::default(), index: 0 })),
];

/// Every kind of alert, three of them at a saved place.
fn scene_watches(s: &mut State) {
    let home = Place { zones: vec!["GAC069".into()], ..Place::new("Home", geo::Point::from_lat_lon(31.45, -82.885)) };
    s.site = geo::site("KJAX").expect("KJAX is embedded");
    (s.warnings, s.warnings_link, s.staged) = (std::sync::Arc::new(crate::alerts::examples()), Link::Live, true);
    (s.places, s.list_open) = (vec![home], true);
}

/// A made-up storm southwest of the radar, with the rotation meter on its couplet.
fn example_rotation(s: &mut State) {
    let spot = rotation::Spot { ground_m: 62_000.0, bearing: 228.0 };
    let at = geo::destination(s.site.at, spot.ground_m, spot.bearing);
    s.show_example(rotation::example(spot, jiff::Timestamp::now().as_millisecond()), geo::Camera { center: at, zoom: 18.8 });
    s.product = Product::StormRelative;
    s.rotation = Some(rotation::Meter::at(at));
}
