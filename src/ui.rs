//! The interface over the map: the radar's name, the warnings, and one bar of controls.

mod card;
mod cells;
mod compare;
mod dock;
mod fires;
mod forecast;
mod hurricanes;
mod icons;
mod menus;
mod nearby;
mod names;
mod phone;
mod picker;
mod places;
mod playing;
mod rainfall;
mod rows;
mod satellite;
mod scenes;
mod section;
mod side;
mod sounding;
mod stations;
mod streets;
mod sun;
mod top_bar;
mod warnings;
pub mod week;
mod widgets;

pub use cells::cell_at;
#[cfg(test)]
pub use dock::beam_m;
#[cfg(test)]
pub use satellite::about as about_clouds;
#[cfg(feature = "check")]
pub use compare::maps as map_alone;
pub use fires::{burned_at, fire_at};
pub use hurricanes::{cone_at, hurricane_at};
pub use phone::{go_back, is_on as on_a_phone, show_clear};
pub use places::place_at;
pub use scenes::SCENES;
pub use side::BUTTON;

use std::ops::Range;

use rune::tok::TextStyle;
use rune::{Anim, Color, Cursor, Cx, El, LineCap, ScrollSpec, Shape, Transition, Tx, canvas, col, effect, el, row, spacer, text, text_input};

use crate::alerts::{Kind, Warning};
use crate::command::Command;
use crate::compare::Side;
use crate::forecast::field::Field;
use crate::geo::{self, PLACES, RANGE_M, Site};
use crate::menus::Open;
use crate::palette::{Moment, Product};
use crate::places::Place;
use crate::rainfall::{Period, Source};
use crate::rotation::{self, NEAREST_M, REACH_M, Reading};
use crate::satellite::kind::Kind as Clouds;
use crate::motion::Motion;
use crate::theme::Theme;
use crate::track::{self, arrival_text};
use crate::units::{self, Distance, Height, Temperature, Units, Wind};
use crate::{History, Link, State, gpu, platform};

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
/// The room between panels side by side.
pub const BESIDE: f32 = 8.0;
const DOCK_W: f32 = 806.0;
const DOCK_H: f32 = 76.0;
const DOCK_PAD: f32 = 8.0;
const LEGEND_W: f32 = 190.0;
/// How far down the top bar's buttons reach, and about how far across those at the left do, without the radar's name and with it.
const TOP_H: f32 = 44.0;
const TOP_LEFT_W: [f32; 2] = [500.0, 760.0];
/// The narrowest the window goes, where the bar at the bottom just fits.
pub const LEAST_W: f32 = 836.0 + platform::BUTTONS_W;

fn rgb([r, g, b]: [u8; 3]) -> Color {
    Color::srgb((r as u32) << 16 | (g as u32) << 8 | b as u32)
}

/// How tall the bar at the bottom is.
fn dock_h(s: &State) -> f32 {
    match () {
        _ if phone::is_on() => phone::bottom_h(s),
        _ if s.forecast.on => forecast::H,
        _ => DOCK_H,
    }
}

/// What to ask for on the map, by mouse or by finger.
pub fn press(click: &'static str, tap: &'static str) -> &'static str {
    if phone::is_on() { tap } else { click }
}

/// How near to a mark counts as on it. A fingertip hides what it's aimed at.
pub fn reach(points: f32) -> f32 {
    if phone::is_on() { points.max(24.0) } else { points }
}

/// How much larger small print is on a phone, and with it the room it's given.
fn grown() -> f32 {
    if phone::is_on() { phone::grown() } else { 1.0 }
}

fn sized(style: TextStyle) -> TextStyle {
    TextStyle { size: style.size * grown(), ..style }
}

/// The surface every control sits on.
fn glass(t: Theme, content: El) -> El {
    // Clear enough to look like glass, and solid enough to read small print on over the strongest echoes. Blurring what's behind
    // draws the screen in two goes, which costs a phone battery and which a Pixel 10's driver can get wrong.
    let content = if phone::is_on() { content.fill(t.surface().alpha(0.95)) } else { content.fill(t.surface().alpha(0.88)).backdrop_blur(22.0) };
    content.border(1.0, t.tint(0.08)).radius(13.0).shadow(8.0, 28.0, t.shadow())
}

/// Keeps drags, scrolls and hovers on a surface from reaching the map under it.
fn solid(surface: El) -> El {
    // A finger going up or down on it scrolls whatever list is there.
    surface.touch_drag_axis(true).on_drag(|_: &mut State, _, _| {}).on_pointer_move_local(|s: &mut State, _, _| s.forget_pointer())
}

fn dot(size: f32, color: Color) -> El {
    el().size(size, size).radius(size / 2.0).fill(color)
}

/// A group to choose one from. Fill it with [`segment`]s.
fn segments(t: Theme, key: &'static str, label: impl Into<String>) -> El {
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
    crate::prefs::follow_system(s, cx);
    platform::hear_drawing(cx.render_tier());
    if phone::is_on() {
        return phone::view(s, cx);
    }
    let t = s.theme;
    let mut root = el().w_full().h_full().fill(t.water()).on_layout(State::on_resize).child(compare::maps(s));
    // Coming back from System Settings, say.
    root = root.on_window_focus(|s: &mut State, focused, _: &mut Tx| if focused { s.check_alerts() });
    root = root.child(streets::credits(s)).children(layer_notes(s)).child(top_bar::view(s, cx)).child(dock::view(s));
    if let Some(header) = forecast::run_header(s) {
        root = root.child(header);
    }
    if let Some(panel) = section::panel(s) {
        root = root.child(panel);
    }
    if let Some(panel) = sounding::panel(s) {
        root = root.child(panel);
    }
    if s.list_open {
        root = root.child(warnings::panel(s));
    }
    root = root.child(side::column(s)).children(side::open(s));
    if let Some(card) = forecast::credit_card(s) {
        root = root.child(card);
    }
    if let Some(card) = sun::card(s) {
        root = root.child(card);
    }
    if let Some(round) = s.nearby_card() {
        root = root.children(nearby::card(s, round));
    }
    root = root.children(side::card(s));
    if let Some(notice) = s.notice() {
        root = root.child(notice_pill(s, notice));
    }
    if s.picker.is_some() {
        root = root.child(picker::panel(s, cx));
    }
    root
}

// ---- the map

/// The map and everything placed by its camera: all of it, or one half while it's split. `s.size` is
/// this element's, not the window's. The halves differ only in their echoes or forecasts, in which one says what
/// needs saying once, and in where the pointer is, so nothing else here asks which `side` this is.
fn ground(s: &State, side: Side) -> El {
    let mut ground = el().key("ground").w_full().h_full().child(map(s, side)).child(section::line(s)).child(labels(s, side)).child(sounding::mark(s));
    if s.speaks(side) {
        ground = ground.child(measure_pill(s)).child(rotation_card(s)).child(cells::card(s)).child(fires::card(s)).child(hurricanes::card(s));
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
        let line = text(words).font(sized(SMALL)).color(if doubtful { t.amber() } else { t.soft() });
        let place = row().key(key).role("status").px(11.0).items_center();
        let place = if phone::is_on() { place.min_h(NOTE_H - 6.0).py(4.0).max_w(phone::note_w()).child(line.shrink().min_w(0.0).wrap()) } else { place.h(NOTE_H - 6.0).child(line) };
        (glass(t, place).radius(13.0).inert(), NOTE_H)
    };
    // By themselves the clouds have the bar for this.
    let clouds = (!s.is_satellite_view()).then_some(s);
    let key = clouds.and_then(satellite::key).map(|key| (key.inert(), satellite::KEY_H + 6.0));
    let notes = [hurricanes::list(s), hurricanes::note(s).map(|n| line("hurricanes", n)), cells::note(s).map(|n| line("cells", n)), key, clouds.and_then(satellite::note).map(|n| line("satellite", n)), stations.map(|n| line("stations", n)), fires::note(s, crate::recovery::now_ms()).map(|n| line("fires", n)), streets::note(s).map(|n| line("streets", n))];
    let ahead = forecast::map_notes(s).into_iter().zip(["forecast-warnings", "forecast-area"]).map(|(words, key)| line(key, (words, false)));
    ahead.chain(notes.into_iter().flatten()).collect()
}

/// Where a stack of cards `height` tall goes above the dock at the left.
fn above_dock(s: &State, height: f32) -> f32 {
    (s.window[1] - dock_h(s) - 2.0 * MARGIN - 2.0 - height).max(56.0)
}

/// How tall a panel beside the buttons may be: down to the dock.
fn side_h(s: &State) -> f32 {
    s.window[1] - side::TOP - dock_h(s) - 2.0 * MARGIN
}

/// How far to move the map so that a warning chosen in the list is in the part the list leaves clear.
pub fn clear_of_list(s: &State) -> [f32; 2] {
    if phone::is_on() { phone::clear_of_sheet(s) } else { [(side::left(s) - BESIDE - PANEL_W - s.window[0]) / 2.0, 0.0] }
}

/// The right edge of what opens beside the warnings list.
fn beside_list(s: &State) -> f32 {
    // A phone's buttons are out of the way of what opens.
    let edge = if phone::is_on() { s.window[0] - MARGIN } else { side::left(s) - BESIDE };
    edge - if s.list_open { PANEL_W + BESIDE } else { 0.0 }
}

/// The right edge of what goes beside the warnings list, the saved places or a week, and a sounding.
fn beside_panels(s: &State) -> f32 {
    let right = beside_list(s) - if s.has_side_panel() { PANEL_W + BESIDE } else { 0.0 };
    sounding::left(s).map_or(right, |left| right.min(left - BESIDE))
}

/// Where the panels at the right start, if there are any.
fn panels_from(s: &State) -> Option<f32> {
    Some(beside_panels(s)).filter(|from| !phone::is_on() && *from < side::left(s) - BESIDE)
}

fn dock_left(s: &State) -> f32 {
    ((s.window[0] - DOCK_W) / 2.0).max(MARGIN)
}

/// How much of the corner above the dock the layers' notes take.
fn notes_h(s: &State) -> f32 {
    notes(s).iter().map(|n| n.1).sum()
}

fn layer_notes(s: &State) -> Option<El> {
    let left = side::corner(s, NOTES_W)?;
    let (notes, heights): (Vec<El>, Vec<f32>) = notes(s).into_iter().unzip();
    let top = above_dock(s, heights.iter().sum::<f32>() - 6.0);
    Some(col().key("layer-notes").absolute(left, top).frame_motion(Anim::INSTANT).gap(6.0).items_start().children(notes))
}

fn map(s: &State, side: Side) -> El {
    let over_mark = s.pointer.is_some_and(|at| place_at(s, at).is_some() || cell_at(s, at).is_some() || fire_at(s, at).is_some() || hurricane_at(s, at).is_some());
    let cursor = match (s.measuring_cursor(), s.hovered_site) {
        _ if s.is_picking() || s.is_picking_week() || s.soundings.on.is_some() => Cursor::Crosshair,
        (Some(cursor), _) => cursor,
        (None, None) if over_mark => Cursor::Pointer,
        (None, Some(_)) => Cursor::Pointer,
        (None, None) => Cursor::Default,
    };
    let map = effect(side.pick(gpu::MAP, gpu::MAP_RIGHT))
        .key("map")
        .label(if s.is_split() { compare::name(s, side) } else if s.forecast.on { "Forecast map".to_owned() } else if s.is_satellite_view() { "Satellite map".to_owned() } else { "Radar map".to_owned() })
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
        });
    // A finger can't point, so it's held where the amount is wanted.
    if phone::is_on() { map.on_long_press(|s: &mut State, e, _: &mut Tx| s.pointer = Some([e.x, e.y])) } else { map }
}

/// What controls hide of the map, as left, top, right and bottom. The halves share one answer, so
/// that a name shows in both or in neither.
fn covered(s: &State) -> Vec<[f32; 4]> {
    if phone::is_on() {
        return phone::covered(s);
    }
    let strip = [0.0, 0.0, s.size[0], TOP_H];
    let left = TOP_LEFT_W[top_bar::names_radar(s) as usize];
    let mut hidden = match s.is_split() {
        true => vec![strip, compare::HEADER],
        // Until it's laid out, the warnings' button could be anywhere.
        false if s.warnings_at <= left => vec![strip],
        false => vec![[0.0, 0.0, left, TOP_H], [s.warnings_at, 0.0, s.size[0], TOP_H]],
    };
    // In a split map that's in the right half.
    let [from, top, to, bottom] = side::room(s);
    let half = if s.is_split() { s.size[0] } else { 0.0 };
    hidden.push([from - half, top, to - half, bottom]);
    hidden.extend(streets::credits_room(s));
    hidden
}

/// The highest a card on the map may go.
fn clear_top(s: &State) -> f32 {
    if phone::is_on() {
        return phone::top_h(s) + 6.0 + if s.is_split() { compare::HEADER[3] - compare::HEADER[1] } else { 0.0 };
    }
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
    let spot = s.nearby_card().map(|n| n.ground).or(s.soundings.on.as_ref().and_then(|on| on.at));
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
    layer = layer.child(hurricanes::marks(s, &mut taken));
    layer = layer.child(cells::names(s, &mut taken));
    layer = layer.child(fires::names(s, &mut taken));
    let (plots, station_card) = stations::plots(s, &mut taken);
    layer = layer.child(plots);
    let detail = s.detailed_ground();
    layer = if detail.streets_cover && s.camera.zoom >= streets::NUMBERS_FROM { layer.child(streets::numbers(s, &detail, &mut taken)) } else { layer.child(names::shields(s, &mut taken)) };
    // However many marks there are, towns get their share.
    let marks = pins..taken.len();
    let most = marks.end + MOST;
    let alerts: Vec<&Warning> = s.warnings.list.iter().filter(|w| w.kind.is_urgent() && in_sight(s, w)).collect();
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
    const CLEAR: f32 = 14.0;
    let [w, h] = [220.0, 44.0].map(|side: f32| side * grown());
    let (t, layer) = (s.theme, el().key("measured").inert());
    let Some((from, to)) = s.measured() else { return layer };
    let ([_, from_y], [x, y]) = (s.camera.project(from, s.size), s.camera.project(to, s.size));
    let (metres, bearing) = geo::distance_bearing(from, to);
    if metres < 1.0 || !card::on_map(s, [x, y]) {
        return layer;
    }
    let mut detail = format!("{} {:.0}\u{b0}", geo::compass(bearing), bearing.round() % 360.0);
    if let Some(up) = dock::beam_m(s, to) {
        detail += &format!(" \u{b7} Beam {}", s.units.height(up));
    }
    let top = if y >= from_y { y + CLEAR } else { y - CLEAR - h };
    let [highest, lowest] = card::heights(s, h);
    let place = [(x - w / 2.0).clamp(0.0, card::furthest(s, w)), top.clamp(highest, lowest)];
    let words = col()
        .role("status")
        .h(h)
        .px(12.0)
        .items_center()
        .justify_center()
        .child(text(s.units.distance(metres)).font(sized(VALUE)).color(t.ink()))
        .child(text(detail).font(sized(SMALL)).color(t.soft()));
    card::put(t, layer, place, w, words)
}

/// What the rotation meter found, clear of its marks.
fn rotation_card(s: &State) -> El {
    const CLEAR: f32 = 20.0;
    let w = 250.0 * grown();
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
    let left = (x - w / 2.0).clamp(0.0, card::furthest(s, w));
    card::put(t, layer, [left, top], w, card::words(t, title, lines))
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

// ---- what they share

/// Where the top bar's content starts, clear of the window's own buttons.
fn lead(cx: &Cx<State>) -> f32 {
    cx.titlebar_inset().max(0.0) + MARGIN
}

/// A switch, as part of a control that says what it's for.
fn knob(t: Theme, on: bool) -> El {
    const W: f32 = 26.0;
    const D: f32 = 11.0;
    let left = if on { W - D - 2.0 } else { 2.0 };
    let knob = el().absolute(left, 2.0).size(D, D).radius(D / 2.0).fill(Color::srgb(0xffffff));
    el().size(W, D + 4.0).radius(D / 2.0 + 2.0).fill(if on { t.accent() } else { t.tint(0.2) }).child(knob)
}

fn notice_pill(s: &State, notice: &'static str) -> El {
    let t = s.theme;
    let words = text(notice).font(sized(BODY)).color(t.ink());
    // A phone's screen is narrower than some of these.
    let words = if phone::is_on() { row().px(15.0).py(8.0).max_w(s.window[0] - 2.0 * MARGIN).child(words.wrap()) } else { row().px(15.0).h(34.0).child(words) };
    let pill = glass(t, words.role("status").items_center()).radius(17.0);
    row().key("notice").absolute(0.0, clear_top(s) + 2.0 + forecast::run_header_h(s)).w_full().justify_center().inert().child(pill)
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

fn heading(t: Theme, name: &'static str) -> El {
    text(name).key(name).role("heading").font(CONTROL).color(t.soft()).px(10.0).pt(8.0).pb(3.0)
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

    /// A spot so far along what sets how solid the clouds are.
    fn along(rt: &rune::Runtime<State>, share: f32) -> [f32; 2] {
        let found: Vec<_> = rt.elements().into_iter().filter_map(|e| Some((e.key?.to_string(), e.rect))).collect();
        let [x, y, w, h] = bounds(&found, "cloud-solidity");
        [x + w * share, y + h / 2.0]
    }

    #[test]
    fn clouds_thin_as_the_mouse_drags_and_stay_the_same_picture() {
        for under_radar in [false, true] {
            let (mut rt, _) = placed([1280.0, 820.0], move |s| {
                crate::satellite::example(s);
                if !under_radar {
                    s.show_satellite();
                }
                s.open = Some(if under_radar { Open::Layers } else { Open::Fields });
            });
            let picture = std::sync::Arc::as_ptr(rt.state.shown_clouds().unwrap().picture);
            assert_eq!(rt.state.layers.cloud_solidity, 100);
            let [[x, y], [middle, _], [left, _]] = [1.0, 0.5, 0.0].map(|share| along(&rt, share));
            rt.pointer_move(x - 2.0, y);
            rt.pointer_down(x - 2.0, y);
            assert_eq!(rt.state.layers.cloud_solidity, 100);
            for (to, solidity) in [(middle, 60), (left - 300.0, 20)] {
                rt.pointer_move(to, y);
                rt.frame(0.2);
                assert_eq!(rt.state.layers.cloud_solidity, solidity, "while it's still held");
            }
            rt.pointer_up(left - 300.0, y);
            rt.frame(0.3);
            assert!(!rt.state.clouds_held);
            assert_eq!(std::sync::Arc::as_ptr(rt.state.shown_clouds().unwrap().picture), picture);
        }
    }

    /// The phone's layout for as long as a test runs, whether or not it passes.
    struct Phone;

    impl Drop for Phone {
        fn drop(&mut self) {
            phone::PRETEND.set(false);
        }
    }

    /// Words and pictures as much as the buttons, and never the map behind.
    #[test]
    fn a_finger_anywhere_on_a_sheet_scrolls_it() {
        use rune::TouchPhase::{Cancelled, Moved, Started};
        phone::PRETEND.set(true);
        let _phone = Phone;
        let (mut scrolled, mut stuck) = (Vec::new(), Vec::new());
        for (name, set) in phone::SCENES {
            let (mut rt, found) = placed([411.0, 918.0], *set);
            // Some have room for everything.
            let far = |rt: &rune::Runtime<State>| rt.scroll_offset_f64("sheet-list").map(|(_, down)| down);
            if rt.scroll_max_f64("sheet-list").is_none_or(|(_, most)| most < 40.0) {
                continue;
            }
            scrolled.push(*name);
            let ([x, y, w, h], map) = (bounds(&found, "sheet-list"), rt.state.camera.center);
            let spots = [0.06, 0.2, 0.35, 0.5, 0.65, 0.8, 0.94].into_iter().flat_map(|down| [0.1, 0.5, 0.9].map(|across| [x + w * across, y + h * down]));
            // These two are read by sliding a finger over them, and have room beside them to scroll by.
            let reads = |[x, y]: [f32; 2]| found.iter().any(|(key, [left, top, w, h])| ["scrubber", "sounding-diagram"].contains(&key.as_str()) && (*left..left + w).contains(&x) && (*top..top + h).contains(&y));
            for (i, [x, y]) in spots.filter(|spot| !reads(*spot)).enumerate() {
                let now = 1.0 + i as f64;
                rt.touch(1, Started, x, y, now);
                for step in 1..=4 {
                    rt.touch(1, Moved, x, y - 10.0 * step as f32, now + step as f64 / 60.0);
                    rt.frame(now + step as f64 / 60.0);
                }
                if far(&rt) < Some(20.0) {
                    stuck.push(format!("{name} at {x:.0}, {y:.0}"));
                }
                // Back to where it was, for the next.
                rt.touch(1, Moved, x, y, now + 0.2);
                rt.frame(now + 0.2);
                rt.touch(1, Cancelled, x, y, now + 0.3);
                (0..30).for_each(|k| {
                    rt.frame(now + 0.3 + k as f64 / 60.0);
                });
                assert!(far(&rt) < Some(1.0), "{name}: {:?}", far(&rt));
            }
            assert_eq!(rt.state.camera.center, map, "{name}: the map stays where it is");
        }
        assert!(stuck.is_empty(), "{} stuck: {stuck:#?}", stuck.len());
        assert!(["phone-week-day", "phone-layers", "phone-warnings"].iter().all(|name| scrolled.contains(name)), "{scrolled:?}");
    }

    #[test]
    fn a_finger_sets_how_solid_the_clouds_are_and_the_sheet_gives_way_only_meanwhile() {
        use rune::TouchPhase::{Ended, Moved, Started};
        phone::PRETEND.set(true);
        let _phone = Phone;
        let shown = |rt: &rune::Runtime<State>, key: &str| rt.elements().iter().find(|e| e.key.as_deref() == Some(key)).unwrap().opacity;
        for (size, menu) in [([411.0, 918.0], Open::Fields), ([411.0, 918.0], Open::Layers), ([918.0, 411.0], Open::Fields), ([360.0, 780.0], Open::Layers)] {
            let opened = || {
                let set = move |s: &mut State| {
                    crate::satellite::example(s);
                    if menu == Open::Fields {
                        s.show_satellite();
                    }
                    s.open = Some(menu);
                };
                placed(size, set).0
            };
            // On its way up the list.
            let mut rt = opened();
            let [x, y] = along(&rt, 0.3);
            rt.touch(1, Started, x, y, 1.0);
            for (i, down) in [2.0, 5.0, 9.0, 16.0, 40.0].into_iter().enumerate() {
                let now = 1.01 + i as f64 / 60.0;
                rt.touch(1, Moved, x + down / 20.0, y - down, now);
                rt.frame(now);
            }
            assert_eq!((rt.state.layers.cloud_solidity, rt.state.clouds_held), (100, false), "a finger that scrolls changes nothing");
            rt.touch(1, Ended, x + 2.0, y - 40.0, 1.1);
            rt.frame(1.1);
            assert_eq!((rt.state.layers.cloud_solidity, rt.state.clouds_held), (100, false));

            let mut rt = opened();
            let ([x, y], [to, _]) = (along(&rt, 0.9), along(&rt, 0.5));
            rt.touch(3, Started, x, y, 3.0);
            assert_eq!((rt.state.layers.cloud_solidity, rt.state.clouds_held), (100, false));
            rt.touch(3, Moved, to, y + 3.0, 3.1);
            rt.frame(3.1);
            assert_eq!((rt.state.layers.cloud_solidity, rt.state.clouds_held), (60, true), "{size:?}");
            assert_eq!(along(&rt, 0.5), [to, y], "it stays under the finger");
            assert_eq!((shown(&rt, "close"), shown(&rt, "cloud-solidity")), (0.0, 1.0));
            rt.touch(3, Ended, to, y, 3.2);
            rt.frame(3.2);
            assert_eq!((rt.state.layers.cloud_solidity, rt.state.clouds_held, rt.state.open), (60, false, Some(menu)));
            assert_eq!(shown(&rt, "close"), 1.0);
            rt.update(|s, _| s.layers.cloud_solidity = 100);
            rt.frame(3.4);
            // A second finger, to pinch the map that now shows, ends the drag but not what it set.
            rt.touch(5, Started, x, y, 3.5);
            rt.touch(5, Moved, to, y, 3.6);
            rt.frame(3.6);
            let [there, up] = if size[0] > size[1] { [200.0, 230.0] } else { [120.0, 6.0] };
            rt.touch(6, Started, there, up, 3.7);
            rt.touch(6, Moved, there + 30.0, up + 4.0, 3.75);
            rt.frame(3.75);
            rt.touch(6, Ended, there + 30.0, up + 4.0, 3.8);
            rt.touch(5, Ended, to, y, 3.8);
            rt.frame(3.8);
            assert_eq!((rt.state.layers.cloud_solidity, rt.state.clouds_held), (60, false), "{size:?}");
            // Something else can put the sheet away meanwhile.
            rt.touch(4, Started, to, y, 4.0);
            rt.touch(4, Moved, x, y, 4.1);
            rt.frame(4.1);
            assert!(rt.state.clouds_held, "{size:?}");
            rt.update(|s, _| s.open = None);
            (0..3).for_each(|i| {
                rt.frame(4.2 + i as f64 / 60.0);
            });
            assert!(!rt.state.clouds_held, "the next sheet would be out of sight");
        }
    }

    #[test]
    fn the_scale_thins_as_the_clouds_do() {
        let mut s = State::new();
        let whole = satellite::shade(&s, -40.0);
        s.layers.set_cloud_share(0.0);
        let thin = satellite::shade(&s, -40.0);
        assert!((thin.a - whole.a * s.layers.cloud_opacity()).abs() < 1e-6 && thin.a > 0.0);
        assert_eq!((thin.r, thin.g, thin.b), (whole.r, whole.g, whole.b));
    }

    /// Every kind that stands out, and a windy day's others.
    fn many_warnings(s: &mut State) {
        scenes::watches(s);
        crate::recovery::outage(s);
        scenes::watches(s);
        let mut all: Vec<_> = s.warnings.list.to_vec();
        warnings::scene(s);
        let gale = s.warnings.list.iter().find(|w| w.event == "Gale Warning").unwrap().clone();
        all.extend((0..175).map(|i| crate::alerts::Warning { key: format!("KAKQ.GL.W.{i:04}"), ..gale.clone() }));
        s.warnings.stage(all);
    }

    #[test]
    fn the_warnings_button_stays_in_the_window() {
        let mut cut = Vec::new();
        for id in ["KTLX", "KJAX", "KDGX"] {
            let (_, found) = placed([920.0, 560.0], move |s| {
                many_warnings(s);
                (s.radar.link, s.site, s.national) = (Link::Connecting, geo::site(id).unwrap(), false);
            });
            let [x, _, w, _] = bounds(&found, "warnings");
            if x + w > 920.0 {
                cut.push(format!("{id}: {x:.0} to {:.0}", x + w));
            }
        }
        assert!(cut.is_empty(), "the window is 920 wide: {cut:?}");
    }

    /// The names of the views and the radar's as they're drawn, against the room they have.
    #[test]
    fn the_four_views_the_radar_and_the_warnings_fit_in_the_smallest_window() {
        // Where a Mac and Windows have the window's own buttons.
        fit_between(920.0, 84.0, 0.0);
        fit_between(974.0, 0.0, 138.0);
    }

    fn fit_between(width: f32, leading: f32, trailing: f32) {
        let views = [State::show_radar as fn(&mut State), State::show_satellite, |s| s.show_rainfall(crate::rainfall::Period::Day), State::show_forecast];
        for (view, show) in views.into_iter().enumerate() {
            for (radar, link) in [("KIND", Link::Live), ("TADW", Link::Live), ("TADW", Link::Offline)] {
                let (mut rt, _) = placed([width, 560.0], move |s| {
                    many_warnings(s);
                    s.follow(geo::site(radar).unwrap());
                    s.radar.link = link;
                    show(s);
                });
                rt.set_titlebar_inset(leading);
                let mut buttons = rune::ChromeInsets::default();
                (buttons.leading, buttons.trailing, buttons.height) = (leading, trailing, 52.0);
                rt.set_chrome_insets(buttons);
                (6..10).for_each(|i| {
                    rt.frame(i as f64 / 60.0);
                });
                let found: Vec<_> = rt.elements().into_iter().filter_map(|e| Some((e.key?.to_string(), e.rect))).collect();
                let across = |key: &str| {
                    let [x, _, w, _] = bounds(&found, key);
                    [x, x + w]
                };
                let seen = format!("{width} wide, view {view}, {radar}, {link:?}");
                let views = ["Radar", "Satellite", "Rainfall", "Forecast"].map(across);
                let radar = found.iter().any(|(key, _)| key == "site").then(|| across("site"));
                assert_eq!(radar.is_some(), view == 0 || view == 2, "{seen}: only these are of a radar");
                let line: Vec<_> = views.into_iter().chain(radar).chain([across("warnings")]).collect();
                assert!(line[0][0] >= leading && line.windows(2).all(|pair| pair[0][1] <= pair[1][0] + 0.5) && line.last().unwrap()[1] <= width - trailing - MARGIN + 0.5, "{seen}: {line:?}");
                assert!(views.iter().all(|[from, to]| to - from >= 80.0), "{seen}: {views:?}");
                let side = bounds(&found, "side");
                assert!(["week", "layers", "go-to", "more"].map(across) == [[side[0], side[0] + side[2]]; 4] && side[0] + side[2] <= width - MARGIN, "{seen}: {side:?}");
                assert!(radar.is_none_or(|[from, to]| to - from >= 80.0), "{seen}: it can still be read, if not all of it. {radar:?}");
            }
        }
    }

    #[test]
    fn a_click_opens_whats_behind_each_button_and_another_puts_it_away() {
        for (key, what) in [("week", Open::Week), ("layers", Open::Layers), ("go-to", Open::GoTo), ("more", Open::More), ("shows", Open::Fields), ("time", Open::Pace)] {
            let (mut rt, _) = placed([920.0, 560.0], |s| {
                crate::satellite::example_of(s, Clouds::Infrared, false);
                s.show_satellite();
            });
            for (turn, open) in [(1.0, Some(what)), (2.0, None)] {
                rt.click(key);
                (0..4).for_each(|i| {
                    rt.frame(turn + i as f64 / 60.0);
                });
                assert_eq!(rt.state.open, open, "{key}");
            }
        }
    }

    #[test]
    fn everything_in_the_satellites_bar_fits_and_ends_at_its_right() {
        for kind in Clouds::ALL {
            let (_, found) = placed([920.0, 560.0], move |s| {
                crate::satellite::example_of(s, kind, false);
                s.show_satellite();
            });
            let edges = |key: &str| {
                let [x, y, w, h] = bounds(&found, key);
                [x, y, x + w, y + h]
            };
            let (bar, track, time, shows, about) = (edges("dock-surface"), edges("scrubber"), edges("time"), edges("shows"), edges("about-clouds"));
            assert!(time[2] <= track[0] && shows[2] <= about[0] && shows[0] == bar[0] + DOCK_PAD, "{kind:?}: {track:?} {time:?} {shows:?} {about:?}");
            assert!((bar[2] - track[2] - DOCK_PAD).abs() < 1.0 && about[2] <= track[2] + 0.5, "{kind:?}: {bar:?} {track:?} {about:?}");
            assert!(about[3] <= bar[3], "{kind:?}: {about:?}");
        }
    }

    /// Whatever is chosen from, the warnings' button and list stay in sight.
    #[test]
    fn nothing_that_opens_covers_the_warnings() {
        let sizes = [[920.0, 560.0], [1280.0, 820.0]];
        let opens = [Open::Layers, Open::GoTo, Open::More, Open::Places, Open::Week, Open::Pace, Open::Fields, Open::Models];
        let views = [State::show_radar as fn(&mut State), State::show_satellite, State::show_forecast];
        for ((size, open), show) in sizes.into_iter().flat_map(|size| opens.map(|open| (size, open))).flat_map(|open| views.map(|show| (open, show))) {
            let (rt, found) = placed(size, move |s| {
                scenes::watches(s);
                show(s);
                if open == Open::Week {
                    crate::week::example::show_day(s, 3);
                }
                s.open = Some(open);
            });
            let key = match open {
                Open::Layers => "layers-panel",
                Open::GoTo => "go-to-panel",
                Open::More => "more-panel",
                Open::Places => "places-panel",
                Open::Week => "week-panel",
                Open::Pace => "pace-card",
                Open::Fields => "shows-card",
                _ if !rt.state.forecast.on => continue,
                _ => "models-card",
            };
            let edges = |key: &str| {
                let [x, y, w, h] = bounds(&found, key);
                [x, y, x + w, y + h]
            };
            let (card, dock) = (edges(key), edges("dock-surface"));
            assert!(!overlap(card, edges("warnings")) && !overlap(card, edges("warning-panel")), "{open:?} at {card:?} in {size:?}");
            assert!(!overlap(card, edges("side")), "{open:?} at {card:?} in {size:?}: the way to the others stays in sight");
            assert!(card[0] >= 0.0 && card[1] >= 0.0 && card[2] <= size[0] && !overlap(card, dock), "{open:?} at {card:?} in {size:?}");
        }
    }

    #[test]
    fn choosing_a_run_fits_in_any_window_and_leaves_the_warnings_in_sight() {
        type Scene = (&'static str, fn(&mut State));
        let scenes: [Scene; 5] = [("list", forecast::scene_list), ("older", forecast::scene_older), ("playing", forecast::scene_playing), ("missing", forecast::scene_missing), ("total", forecast::scene_total)];
        for size in [[920.0, 560.0], [1280.0, 820.0]] {
            for (what, scene) in scenes {
                for warned in [false, true] {
                    let (rt, found) = placed(size, move |s| {
                        if warned {
                            scenes::watches(s);
                        }
                        scene(s);
                        s.list_open = warned;
                    });
                    let edges = |key: &str| {
                        let [x, y, w, h] = bounds(&found, key);
                        [x, y, x + w, y + h]
                    };
                    let seen = format!("{what} at {size:?}, warned: {warned}");
                    if rt.state.is_open(Open::Models) {
                        let (card, part) = (edges("models-card"), edges("run"));
                        assert!(card[1] >= TOP_H && !overlap(card, edges("dock-surface")) && part[1] >= card[1] && part[2] <= card[2], "{seen}: {part:?} in {card:?}");
                        assert!(!warned || !overlap(card, edges("warning-panel")) && edges("warning-panel")[3] - edges("warning-panel")[1] > 100.0, "{seen}");
                    }
                    if rt.state.forecast.chosen_run().is_some() {
                        let header = edges("run-header");
                        assert!(header[0] >= 0.0 && header[2] <= size[0] && !overlap(header, edges("warnings")), "{seen}: {header:?}");
                        assert!(!warned || !overlap(header, edges("warning-panel")), "{seen}: {header:?}");
                        let (model, time, back) = (edges("model"), edges("time"), edges("run-newest"));
                        assert!(model[2] <= time[0] && time[2] <= back[0] && back[2] - back[0] > 60.0 && back[2] <= edges("strip")[2], "{seen}: {model:?}, {time:?}, {back:?}");
                    }
                }
            }
        }
    }

    /// Rain and snow have the longest legend, which leaves the least room beside it.
    #[test]
    fn what_a_forecast_says_beside_its_colours_stays_clear_of_the_timeline_and_in_the_bar() {
        let mut out = Vec::new();
        for (model, field) in crate::forecast::MODELS.iter().flat_map(|model| model.fields().iter().map(|field| (model.id(), *field))) {
            let (_, found) = placed([1280.0, 820.0], move |s| forecast::scene_many(s, model, field));
            let edges = |key: &str| {
                let [x, y, w, h] = bounds(&found, key);
                [x, y, x + w, y + h]
            };
            let (notes, knob, bar) = (edges("forecast-notes"), edges("knob"), edges("dock-surface"));
            if notes[1] < knob[3] || notes[3] > bar[3] || notes[2] > edges("readout")[0] {
                out.push(format!("{model} {field:?}: {:.0} tall, {:.0} wide", notes[3] - notes[1], notes[2] - notes[0]));
            }
        }
        assert!(out.is_empty(), "{out:#?}");
    }

    /// That it's a forecast matters more than what follows, which gives way first.
    #[test]
    fn whose_forecast_it_is_never_gives_way_in_the_bar() {
        let scenes: [fn(&mut State); 5] = [
            |s| forecast::scene_older_of(s, "ifs_ens", Field::Temperature),
            |s| forecast::scene_older_of(s, "refs", Field::Precipitation),
            |s| forecast::scene_beside_average(s, Field::Temperature),
            |s| forecast::scene_many(s, "ifs_ens", Field::Spread(crate::forecast::ensemble::Spread::Pressure)),
            forecast::scene_offline,
        ];
        for (i, scene) in scenes.into_iter().enumerate() {
            let (_, found) = placed([920.0, 560.0], scene);
            let ([x, _, w, h], [left, _, room, _], [time, _, time_w, _]) = (bounds(&found, "whose"), bounds(&found, "model"), bounds(&found, "time"));
            assert!(x + w <= left + room && left + room < time && time_w > 90.0 && h < 20.0, "{i}: {w:.0} wide and {h:.0} tall, in {room:.0}, and {time_w:.0} for the time");
        }
    }

    #[test]
    fn a_cells_card_leaves_its_rotation_in_view() {
        let (rt, found) = placed([1280.0, 820.0], scenes::cells);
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
                    scenes::stage_storm(s, &[(-28.0, -6.0)]);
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

    #[test]
    fn a_sounding_leaves_the_middle_of_the_map_the_dock_and_the_warnings_clear() {
        use crate::sounding::example::Example;
        type Change = (&'static str, fn(&mut State));
        let changes: [Change; 5] = [
            ("alone", |_| {}),
            ("with places", |s| s.open = Some(Open::Places)),
            ("with warnings", |s| s.list_open = true),
            ("with both", |s| (s.open, s.list_open) = (Some(Open::Places), true)),
            ("side by side", |s| s.toggle_compare()),
        ];
        for size in [[920.0, 560.0], [1280.0, 820.0], [1920.0, 1080.0]] {
            for example in [Example::Stormy, Example::Capped, Example::Icy] {
                for (what, change) in changes {
                    let (_, found) = placed(size, move |s| {
                        sounding::scene(s, example);
                        change(s);
                    });
                    let [x, y, w, h] = bounds(&found, "sounding-panel");
                    let seen = format!("{what} at {size:?}: {w:.0}x{h:.0} at {x:.0},{y:.0}");
                    assert!(y >= 56.0 && y + h <= bounds(&found, "dock-surface")[1], "{seen}");
                    assert!(x >= MARGIN && x + w <= size[0] - MARGIN + 0.5 && h >= 200.0, "{seen}");
                    assert!(x + w < size[0] * 0.42 || x > size[0] * 0.58, "{seen}");
                    let [px, py, pw, ph] = bounds(&found, "sounding-diagram");
                    assert!(px > x && px + pw < x + w && py + ph < y + h, "the whole diagram shows. {seen}");
                }
            }
        }
    }

    #[test]
    fn a_soundings_legend_names_only_the_lines_on_the_diagram() {
        use crate::sounding::example::Example;
        for size in [[920.0, 560.0], [1280.0, 820.0]] {
            for (example, rises) in [(Example::Stormy, true), (Example::Capped, true), (Example::Icy, false)] {
                let (_, found) = placed(size, move |s| sounding::scene(s, example));
                assert_eq!(found.iter().any(|(key, _)| key == "sounding-rising"), rises, "{size:?}");
            }
        }
    }
}
