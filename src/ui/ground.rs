//! The map, everything placed by its camera, and what the controls hide of it.

use super::*;

/// The map and everything placed by its camera: all of it, or one half while it's split. `s.size` is
/// this element's, not the window's. The halves differ only in their echoes or forecasts, in which one says what
/// needs saying once, and in where the pointer is, so nothing else here asks which `side` this is.
pub fn ground(s: &State, side: Side) -> El {
    let ground = el()
        .key("ground")
        .w_full()
        .h_full()
        .child(map(s, side))
        .child(section::line(s))
        .child(labels::labels(s, side))
        .child(sounding::mark(s))
        .children(s.speaks(side).then(|| cards(s)).into_iter().flatten());
    ground.child(nearby::spot(s))
}

/// The cards on the map, each beside what it's about.
fn cards(s: &State) -> [El; 5] {
    [measured::distance_card(s), measured::rotation_card(s), cells::card(s), fires::card(s), hurricanes::card(s)]
}

fn cursor(s: &State) -> Cursor {
    if s.is_picking() || s.is_picking_week() || s.soundings.on.is_some() {
        return Cursor::Crosshair;
    }
    if let Some(cursor) = s.measuring_cursor() {
        return cursor;
    }
    if s.hovered_site.is_some() || s.pointer.is_some_and(|at| is_over_mark(s, at)) { Cursor::Pointer } else { Cursor::Default }
}

fn is_over_mark(s: &State, at: [f32; 2]) -> bool {
    place_at(s, at).is_some() || cell_at(s, at).is_some() || fire_at(s, at).is_some() || hurricane_at(s, at).is_some()
}

/// What the map is called aloud.
fn map_name(s: &State, side: Side) -> String {
    if s.is_split() {
        compare::name(s, side)
    } else if s.forecast.on {
        "Forecast map".to_owned()
    } else if s.is_satellite_view() {
        "Satellite map".to_owned()
    } else {
        "Radar map".to_owned()
    }
}

fn map(s: &State, side: Side) -> El {
    let map = effect(side.pick(gpu::MAP, gpu::MAP_RIGHT))
        .key("map")
        .label(map_name(s, side))
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .cursor(cursor(s))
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
pub fn covered(s: &State) -> Vec<[f32; 4]> {
    if phone::is_on() {
        return phone::covered(s);
    }
    let mut hidden = top_bar_room(s);
    // In a split map the side's buttons are in the right half.
    let [from, top, to, bottom] = side::room(s);
    let half = if s.is_split() { s.size[0] } else { 0.0 };
    hidden.push([from - half, top, to - half, bottom]);
    hidden.extend(streets::credits_room(s));
    hidden
}

fn top_bar_room(s: &State) -> Vec<[f32; 4]> {
    let strip = [0.0, 0.0, s.size[0], TOP_H];
    if s.is_split() {
        return vec![strip, compare::HEADER];
    }
    // About how far across the buttons at the left reach.
    let left = if top_bar::names_radar(s) { 760.0 } else { 500.0 };
    // Until it's laid out, the warnings' button could be anywhere.
    if s.warnings_at <= left {
        return vec![strip];
    }
    vec![[0.0, 0.0, left, TOP_H], [s.warnings_at, 0.0, s.size[0], TOP_H]]
}

/// The highest a card on the map may go.
pub fn clear_top(s: &State) -> f32 {
    if phone::is_on() {
        return phone::top_h(s) + 6.0 + if s.is_split() { compare::HEADER[3] - compare::HEADER[1] } else { 0.0 };
    }
    if s.is_split() { compare::HEADER[3] + 6.0 } else { 56.0 }
}
