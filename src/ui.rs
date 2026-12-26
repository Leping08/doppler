//! The interface over the map: the radar's name, the warnings, and one bar of controls.

mod card;
mod cells;
mod compare;
mod forecast;
mod layers;
mod nearby;
mod names;
mod places;
mod rainfall;
mod satellite;
mod section;
pub mod settings;
mod stations;
mod streets;
mod sun;

pub use cells::cell_at;
pub use places::place_at;

use std::ops::Range;

use rune::tok::TextStyle;
use rune::{Anim, Color, Cursor, Cx, El, LineCap, ScrollSpec, Shape, Transition, Tx, canvas, col, effect, el, row, spacer, text, text_input};

use crate::alerts::{Kind, Warning};
use crate::command::Command;
use crate::compare::Side;
use crate::forecast::field::Field;
use crate::geo::{self, PLACES, RANGE_M, Site};
use crate::palette::{Moment, Product};
use crate::places::Place;
use crate::rainfall::{Period, Source};
use crate::rotation::{self, NEAREST_M, REACH_M, Reading};
use crate::satellite::kind::Kind as Clouds;
use crate::theme::Theme;
use crate::track::{self, arrival_text};
use crate::units::{self, Distance, Height, Temperature, Units, Wind};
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

pub const MARGIN: f32 = 14.0;
pub const PANEL_W: f32 = 320.0;
pub const LAYERS_W: f32 = 270.0;
const DOCK_W: f32 = 806.0;
const DOCK_H: f32 = 76.0;
const DOCK_PAD: f32 = 8.0;
const LEGEND_W: f32 = 190.0;
/// About where the top bar's buttons are, as left, top, right and bottom.
const TOP_BAR: [f32; 4] = [0.0, 0.0, 644.0, 44.0];

fn rgb([r, g, b]: [u8; 3]) -> Color {
    Color::srgb((r as u32) << 16 | (g as u32) << 8 | b as u32)
}

/// How tall the bar at the bottom is.
fn dock_h(s: &State) -> f32 {
    if s.forecast.on { forecast::H } else { DOCK_H }
}

/// The surface every control sits on.
fn glass(t: Theme, content: El) -> El {
    // Clear enough to look like glass, and solid enough to read small print on over the strongest echoes.
    content.fill(t.surface().alpha(0.88)).backdrop_blur(22.0).border(1.0, t.tint(0.08)).radius(13.0).shadow(8.0, 28.0, t.shadow())
}

/// Keeps drags, scrolls and hovers on a surface from reaching the map under it.
fn solid(surface: El) -> El {
    surface.on_drag(|_: &mut State, _, _| {}).on_pointer_move_local(|s: &mut State, _, _| s.forget_pointer())
}

fn dot(size: f32, color: Color) -> El {
    el().size(size, size).radius(size / 2.0).fill(color)
}

/// A group to choose one from. Fill it with [`segment`]s.
fn segments(t: Theme, key: &'static str, label: &'static str) -> El {
    row().key(key).role("radiogroup").label(label).padding(2.5).radius(8.0).fill(t.tint(0.05))
}

/// One of a group, with its name as shown and as spoken. The caller says how big it is and what a press does.
fn segment(t: Theme, shown: impl Into<String>, spoken: &'static str, on: bool) -> El {
    row()
        .key(spoken)
        .role("radio")
        .label(spoken)
        .checked(on)
        .items_center()
        .radius(6.0)
        .fill(if on { t.chosen() } else { t.tint(0.0) })
        .hover(t.tint(if on { 0.0 } else { 0.04 }))
        .focusable(true)
        .child(text(shown.into()).font(CONTROL).color(if on { t.ink() } else { t.soft() }))
}

/// A thin line between the parts of a panel.
fn rule(t: Theme) -> El {
    el().w_full().h(1.0).fill(t.tint(0.07))
}

pub fn view(s: &State, cx: &mut Cx<State>) -> El {
    crate::prefs::follow_system(s, &s.heard_dark[0], cx);
    let t = s.theme;
    let mut root = el().w_full().h_full().fill(t.water()).on_layout(State::on_resize).child(compare::maps(s));
    // Coming back from System Settings, say.
    root = root.on_window_focus(|s: &mut State, focused, _: &mut Tx| if focused { s.check_alerts() });
    if s.forecast.on {
        root = root.child(forecast::frame(s));
    }
    root = root.child(streets::credits(s)).child(layer_notes(s)).child(top_bar(s, cx)).child(dock(s));
    if let Some(panel) = section::panel(s, cx) {
        root = root.child(panel);
    }
    if let Some(period) = s.rainfall.shown {
        root = root.child(rainfall::card(s, period));
    }
    if s.list_open {
        root = root.child(warning_panel(s));
    }
    if s.layers_open {
        root = root.child(layers::panel(s, cx));
    }
    if s.places_open {
        root = root.child(places::panel(s, cx));
    }
    if let Some(card) = forecast::credit_card(s) {
        root = root.child(card);
    }
    if let Some(card) = sun::card(s) {
        root = root.child(card);
    }
    if let Some(round) = s.nearby_card() {
        root = root.child(nearby::card(s, round));
    }
    if let Some(notice) = s.notice() {
        root = root.child(notice_pill(s, notice));
    }
    if s.picker.is_some() {
        root = root.child(picker(s, cx));
    }
    root
}

// ---- the map

/// The map and everything placed by its camera: all of it, or one half while it's split. `s.size` is
/// this element's, not the window's. The halves differ only in their echoes or forecasts, in which one says what
/// needs saying once, and in where the pointer is, so nothing else here asks which `side` this is.
fn ground(s: &State, side: Side) -> El {
    let mut ground = el().key("ground").w_full().h_full().child(map(s, side)).child(section::line(s)).child(labels(s, side));
    if s.speaks(side) {
        ground = ground.child(measure_pill(s)).child(rotation_card(s)).child(cells::card(s));
    }
    ground.child(nearby::spot(s))
}

/// How tall each layer's line is, with the gap under it, and about how wide.
const NOTE_H: f32 = 32.0;
const NOTES_W: f32 = 300.0;

/// What each layer has to say for itself, and how tall that is with the gap under it.
fn notes(s: &State) -> Vec<(El, f32)> {
    let t = s.theme;
    let stations = stations::note(s, crate::recovery::now_ms()).map(|(words, doubtful)| (words.to_owned(), doubtful));
    let line = |key: &'static str, (words, doubtful): (String, bool)| {
        let line = text(words).font(SMALL).color(if doubtful { t.amber() } else { t.soft() });
        (glass(t, row().key(key).role("status").h(NOTE_H - 6.0).px(11.0).items_center().child(line)).radius(13.0), NOTE_H)
    };
    let key = satellite::key(s).map(|key| (key, satellite::KEY_H + 6.0));
    let notes = [cells::note(s).map(|n| line("cells", n)), key, satellite::note(s).map(|n| line("satellite", n)), stations.map(|n| line("stations", n)), streets::note(s).map(|n| line("streets", n))];
    let ahead = forecast::map_notes(s).into_iter().zip(["forecast-warnings", "forecast-area"]).map(|(words, key)| line(key, (words, false)));
    ahead.chain(notes.into_iter().flatten()).collect()
}

/// Where a stack of cards `height` tall goes above the dock at the left, and above the rainfall.
fn above_dock(s: &State, height: f32) -> f32 {
    let rainfall = if s.rainfall.shown.is_some() { rainfall::H + 8.0 } else { 0.0 };
    (s.window[1] - dock_h(s) - 2.0 * MARGIN - 2.0 - rainfall - height).max(56.0)
}

/// The left edge of a card above the dock: beside a panel that's open, where it would cover some of that.
fn beside_panels(s: &State) -> f32 {
    match (s.layers_open, s.places_open) {
        (true, _) => s.lead + LAYERS_W + 8.0,
        (_, true) => s.lead + PANEL_W + 8.0,
        _ => MARGIN,
    }
}

/// How tall a panel under the top bar at the left may be: down to the dock, or to the rainfall.
fn side_h(s: &State) -> f32 {
    let rainfall = if s.rainfall.shown.is_some() { rainfall::H + 2.0 } else { 0.0 };
    s.window[1] - 52.0 - dock_h(s) - 2.0 * MARGIN - rainfall
}

/// How much of the corner above the dock the layers' notes take.
fn notes_h(s: &State) -> f32 {
    notes(s).iter().map(|n| n.1).sum()
}

fn layer_notes(s: &State) -> El {
    let (notes, heights): (Vec<El>, Vec<f32>) = notes(s).into_iter().unzip();
    let top = above_dock(s, heights.iter().sum::<f32>() - 6.0);
    col().key("layer-notes").absolute(MARGIN, top).frame_motion(Anim::INSTANT).inert().gap(6.0).items_start().children(notes)
}

fn map(s: &State, side: Side) -> El {
    let over_mark = s.pointer.is_some_and(|at| place_at(s, at).is_some() || cell_at(s, at).is_some());
    let cursor = match (s.measuring_cursor(), s.hovered_site) {
        _ if s.is_picking() => Cursor::Crosshair,
        (Some(cursor), _) => cursor,
        (None, None) if over_mark => Cursor::Pointer,
        (None, Some(_)) => Cursor::Pointer,
        (None, None) => Cursor::Default,
    };
    effect(side.pick(gpu::MAP, gpu::MAP_RIGHT))
        .key("map")
        .label(if s.is_split() { compare::name(s, side) } else if s.forecast.on { "Forecast map".to_owned() } else { "Radar map".to_owned() })
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .cursor(cursor)
        .frame_motion(Anim::INSTANT)
        .on_drag(move |s: &mut State, d, tx| s.on_drag(side, d, tx))
        .on_wheel(State::on_wheel)
        .on_magnify(State::on_magnify)
        .on_pointer_move_local(move |s: &mut State, e, tx| {
            s.enter(side);
            s.on_pointer(e, tx);
        })
        .on_hover_change(move |s: &mut State, inside, _: &mut Tx| {
            if !inside {
                s.leave(side);
            }
        })
}

/// What controls hide of the map, as left, top, right and bottom. The halves share one answer, so
/// that a name shows in both or in neither.
fn covered(s: &State) -> Vec<[f32; 4]> {
    let mut hidden = if s.is_split() { vec![[0.0, 0.0, s.size[0], TOP_BAR[3]], compare::HEADER] } else { vec![TOP_BAR] };
    hidden.extend(streets::credits_room(s));
    hidden
}

/// The highest a card on the map may go.
fn clear_top(s: &State) -> f32 {
    if s.is_split() { compare::HEADER[3] + 6.0 } else { 56.0 }
}

/// City names, largest first, each placed only where it clears the ones before it.
fn labels(s: &State, side: Side) -> El {
    let t = s.theme;
    const MOST: usize = 42;
    let mut layer = el().key("labels").absolute(0.0, 0.0).w_full().h_full().inert();
    let mut towns = el().key("towns").absolute(0.0, 0.0).w_full().h_full().inert();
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
        let name = format!("{}  {}{}", site.id, site.name, if site.is_airport() { " airport radar" } else { "" });
        taken.push([x, y - 10.0, x + 20.0 + name.len() as f32 * 7.0, y + 10.0]);
        layer = layer.child(label([x + 11.0, y - 8.5], 12.5, &name, t.ink(), "hovered-site".into()));
    }
    // Names keep out from behind the top bar, where only pieces of them would show.
    taken.extend(covered(s));
    // Names keep off the ends of a measurement or cross-section, and the spot radars are listed for.
    let ends = s.measured().or(s.section_ends()).into_iter().flat_map(|(from, to)| [from, to]);
    let spot = s.nearby_card().map(|n| n.ground);
    for end in ends.chain(s.couplet().into_iter().flatten()).chain(spot) {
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
    let pins = taken.len();
    layer = layer.child(places::pins(s, &mut taken));
    layer = layer.child(forecast::marks::centers(s, side, &mut taken));
    layer = layer.child(sun::marks(s, &mut taken));
    layer = layer.child(cells::names(s, &mut taken));
    let (plots, station_card) = stations::plots(s, &mut taken);
    layer = layer.child(plots);
    let detail = s.detailed_ground();
    layer = if detail.streets_cover && s.camera.zoom >= streets::NUMBERS_FROM { layer.child(streets::numbers(s, &detail, &mut taken)) } else { layer.child(names::shields(s, &mut taken)) };
    // However many marks there are, towns get their share.
    let marks = pins..taken.len();
    let most = marks.end + MOST;
    let alerts: Vec<&Warning> = s.warnings.iter().filter(|w| !w.kind.is_watch() && in_sight(s, w)).collect();
    // Smaller towns earn a name as the map gets closer.
    let least = (2.6e6 / ((s.camera.zoom - 12.6) * 1.9).exp2()) as u32;
    for (i, place) in PLACES.iter().enumerate().take_while(|(_, p)| p.population >= least) {
        let [x, y] = s.camera.project(place.at, s.size);
        if x < -80.0 || y < -20.0 || x > s.size[0] + 80.0 || y > s.size[1] + 20.0 {
            continue;
        }
        let (size, half, room) = name_room(place, [x, y]);
        // A name is all that says where a town is, so it never crosses into a warning or out of one.
        let sides = |y: f32| {
            let at = s.camera.unproject([x, y], s.size);
            alerts.iter().map(move |w| w.contains(at))
        };
        let Some(down) = dodge(room, marks.clone(), &taken, |down| sides(y).eq(sides(y + down))) else { continue };
        if down != 0.0 {
            // It has left the town, so a square shows where that is: dots are stations and radars.
            let square = el().size(4.0, 4.0).fill(t.ink().alpha(0.76)).outline(1.0, 0.0, t.name_halo());
            towns = towns.child(square.key(format!("town-{i}")).absolute((x - 2.0).round(), (y - 2.0).round()).frame_motion(Anim::INSTANT));
        }
        let y = y + down;
        taken.push([room[0], room[1] + down, room[2], room[3] + down]);
        let color = if place.population >= 200_000 { t.ink().alpha(0.94) } else { t.ink().alpha(0.76) };
        layer = layer.child(label([x - half, y - size * 0.68], size, place.name, color, format!("place-{i}")));
        if taken.len() >= most {
            break;
        }
    }
    let lines = storm_lines(s, &alerts);
    layer = layer.child(streets::areas(s, &detail, &mut taken)).child(names::counties(s, &mut taken, &lines)).child(streets::names(s, &detail, &mut taken, &lines));
    // Last, so that no name gives way to a number.
    layer = layer.child(forecast::marks::lines(s, side, &mut taken)).child(forecast::marks::values(s, side, &mut taken));
    // Only by the pointer itself, not its mirror in the other half.
    let layer = layer.children(station_card.filter(|_| s.mirrored(side).is_none()));
    // Towns lie under the marks that pushed their names aside.
    el().key("names").absolute(0.0, 0.0).w_full().h_full().inert().child(towns).child(layer)
}

/// How far down to move a town's name to clear the marks in its way: a little, or not at all.
fn dodge(room: [f32; 4], marks: Range<usize>, taken: &[[f32; 4]], stays: impl Fn(f32) -> bool) -> Option<f32> {
    const FAR: f32 = 30.0;
    let free = |down: f32| taken.iter().all(|t| !overlap([room[0], room[1] + down, room[2], room[3] + down], *t));
    if free(0.0) {
        return Some(0.0);
    }
    // Another town keeps its place, or names would pile up around every city.
    if taken[marks.end..].iter().any(|t| overlap(room, *t)) {
        return None;
    }
    let ways = taken[marks].iter().filter(|t| overlap(room, **t)).flat_map(|t| [t[1] - room[3] - 0.5, t[3] - room[1] + 0.5]);
    ways.filter(|down| down.abs() <= FAR && free(*down) && stays(*down)).min_by(|a, b| a.abs().total_cmp(&b.abs()))
}

/// Whether any of a warning's shape may be on the map.
fn in_sight(s: &State, w: &Warning) -> bool {
    let on_screen = |p| s.camera.project(p, s.size);
    w.bounds().is_some_and(|(lo, hi)| {
        let ([x0, y0], [x1, y1]) = (on_screen(lo), on_screen(hi));
        overlap([x0, y0, x1, y1], [0.0, 0.0, s.size[0], s.size[1]])
    })
}

/// The lines on the map that say most, as pairs of points on the screen: the edges of warnings, the
/// selected storm's path, and storm cells' forecasts.
fn storm_lines(s: &State, alerts: &[&Warning]) -> Vec<[[f32; 2]; 2]> {
    let mut paths: Vec<Vec<geo::Point>> = Vec::new();
    for ring in alerts.iter().flat_map(|w| &w.rings) {
        paths.push(ring.iter().chain(ring.first()).copied().collect());
    }
    if let Some((w, track)) = selected_path(s) {
        paths.push(track.marks(w.expires, s.camera.scale()).into_iter().map(|time| track::middle(&track.at(time))).collect());
    }
    paths.extend(s.shown_cells().iter().map(|c| std::iter::once(c.at).chain(c.ahead.iter().copied()).collect()));
    let on_screen = |path: Vec<geo::Point>| path.into_iter().map(|p| s.camera.project(p, s.size)).collect::<Vec<_>>();
    paths.into_iter().map(on_screen).flat_map(|p| p.windows(2).map(|w| [w[0], w[1]]).collect::<Vec<_>>()).collect()
}

/// The size of a town's name, half its width, and the room it keeps to itself.
fn name_room(place: &geo::Place, [x, y]: [f32; 2]) -> (f32, f32, [f32; 4]) {
    let size = match place.population {
        1_000_000.. => 13.0,
        200_000.. => 12.0,
        _ => 11.0,
    };
    let half = place.name.chars().count() as f32 * size * 0.29;
    (size, half, [x - half - 16.0, y - size - 5.0, x + half + 16.0, y + size + 5.0])
}

/// The selected storm's path, which a forecast hides.
fn selected_path(s: &State) -> Option<(&Warning, &track::Track)> {
    let w = s.selected_warning().filter(|_| !s.forecast.on)?;
    Some((w, w.track.as_ref()?))
}

/// Where to write the time beside each mark on the selected storm's path, as many as have room.
fn path_times(s: &State) -> Vec<(jiff::Timestamp, [f32; 2])> {
    const ROOM: f32 = 40.0;
    const BESIDE: f64 = 26.0;
    let Some((w, track)) = selected_path(s) else { return Vec::new() };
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
    if metres < 1.0 || !card::on_map(s, [x, y]) {
        return layer;
    }
    let mut detail = format!("{} {:.0}\u{b0}", geo::compass(bearing), bearing.round() % 360.0);
    if let Some(up) = beam_m(s, to) {
        detail += &format!(" \u{b7} Beam {}", s.units.height(up));
    }
    let top = if y >= from_y { y + CLEAR } else { y - CLEAR - H };
    let [highest, lowest] = card::heights(s, H);
    let place = [(x - W / 2.0).clamp(0.0, card::furthest(s, W)), top.clamp(highest, lowest)];
    let words = col()
        .role("status")
        .h(H)
        .px(12.0)
        .items_center()
        .justify_center()
        .child(text(s.units.distance(metres)).font(VALUE).color(t.ink()))
        .child(text(detail).font(SMALL).color(t.soft()));
    card::put(t, layer, place, W, words)
}

/// What the rotation meter found, clear of its marks.
fn rotation_card(s: &State) -> El {
    const W: f32 = 250.0;
    const CLEAR: f32 = 20.0;
    let (t, layer) = (s.theme, el().key("rotation").inert());
    let Some((at, report)) = s.rotation_report() else { return layer };
    let [x, y] = s.camera.project(at, s.size);
    if !card::on_map(s, [x, y]) {
        return layer;
    }
    let (title, lines) = rotation_words(s, &report);
    let h = card::height(lines.len());
    let marks = s.couplet().map_or([y, y], |ends| ends.map(|end| s.camera.project(end, s.size)[1]));
    let (above, below) = (marks[0].min(marks[1]) - CLEAR - h, marks[0].max(marks[1]) + CLEAR);
    let [highest, lowest] = card::heights(s, h);
    let top = if below <= lowest || above < highest { below.min(lowest) } else { above };
    let left = (x - W / 2.0).clamp(0.0, card::furthest(s, W));
    card::put(t, layer, [left, top], W, card::words(t, title, lines))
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
    let correlation = report.correlation.map(|cc| format!(" \u{b7} Correlation {}", Product::Correlation.format(cc, s.units)));
    lines.push((format!("Scanned {}{}", clock(c.ms), correlation.unwrap_or_default()), false));
    if report.low_correlation {
        lines.push(("Low correlation here".to_owned(), true));
    }
    if c.unfolded {
        lines.push(("Less certain: velocities were dealiased".to_owned(), false));
    }
    lines.push(("An estimate from radar".to_owned(), false));
    (format!("Rotational velocity {}", s.units.wind(c.speed as f64)), lines)
}

/// A distance between gates, no finer than the rows are wide.
fn apart(s: &State, metres: f64, row_m: f64) -> String {
    const QUARTER_MILE: f64 = 402.336;
    if row_m < QUARTER_MILE { s.units.distance(metres) } else { format!("about {}", s.units.half_mile_distance(metres)) }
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
    let color = if s.here.is_some() { t.accent() } else { t.ink() };
    let arrow = Shape::new().fill(vec![[12.7, 1.3], [8.1, 12.9], [6.5, 7.5], [1.1, 5.9]], if s.locating { t.soft() } else { color });
    round_button(t, "locate", if s.locating { "Finding your location" } else { "Go to my location" }, arrow, |s, _| s.locate())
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

fn notice_pill(s: &State, notice: &'static str) -> El {
    let t = s.theme;
    let pill = glass(t, row().role("status").px(15.0).h(34.0).items_center().child(text(notice).font(BODY).color(t.ink()))).radius(17.0);
    row().key("notice").absolute(0.0, clear_top(s) + 2.0).w_full().justify_center().inert().child(pill)
}

fn chevron(t: Theme) -> El {
    canvas(Shape::new().stroke(vec![[1.5, 3.0], [4.5, 6.0], [7.5, 3.0]], 1.4, t.soft())).size(9.0, 9.0)
}

fn chevron_up(t: Theme) -> El {
    canvas(Shape::new().stroke(vec![[1.5, 6.0], [4.5, 3.0], [7.5, 6.0]], 1.4, t.soft())).size(9.0, 9.0)
}

/// A time of day, with the day unless it's today.
fn clock(ms: i64) -> String {
    clock_at(ms, &jiff::Zoned::now())
}

fn clock_at(ms: i64, now: &jiff::Zoned) -> String {
    units::clock(jiff::Timestamp::from_millisecond(ms).unwrap_or_default(), now)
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
    let (counts, words) = panel::button(s.warnings_link, fetched, s.warnings_incomplete, &s.warnings, s.forecast.on);
    for (kind, count) in counts {
        button = button.child(row().gap(5.0).items_center().child(mark(kind)).child(text(count.to_string()).font(STRONG).color(t.ink())));
    }
    if !words.is_empty() {
        button = button.child(text(words).font(BODY).color(if doubtful { t.amber() } else { t.soft() }));
    }
    glass(t, button.label(panel::button_spoken(s.warnings_link, fetched, s.warnings_incomplete, &s.warnings, s.forecast.on))).radius(17.0)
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
    if s.forecast.on {
        list = list.child(say("This list is for now. The forecast doesn\u{2019}t include warnings.".to_owned(), t.ink()));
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
    let panel = solid(glass(t, col().child(list))).key("warning-panel").w(PANEL_W).max_h(s.window[1] - 52.0 - dock_h(s) - 2.0 * MARGIN).clip_rounded(13.0);
    el().key("warning-place").absolute((s.window[0] - PANEL_W - MARGIN).max(0.0), 52.0).frame_motion(Anim::INSTANT).child(panel)
}

/// When the storm comes near each of the user's places.
fn arrivals(s: &State, w: &Warning) -> Option<El> {
    let (now, zone) = (jiff::Timestamp::now(), jiff::tz::TimeZone::system());
    let lines: Vec<String> = s.watched().iter().filter_map(|place| arrival_text(w, place, now, &zone, s.units)).collect();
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
        _ => format!("Until {}", units::clock(w.expires, &jiff::Zoned::now())),
    }
}

// ---- the dock

fn dock(s: &State) -> El {
    let t = s.theme;
    if s.forecast.on {
        return docked(s, forecast::dock(s));
    }
    let raining = s.rainfall.shown.is_some();
    let controls = row().w_full().h(34.0).items_center().children(dock_middle(s)).child(
        switch(t, "smooth", "Smooth", "Smooth radar bins", s.smooth, |s| s.smooth = !s.smooth),
    );
    let bar = col().key("dock").w(DOCK_W).h(dock_h(s)).px(DOCK_PAD).pt(6.0).gap(3.0).child(if raining { rainfall::instead_of_timeline(t) } else { timeline(s) }).child(controls);
    docked(s, bar)
}

fn docked(s: &State, bar: El) -> El {
    row()
        .key("dock-place")
        .absolute(0.0, (s.window[1] - dock_h(s) - MARGIN - 2.0).max(0.0))
        .frame_motion(Anim::INSTANT)
        .w_full()
        .justify_center()
        .child(solid(glass(s.theme, bar).radius(14.0)).key("dock-surface").on_wheel(|_: &mut State, _, _| true))
}

/// The products, and what they show. A split map keeps each half's scale in its header.
fn dock_middle(s: &State) -> Vec<El> {
    if s.is_split() {
        return vec![compare::focus_button(s), products(s), spacer(), compare::readout(s)];
    }
    if s.rainfall.shown.is_some() {
        return vec![products(s), spacer()];
    }
    let value = match s.national {
        true => national_probe(s).and_then(|p| p.0),
        false => probe(s, s.product).and_then(|p| p.value),
    };
    vec![products(s), spacer(), legend(s, s.shown_product(), value), spacer(), readout(s)]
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
    let folds = s.can(Command::Dealias) && Side::BOTH.iter().any(|&side| s.product_in(side).moment() == Moment::Velocity);
    let extras = [(folds, UNFOLD_W), (!s.national, TILT_W)].into_iter().filter(|e| e.0).map(|e| e.1 + GAP).sum::<f32>();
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
    if folds {
        bar = bar.child(switch(t, "unfold", "Dealias", "Correct velocities past the radar's limit", s.unfold, |s| s.unfold = !s.unfold).w(UNFOLD_W));
    }
    if s.national { bar } else { bar.child(tilt_stepper(s).w(TILT_W)) }
}

fn play_button(s: &State) -> El {
    let t = s.theme;
    let ready = s.can(Command::Play);
    let playing = s.is_on(Command::Play) == Some(true);
    let color = if ready { t.ink() } else { t.soft().alpha(0.5) };
    let icon = if playing {
        Shape::new().rounded_rect([1.5, 1.0, 3.2, 10.0], 1.0, color).rounded_rect([7.3, 1.0, 3.2, 10.0], 1.0, color)
    } else {
        Shape::new().fill(vec![[2.0, 0.8], [11.0, 6.0], [2.0, 11.2]], color)
    };
    row()
        .key("play")
        .role("button")
        .label(if playing { "Pause" } else if s.forecast.on { "Play the forecast" } else { "Play the past hour" })
        .disabled(!ready)
        .h(28.0)
        .items_center()
        .justify_center()
        .radius(8.0)
        .hover(t.tint(0.06))
        .press(t.tint(0.1))
        .focusable(true)
        .on_press(|s: &mut State, tx: &mut Tx| s.run(Command::Play, tx))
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
    let mut group = row().key("products").role("radiogroup").label(if s.is_split() { format!("Product in the {} half", s.focus().word()) } else { "Product".to_owned() }).padding(2.5).radius(8.0).fill(t.tint(0.05));
    for product in Product::ALL {
        let on = s.is_on(Command::Show(product)) == Some(true);
        let measured = s.can(Command::Show(product));
        group = group.child(
            row()
                .key(product.name())
                .role("radio")
                .label(product.name())
                .help(if measured { product.name().to_owned() } else { format!("{} isn\u{2019}t measured by airport radars", product.name()) })
                .checked(on)
                .disabled(!measured)
                .h(23.0)
                .px(8.0)
                .items_center()
                .radius(6.0)
                .fill(if on { t.chosen() } else { t.tint(0.0) })
                .hover(t.tint(if on || !measured { 0.0 } else { 0.04 }))
                .focusable(true)
                .on_press(move |s: &mut State| s.choose(product))
                .child(text(product.short_name()).font(CONTROL).color(if on { t.ink() } else if measured { t.soft() } else { t.soft().alpha(0.35) })),
        );
    }
    group
}

/// A product's scale, with a mark at the value under the pointer.
fn legend(s: &State, product: Product, value: Option<f32>) -> El {
    let t = s.theme;
    const STEPS: usize = 84;
    let (lo, hi) = product.range();
    let place = |value: f32| ((value - lo) / (hi - lo)).clamp(0.0, 1.0) * LEGEND_W;
    let mut bar = row().key("bar").absolute(0.0, 9.0).w(LEGEND_W).h(8.0).clip_rounded(4.0);
    for i in 0..STEPS {
        let [r, g, b, a] = product.color(lo + (i as f32 + 0.5) / STEPS as f32 * (hi - lo));
        bar = bar.child(el().w(LEGEND_W / STEPS as f32).h(8.0).fill(rgb([r, g, b]).alpha(a as f32 / 255.0)));
    }
    let mut scale = el().key("legend").inert().w(LEGEND_W).h(34.0).child(bar);
    for (at, tick) in product.ticks(s.units) {
        scale = scale.child(
            row()
                .key(format!("tick-{tick}"))
                .absolute(place(at) - 15.0, 20.0)
                .w(30.0)
                .justify_center()
                .child(text(tick).font(TICK).color(t.soft())),
        );
    }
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

fn probe(s: &State, product: Product) -> Option<Probe> {
    let at = s.camera.unproject(s.pointer?, s.size);
    let (metres, bearing) = geo::distance_bearing(s.site.at, at);
    let sweep = s.scan()?.sweeps[product.moment() as usize].as_ref().filter(|_| metres < RANGE_M)?;
    let [east, north] = s.motion_removed(product);
    let storm = (east as f64 * bearing.to_radians().sin() + north as f64 * bearing.to_radians().cos()) as f32;
    let value = sweep.sample(metres, bearing, s.unfold).map(|v| (v - storm) * product.per_unit());
    Some(Probe { value, metres, bearing, up_m: beam_m(s, at)? })
}

/// How high above sea level, in metres, the beam on show passes over a place, if it reaches there.
fn beam_m(s: &State, at: geo::Point) -> Option<f64> {
    let metres = geo::distance_bearing(s.site.at, at).0;
    // Either half's will do: they're scanned at the same tilt.
    let sweep = s.sweep().or(s.sweep_in(s.focus().across())).filter(|_| !s.national && !s.radar_hidden() && metres < RANGE_M)?;
    Some(sweep.beam_height_m(metres) + s.site.elevation_m as f64)
}

/// The national reflectivity under the pointer, and the nearest city.
fn national_probe(s: &State) -> Option<(Option<f32>, &'static str)> {
    let (mosaic, at) = (s.mosaic()?, s.camera.unproject(s.pointer?, s.size));
    crate::mosaic::covers(at).then(|| (mosaic.full.sample(at), nearest_city(at).name))
}

fn nearest_city(at: geo::Point) -> &'static geo::Place {
    const CITY: u32 = 40_000;
    let away = |p: &geo::Place| (p.at.x - at.x).hypot(p.at.y - at.y);
    PLACES.iter().take_while(|p| p.population >= CITY).min_by(|a, b| away(a).total_cmp(&away(b))).expect("some are embedded")
}

fn readout(s: &State) -> El {
    let unsure = s.product == Product::StormRelative && motion_unknown(s);
    let t = s.theme;
    let echo = |v: Option<f32>| v.map_or_else(|| "No echo".to_owned(), |v| s.shown_product().format(v, s.units));
    let (value, detail) = match (probe(s, s.product), s.sweep()) {
        _ if s.national => match (national_probe(s), s.mosaic()) {
            (Some((value, city)), _) => (echo(value), format!("Near {city}")),
            (None, Some(_)) => ("dBZ".to_owned(), "All radars".to_owned()),
            (None, None) => ("\u{2013}".to_owned(), "Waiting for radar".to_owned()),
        },
        (Some(p), _) if unsure => (echo(p.value), about(s, s.product)),
        (Some(p), _) => (echo(p.value), whereabouts(s, &p)),
        (None, Some(_)) => (s.product.unit(s.units).to_owned(), about(s, s.product)),
        (None, None) => ("\u{2013}".to_owned(), "Waiting for radar".to_owned()),
    };
    col()
        .key("readout")
        .w(128.0)
        .gap(1.0)
        .child(text(value).font(VALUE).color(t.ink()))
        .child(text(detail).font(SMALL).color(if unsure { t.amber() } else { t.soft() }).w_full().truncate())
}

/// A product on show takes off the storm's motion, and there's none to take: it's plain velocity.
fn motion_unknown(s: &State) -> bool {
    !s.national && s.products().contains(&Product::StormRelative) && s.storm_motion().is_none()
}

/// How far a probe is from the radar, which way, and how high the beam is there.
fn whereabouts(s: &State, p: &Probe) -> String {
    format!("{} {} \u{b7} {}", s.units.rough_distance(p.metres), geo::compass(p.bearing), s.units.height(p.up_m))
}

/// What to know about a product on show while the pointer is elsewhere.
fn about(s: &State, product: Product) -> String {
    match product {
        Product::Reflectivity => "Echo strength".to_owned(),
        Product::Velocity => if s.unfold || s.site.is_airport() { "Toward / away" } else { "As measured" }.to_owned(),
        Product::StormRelative => {
            let (name, [east, north]) = match s.storm_motion() {
                Some(Motion::Cell(v)) => (format!("Cell {}", s.cells.selected.as_deref().unwrap_or_default()), v),
                Some(Motion::Storm(v)) => ("Storm".to_owned(), v),
                Some(Motion::Nearest(v)) => ("Nearest".to_owned(), v),
                Some(Motion::Wind(v)) => ("Wind".to_owned(), v),
                None => return "Motion unknown".to_owned(),
            };
            let toward = geo::bearing(east as f64, north as f64);
            format!("{name} {} at {}", geo::compass(toward), s.units.wind(east.hypot(north) as f64))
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
    let another = s.can(Command::NextRadar);
    let next = row()
        .key("next-radar")
        .role("button")
        .label("See this spot from another radar")
        .w_full()
        .h(38.0)
        .px(16.0)
        .items_center()
        .hover(t.tint(0.05))
        .focusable(true)
        .on_press(|s: &mut State, tx: &mut Tx| {
            s.picker = None;
            s.run(Command::NextRadar, tx);
        })
        .child(text("See this spot from another radar").font(STRONG).color(t.ink()))
        .child(spacer())
        .child(text("B").font(SMALL).color(t.soft()));
    let panel = glass(t, col().w(PANEL_W).child(field).child(rule(t)).child(rows).children(another.then(|| rule(t))).children(another.then_some(next)))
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
        .label(format!("{} {}{}", site.id, site.name, if site.is_airport() { ", airport radar" } else { "" }))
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
        .child(text(if site.is_airport() { format!("{} \u{b7} Airport", site.id) } else { site.id.to_owned() }).font(SMALL).color(t.soft()))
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

const METRIC: Units = Units { distance: Distance::Kilometres, height: Height::Metres, wind: Wind::KilometresPerHour, temperature: Temperature::Celsius };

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
    ("stations", stations::scene),
    ("stations-past", |s| {
        stations::scene(s);
        stations::scene_past(s);
    }),
    ("stations-live", |s| s.layers.stations = true),
    ("sun", sun::scene),
    ("sun-light", |s| {
        sun::scene(s);
        s.theme = Theme::Light;
    }),
    ("sun-plain", sun::scene_plain),
    ("sun-ring", sun::scene_ring),
    ("sun-national", sun::scene_national),
    ("sun-national-light", |s| {
        sun::scene_national(s);
        s.theme = Theme::Light;
    }),
    ("sun-rising", sun::scene_sunrise),
    ("sun-alaska", sun::scene_alaska),
    ("sun-winter", sun::scene_winter),
    ("sun-overhead", sun::scene_overhead),
    ("sun-compare", |s| {
        sun::scene(s);
        s.toggle_compare();
    }),
    ("sun-storm", sun::scene_storm),
    ("sun-storm-light", |s| {
        sun::scene_storm(s);
        s.theme = Theme::Light;
    }),
    ("sun-crowded", sun::scene_crowded),
    ("tilt", |s| s.tilt = 1.8),
    ("names", |s| {
        s.size = [1280.0, 820.0];
        s.camera = geo::Camera::around(s.site.at, 80_000.0, s.size);
    }),
    ("names-light", |s| {
        s.size = [1280.0, 820.0];
        s.camera = geo::Camera::around(s.site.at, 80_000.0, s.size);
        s.theme = Theme::Light;
    }),
    ("here", |s| s.here = Some(geo::Point::from_lat_lon(36.53, -87.36))),
    ("national", |s| (s.national, s.camera) = (true, geo::country(s.size))),
    ("light", |s| s.theme = Theme::Light),
    // Look at these two with `--window settings`.
    ("settings", |_| rune::scene_window(settings::window())),
    ("settings-light", |s| {
        s.set_appearance(crate::theme::Appearance::Light);
        s.units = METRIC;
        rune::scene_window(settings::window());
    }),
    ("metric", |s| {
        example_rotation(s);
        (s.units, s.product) = (METRIC, Product::Velocity);
    }),
    ("measure", |s| {
        let to = geo::destination(s.site.at, 120_000.0, 118.0);
        s.measure = Some(crate::Measure { from: Some(s.site.at), to: Some(to), grip: None });
    }),
    ("streets", |s| scene_streets(s, Theme::Dark)),
    ("streets-white", |s| scene_streets(s, Theme::Light)),
    ("streets-satellite", |s| scene_streets(s, Theme::Satellite)),
    ("streets-close", |s| {
        scene_streets(s, Theme::Satellite);
        s.camera.zoom = 24.5;
    }),
    ("satellite-map", |s| s.theme = Theme::Satellite),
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
    ("clouds", crate::satellite::example),
    ("clouds-light", |s| {
        crate::satellite::example(s);
        s.theme = Theme::Light;
    }),
    ("clouds-visible", |s| crate::satellite::example_of(s, Clouds::Visible, false)),
    ("clouds-dusk", |s| crate::satellite::example_of(s, Clouds::Visible, true)),
    ("clouds-tops", |s| crate::satellite::example_of(s, Clouds::StormTops, true)),
    ("clouds-color", |s| crate::satellite::example_of(s, Clouds::TrueColor, true)),
    ("clouds-vapor", |s| {
        crate::satellite::example_of(s, Clouds::WaterVapor, false);
        s.layers_open = true;
    }),
    // The rest wait for the feed's own.
    ("satellite", |s| s.layers.satellite = true),
    ("satellite-visible", |s| (s.layers.satellite, s.layers.clouds) = (true, Clouds::Visible)),
    ("satellite-vapor", |s| (s.layers.satellite, s.layers.clouds) = (true, Clouds::WaterVapor)),
    ("satellite-tops", |s| (s.layers.satellite, s.layers.clouds) = (true, Clouds::StormTops)),
    ("satellite-color", |s| (s.layers.satellite, s.layers.clouds) = (true, Clouds::TrueColor)),
    ("satellite-national", |s| (s.layers.satellite, s.national, s.camera) = (true, true, geo::country(s.size))),
    ("compare", compare::scene),
    ("compare-light", |s| {
        compare::scene(s);
        s.theme = Theme::Light;
    }),
    ("compare-late", compare::scene_late),
    // Everything at once, which is where marks and cards would collide.
    ("busy", |s| {
        crate::satellite::example(s);
        section::scene(s);
        s.toggle_compare();
        s.layers.stations = true;
        s.show_example_cells();
    }),
    ("busy-rainfall", |s| {
        s.toggle_compare();
        s.site = geo::site("KJAX").expect("KJAX is embedded");
        stations::scene(s);
        crate::satellite::example(s);
        rainfall::scene(s, Source::Gauges, 1);
    }),
    ("nearby", scene_nearby),
    ("nearby-light", |s| {
        scene_nearby(s);
        s.theme = Theme::Light;
    }),
    ("nearby-none", |s| {
        s.camera.center = geo::Point::from_lat_lon(35.0, -60.0);
        s.size = [1280.0, 820.0];
        s.step_radar(1);
    }),
    ("cells", scene_cells),
    ("cells-light", |s| {
        scene_cells(s);
        s.theme = Theme::Light;
    }),
    ("cells-none", State::show_no_cells),
    ("cells-live", |s| s.layers.cells = true),
    ("section", section::scene),
    ("section-light", |s| {
        section::scene(s);
        (s.theme, s.product, s.list_open) = (Theme::Light, Product::StormRelative, true);
    }),
    ("section-live", |s| {
        let [a, b] = [250.0, 70.0].map(|bearing| geo::destination(s.site.at, 90_000.0, bearing));
        s.section = Some(crate::section::Section::between(a, b));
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
    ("airport", |s| s.site = geo::site("TTPA").expect("TTPA is embedded")),
    ("rainfall", |s| rainfall::scene(s, Source::Gauges, 1)),
    ("rainfall-light", |s| {
        rainfall::scene(s, Source::Gauges, 1);
        s.theme = Theme::Light;
    }),
    ("rainfall-old", |s| {
        rainfall::scene(s, Source::Radar, 9);
        (s.list_open, s.layers_open) = (true, true);
    }),
    // These two wait for the feed's own.
    ("rainfall-24", |s| s.show_rainfall(Period::Day)),
    ("rainfall-72", |s| {
        (s.national, s.camera) = (true, geo::country(s.size));
        s.show_rainfall(Period::ThreeDays);
    }),
    ("forecast", |s| forecast::scene(s, Field::Radar)),
    ("forecast-light", |s| {
        forecast::scene(s, Field::Radar);
        s.theme = Theme::Light;
    }),
    ("forecast-satellite", |s| {
        forecast::scene(s, Field::Radar);
        s.theme = Theme::Satellite;
    }),
    ("forecast-wind", |s| forecast::scene(s, Field::Wind)),
    ("forecast-pressure", |s| {
        forecast::scene(s, Field::Pressure);
        s.theme = Theme::Light;
    }),
    ("forecast-snow", |s| {
        forecast::scene(s, Field::Snowfall);
        s.layers_open = true;
    }),
    ("forecast-warned", forecast::scene_warned),
    ("forecast-warned-light", |s| {
        forecast::scene_warned(s);
        s.theme = Theme::Light;
    }),
    ("forecast-late", forecast::scene_late),
    ("forecast-world", forecast::scene_world),
    ("forecast-loading", forecast::scene_loading),
    ("forecast-offline", forecast::scene_offline),
    ("forecast-beside", |s| forecast::scene_beside(s, Field::Temperature)),
    ("forecast-beside-light", |s| {
        forecast::scene_beside(s, Field::Radar);
        s.theme = Theme::Light;
    }),
    ("forecast-beside-ended", forecast::scene_beside_ended),
    // These wait for the feed's own.
    ("forecast-live", |s| forecast::scene_live(s, "hrrr", Field::Radar, 7)),
    ("forecast-live-wind", |s| forecast::scene_live(s, "hrrr", Field::Wind, 7)),
    ("forecast-live-temperature", |s| forecast::scene_live(s, "hrrr", Field::Temperature, 7)),
    ("forecast-live-pressure", |s| forecast::scene_live(s, "hrrr", Field::Pressure, 7)),
    ("forecast-live-rain", |s| forecast::scene_live(s, "hrrr", Field::Precipitation, 16)),
    ("forecast-live-snow", |s| forecast::scene_live(s, "hrrr", Field::Snowfall, 16)),
    ("forecast-live-energy", |s| forecast::scene_live(s, "hrrr", Field::Cape, 7)),
    ("forecast-live-euro", |s| forecast::scene_live(s, "ifs", Field::Rate, 60)),
    ("forecast-live-gfs", |s| forecast::scene_live(s, "gfs", Field::Radar, 60)),
    ("forecast-live-rrfs", |s| forecast::scene_live(s, "rrfs", Field::Radar, 7)),
    ("forecast-live-beside", |s| forecast::scene_live_beside(s, ["hrrr", "gfs"], Field::Radar, 7)),
    ("forecast-live-beside-snow", |s| forecast::scene_live_beside(s, ["nbm", "gfs"], Field::Snowfall, 60)),
    ("forecast-live-beside-euro", |s| forecast::scene_live_beside(s, ["gfs", "ifs"], Field::Temperature, 120)),
    ("forecast-live-beside-ended", |s| forecast::scene_live_beside(s, ["rrfs", "gfs"], Field::Precipitation, 120)),
    ("forecast-live-blend", |s| forecast::scene_live(s, "nbm", Field::Snowfall, 60)),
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

/// Two steps along the radars that see northern Oklahoma.
fn scene_nearby(s: &mut State) {
    s.size = [1280.0, 820.0];
    s.camera = geo::Camera::around(geo::Point::from_lat_lon(36.4, -97.88), 150_000.0, s.size);
    s.step_radar(1);
    s.step_radar(1);
}

/// Every kind of alert, three of them at a saved place.
fn scene_watches(s: &mut State) {
    let home = Place { zones: vec!["GAC069".into()], ..Place::new("Home", geo::Point::from_lat_lon(31.45, -82.885)) };
    s.site = geo::site("KJAX").expect("KJAX is embedded");
    (s.warnings, s.warnings_link, s.staged) = (std::sync::Arc::new(crate::alerts::examples()), Link::Live, true);
    (s.places, s.list_open) = (vec![home], true);
}

/// Storm cells from a real outbreak, with the card open on one that has a tornado signature.
fn scene_cells(s: &mut State) {
    s.show_example_cells();
    (s.warnings_link, s.product) = (Link::Live, Product::StormRelative);
    s.cells.selected = Some("N0".into());
    s.size = [1280.0, 820.0];
    s.camera = geo::Camera::around(geo::destination(s.site.at, 60_000.0, 0.0), 160_000.0, s.size);
}

/// A made-up warned storm over a real town, close enough to read its streets.
fn scene_streets(s: &mut State, theme: Theme) {
    stage_storm(s, &[(-28.0, -6.0)]);
    let spot = rotation::Spot { ground_m: 28_000.0, bearing: 200.0 };
    let town = geo::destination(s.site.at, 35_000.0, 202.0);
    s.show_example(rotation::example(spot, jiff::Timestamp::now().as_millisecond()), geo::Camera { center: town, zoom: 22.6 });
    s.places = vec![Place::new("Home", geo::destination(town, 500.0, 60.0))];
    s.list_open = false;
    s.theme = theme;
}

/// A made-up storm southwest of the radar, with the rotation meter on its couplet.
fn example_rotation(s: &mut State) {
    let spot = rotation::Spot { ground_m: 62_000.0, bearing: 228.0 };
    let at = geo::destination(s.site.at, spot.ground_m, spot.bearing);
    s.show_example(rotation::example(spot, jiff::Timestamp::now().as_millisecond()), geo::Camera { center: at, zoom: 18.8 });
    s.product = Product::StormRelative;
    s.rotation = Some(rotation::Meter::at(at));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_town_steps_aside_for_a_mark_but_not_for_another_town() {
        let (room, stay) = ([0.0, 0.0, 80.0, 30.0], |_: f32| true);
        let mark = [40.0, 20.0, 60.0, 60.0];
        assert_eq!(dodge(room, 0..0, &[], stay), Some(0.0));
        assert_eq!(dodge(room, 0..1, &[mark], stay), Some(-10.5));
        // The nearer way is blocked, so it goes under.
        assert_eq!(dodge(room, 0..2, &[mark, [0.0, -8.0, 80.0, -4.0]], stay), None, "60 points down is too far to be the same place");
        assert_eq!(dodge(room, 0..2, &[[40.0, 9.0, 60.0, 29.0], [0.0, -8.0, 80.0, -4.0]], stay), Some(29.5));
        assert_eq!(dodge(room, 0..1, &[mark], |down| down > 0.0), None, "it would cross a warning\u{2019}s edge");
        assert_eq!(dodge(room, 0..0, &[mark], stay), None, "that's a town's room");
    }

    /// The app laid out with no window, and where each element with a key is.
    fn placed(size: [f32; 2], set: impl FnOnce(&mut State) + 'static) -> (rune::Runtime<State>, Vec<(String, [f32; 4])>) {
        let spec = rune::AppSpec::new("Doppler", (size[0], size[1]), State::new, view);
        let mut rt = rune::App::new(spec).keep_running().headless_runtime((size[0], size[1]), rune::Env::new(true, 1.0));
        rt.frame(0.0);
        rt.update(move |s, _| {
            set(s);
            s.size = size;
        });
        (1..6).for_each(|i| {
            rt.frame(i as f64 / 60.0);
        });
        let found = rt.elements().into_iter().filter_map(|e| Some((e.key?.to_string(), e.rect))).collect();
        (rt, found)
    }

    fn bounds(found: &[(String, [f32; 4])], key: &str) -> [f32; 4] {
        found.iter().find(|(k, _)| k == key).unwrap_or_else(|| panic!("no {key}")).1
    }

    #[test]
    fn the_warnings_button_stays_in_the_window() {
        let mut cut = Vec::new();
        for id in ["KTLX", "KJAX", "KDGX"] {
            let (_, found) = placed([920.0, 560.0], move |s| {
                scene_watches(s);
                crate::recovery::outage(s);
                scene_watches(s);
                (s.link, s.site) = (Link::Connecting, geo::site(id).unwrap());
            });
            let [x, _, w, _] = bounds(&found, "warnings");
            if x + w > 920.0 {
                cut.push(format!("{id}: {x:.0} to {:.0}", x + w));
            }
        }
        assert!(cut.is_empty(), "the window is 920 wide: {cut:?}");
    }

    #[test]
    fn a_cells_card_leaves_its_rotation_in_view() {
        let (rt, found) = placed([1280.0, 820.0], scene_cells);
        let cell = rt.state.selected_cell().expect("one is selected");
        let [x, y] = rt.state.camera.project(cell.rotation().expect("it rotates").at, rt.state.size);
        let [left, top, w, h] = bounds(&found, "cell-card");
        let hidden = (left..left + w).contains(&x) && (top..top + h).contains(&y);
        assert!(!hidden, "{}\u{2019}s rotation is at {x:.0},{y:.0}, under its card at {left:.0},{top:.0} {w:.0}x{h:.0}", cell.id);
    }

    /// A town has no dot, so its name is all that says which side of a warning it's on.
    #[test]
    fn a_towns_name_stays_on_its_side_of_a_warning() {
        let mut wrong = Vec::new();
        for (what, stations_on) in [("alone", false), ("with stations", true)] {
            for out in 0..12 {
                let (rt, found) = placed([1280.0, 820.0], move |s| {
                    if stations_on {
                        stations::scene(s);
                    }
                    stage_storm(s, &[(-28.0, -6.0)]);
                    (s.list_open, s.pointer) = (false, None);
                    s.camera.zoom -= out as f64 * 0.1;
                });
                let s = &rt.state;
                let warning = s.selected_warning().expect("it's selected");
                for (key, [_, y, _, h]) in &found {
                    let Some(place) = key.strip_prefix("place-").and_then(|i| PLACES.get(i.parse::<usize>().ok()?)) else { continue };
                    let [px, py] = s.camera.project(place.at, s.size);
                    let written = s.camera.unproject([px, y + h / 2.0], s.size);
                    if warning.contains(place.at) != warning.contains(written) {
                        let side = if warning.contains(place.at) { "inside, written outside" } else { "outside, written inside" };
                        wrong.push(format!("{what}, zoom -{:.1}: {} is {side}, {:.0} pt away", out as f64 * 0.1, place.name, y + h / 2.0 - py));
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }
}
