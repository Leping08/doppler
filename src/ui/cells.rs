//! Storm cells' IDs on the map, the card for the one selected, and what the layer has to say for itself.

use super::*;
use crate::cells::{Cell, Rotation, Showing};
use crate::geo::Point;

/// How far a mark and a circulation's rings reach on the screen.
const MARK: f32 = 7.0;
fn reach(r: &Rotation) -> f32 {
    if r.tornado { 17.0 } else { 13.0 }
}

/// The cell whose mark, or whose rotation, is at a point on the map.
pub fn cell_at(s: &State, [x, y]: [f32; 2]) -> Option<&Cell> {
    const REACH: f32 = 14.0;
    let near = |p: Point, reach: f32| {
        let at = s.camera.project(p, s.size);
        Some((at[0] - x).hypot(at[1] - y)).filter(|away| *away < reach)
    };
    let away = |c: &Cell| c.rotations.iter().filter_map(|r| near(r.at, reach(r).max(REACH))).chain(near(c.at, REACH)).min_by(f32::total_cmp);
    s.shown_cells().iter().filter_map(|c| Some((c, away(c)?))).min_by(|a, b| a.1.total_cmp(&b.1)).map(|(c, _)| c)
}

/// Writes each cell's ID beside its mark where there's room, and marks both as `taken`.
pub fn names(s: &State, taken: &mut Vec<[f32; 4]>) -> El {
    const W: f32 = 19.0;
    let t = s.theme;
    let mut layer = el().key("cells").absolute(0.0, 0.0).w_full().h_full().inert();
    let on_map = |at: [f32; 2]| overlap([at[0], at[1], at[0], at[1]], [-20.0, -20.0, s.size[0] + 20.0, s.size[1] + 20.0]);
    taken.extend(s.shown_cells().iter().flat_map(|c| marks(s, c)).filter(|m| on_map([m[0], m[1]])));
    let mut cells: Vec<(&Cell, [f32; 2])> = s.shown_cells().iter().map(|c| (c, s.camera.project(c.at, s.size))).filter(|(_, at)| on_map(*at)).collect();
    // The ones that matter most are named first. The rest keep the radar's order, roughly by strength.
    cells.sort_by_key(|(c, ..)| (Some(&c.id) != s.cells.selected.as_ref(), c.rotations.is_empty()));
    for (cell, [x, y]) in cells {
        // Beside its mark, or beside the rings around that.
        let beside = |r: f32| [x + r + 1.0, x - r - 1.0 - W];
        let sides = [MARK, 13.0, 17.0].into_iter().flat_map(beside).map(|left| [left, y - 8.0, left + W, y + 8.0]);
        let Some(place) = sides.into_iter().find(|side| !taken.iter().any(|t| overlap(*side, *t))) else { continue };
        taken.push(place);
        let turning = cell.rotation().map_or("", |r| if r.tornado { ", tornado signature" } else { ", rotation" });
        let name = text(cell.id.clone()).label(format!("Storm cell {}{turning}", cell.id)).key(format!("cell-{}", cell.id)).font(NAMES).color(t.ink()).text_stroke(2.0, t.name_halo());
        let name = name.absolute((place[0] + 2.0).round(), (y - 8.0).round());
        layer = layer.child(name.frame_motion(Anim::INSTANT).transition(Transition::none()));
    }
    layer
}

/// The screen a cell's mark and rings take up.
fn marks(s: &State, cell: &Cell) -> impl Iterator<Item = [f32; 4]> {
    let around = |at: Point, r: f32| {
        let [x, y] = s.camera.project(at, s.size);
        [x - r, y - r, x + r, y + r]
    };
    std::iter::once(around(cell.at, MARK)).chain(cell.rotations.iter().map(move |r| around(r.at, reach(r))))
}

/// The place for a card this size that hides the least that matters: below its cell if that's clear,
/// else above, to a side, or further off.
fn card_place(s: &State, cell: &Cell, [w, h]: [f32; 2]) -> [f32; 2] {
    const CLEAR: f32 = 22.0;
    let [x, y] = s.camera.project(cell.at, s.size);
    let highest = clear_top(s);
    let lowest = (s.size[1] - dock_h(s) - 2.0 * MARGIN - h).max(highest);
    let widest = (s.size[0] - w).max(0.0);
    let own: Vec<[f32; 4]> = marks(s, cell).collect();
    let others: Vec<[f32; 4]> = s.shown_cells().iter().filter(|c| c.id != cell.id).flat_map(|c| marks(s, c).skip(1)).collect();
    let edge = |i: usize, most: fn(f32, f32) -> f32| own.iter().map(|m| m[i]).fold(own[0][i], most);
    let (left, top, right, bottom) = (edge(0, f32::min), edge(1, f32::min), edge(2, f32::max), edge(3, f32::max));
    let (middle, centre) = (x - w / 2.0, y - h / 2.0);
    let gap = CLEAR - MARK;
    let places = [
        [middle, y + CLEAR],
        [middle, y - CLEAR - h],
        [middle, bottom + gap],
        [middle, top - gap - h],
        [right + gap, centre],
        [left - gap - w, centre],
        [0.0, highest],
        [widest, highest],
    ];
    let places = places.map(|[left, top]| [left.clamp(0.0, widest).round(), top.clamp(highest, lowest).round()]);
    let hidden = |[left, top]: [f32; 2]| {
        let card = [left - 4.0, top - 4.0, left + w + 4.0, top + h + 4.0];
        let count = |marks: &[[f32; 4]]| marks.iter().filter(|m| overlap(card, **m)).count();
        (count(&own), count(&others))
    };
    places.into_iter().min_by_key(|&place| hidden(place)).unwrap_or_default()
}

/// What the radar's algorithms make of the selected cell, clear of its mark and of any rotation.
pub fn card(s: &State) -> El {
    const W: f32 = 290.0;
    const LINE_H: f32 = 17.0;
    let (t, layer) = (s.theme, el().key("cell-card").inert());
    let (Some(cell), Some(Showing::Volume(volume))) = (s.selected_cell(), s.showing_cells()) else { return layer };
    let [x, y] = s.camera.project(cell.at, s.size);
    if !(0.0..s.size[0]).contains(&x) || !(0.0..s.size[1]).contains(&y) {
        return layer;
    }
    let mut lines = about(s, cell, volume.checked);
    lines.push((format!("Estimated by the radar at {}", clock(volume.ms)), false));
    let h = 41.0 + lines.len() as f32 * LINE_H;
    let [left, top] = card_place(s, cell, [W, h]);
    let mut words = col().role("status").h(h).px(14.0).items_center().justify_center();
    words = words.child(text(format!("Storm cell {}", cell.id)).font(VALUE).color(t.ink()));
    for (line, strong) in lines {
        let (font, color) = if strong { (TextStyle { weight: 600.0, ..SMALL }, t.ink()) } else { (SMALL, t.soft()) };
        words = words.child(text(line).font(font).color(color).h(LINE_H));
    }
    let place = row().w(W).justify_center().child(glass(t, words).radius(12.0));
    layer.absolute(left, top).frame_motion(Anim::INSTANT).child(place)
}

/// The card's lines, and whether each stands out. `checked` says the radar's circulations are known.
fn about(s: &State, cell: &Cell, checked: bool) -> Vec<(String, bool)> {
    const APART_M: f64 = 3000.0;
    const STILL_MPS: f32 = 1.5;
    let movement = match cell.motion {
        Some([east, north]) if east.hypot(north) < STILL_MPS => "Hardly moving".to_owned(),
        Some([east, north]) => {
            let toward = (east.atan2(north) as f64).to_degrees().rem_euclid(360.0);
            let doubt = if cell.steady { "" } else { ", but uncertain" };
            format!("Moving {} at {}{doubt}", geo::compass(toward), s.units.wind(east.hypot(north) as f64))
        }
        None if cell.past.is_empty() => "New, so its movement isn\u{2019}t known yet".to_owned(),
        None => "Movement not known".to_owned(),
    };
    let mut lines = vec![(movement, false)];
    lines.extend(cell.echo.map(|(dbz, up)| (format!("Strongest echo {}, {} above the radar", Product::Reflectivity.format(dbz, s.units), s.units.height(up)), false)));
    match cell.rotation() {
        Some(rotation) => {
            let found = if rotation.tornado { "Tornado signature detected by the radar\u{2019}s algorithm" } else { "Rotation flagged by the radar\u{2019}s algorithm" };
            lines.push((found.to_owned(), true));
            let rank = |r: &Rotation| {
                let (metres, bearing) = geo::distance_bearing(cell.at, r.at);
                let place = if metres > APART_M { format!(", {} {} of the mark", s.units.rough_distance(metres), geo::compass(bearing)) } else { String::new() };
                format!("{} of 25{place}", r.rank)
            };
            // A signature comes first even when a plain rotation outranks it.
            let stronger = cell.rotations.iter().filter(|r| r.rank > rotation.rank).max_by_key(|r| r.rank);
            let which = match cell.rotations.len() {
                all if all > 1 && stronger.is_none() => format!("Strongest of {all}:"),
                _ => "Strength".to_owned(),
            };
            lines.push((format!("{which} {}", rank(&rotation)), false));
            lines.extend(stronger.map(|r| (format!("Stronger rotation too: {}", rank(r)), false)));
            lines.push(("The algorithm can be wrong. Check for a warning".to_owned(), false));
        }
        None if checked => lines.push(("No rotation flagged, which doesn\u{2019}t rule it out".to_owned(), false)),
        None => lines.push(("Rotation data unavailable".to_owned(), false)),
    }
    lines
}

/// Says which volume the cells on show are from, or why there are none.
pub fn note(s: &State) -> Option<(String, bool)> {
    Some(note_words(s, &s.showing_cells()?))
}

/// The note, and whether it's a warning.
fn note_words(s: &State, showing: &Showing) -> (String, bool) {
    match showing {
        Showing::Volume(v) if v.cells.is_empty() => (format!("No storm cells found by the radar at {}", clock(v.ms)), s.cells_are_old(v)),
        Showing::Volume(v) if v.checked => (format!("Storm cells from {}", clock(v.ms)), s.cells_are_old(v)),
        Showing::Volume(v) => (format!("Storm cells from {}. Rotation data unavailable", clock(v.ms)), true),
        Showing::Loading => ("Loading storm cells".to_owned(), false),
        Showing::Unavailable(None) => ("Storm cells unavailable. Trying again.".to_owned(), true),
        Showing::Unavailable(Some(ms)) => (format!("Storm cells unavailable since {}", clock(*ms)), true),
        Showing::Missing(ms) => (format!("Storm cells unavailable for {}", clock(*ms)), true),
        Showing::National => ("Zoom in to see storm cells".to_owned(), false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tornado may be called one only as a signature.
    #[test]
    fn the_card_words_everything_as_the_radars_estimate() {
        let mut s = State::new();
        s.show_example_cells();
        let lines = |s: &State, id: &str, checked| {
            let cell = s.shown_cells().iter().find(|c| c.id == id).unwrap();
            about(s, cell, checked).into_iter().map(|l| l.0).collect::<Vec<_>>()
        };
        let n0 = lines(&s, "N0", true);
        assert_eq!(n0[0], "Moving E at 28 kt");
        assert_eq!(n0[1], "Strongest echo 62 dBZ, 8,400 ft above the radar");
        assert_eq!(n0[2], "Tornado signature detected by the radar\u{2019}s algorithm");
        assert!(n0[3].starts_with("Strongest of 2: 6 of 25, 10 mi SE"), "{}", n0[3]);
        let k4 = lines(&s, "K4", true);
        assert_eq!(k4[2], "No rotation flagged, which doesn\u{2019}t rule it out");
        assert_eq!(lines(&s, "K4", false)[2], "Rotation data unavailable");
        let guess = Cell { steady: false, ..s.shown_cells().iter().find(|c| c.id == "N0").unwrap().clone() };
        assert_eq!(about(&s, &guess, true)[0].0, "Moving E at 28 kt, but uncertain");
        assert_eq!(lines(&s, "R4", true)[0], "New, so its movement isn\u{2019}t known yet");
    }

    #[test]
    fn a_rotation_that_outranks_a_tornado_signature_is_told_of_too() {
        let mut s = State::new();
        s.show_example_cells();
        let mut cell = s.shown_cells().iter().find(|c| c.id == "M2").unwrap().clone();
        let at = cell.at;
        // As the feed sorts them.
        cell.rotations = vec![Rotation { at, rank: 5, tornado: true }, Rotation { at, rank: 18, tornado: false }];
        let words: Vec<String> = about(&s, &cell, true).into_iter().map(|l| l.0).collect();
        assert_eq!(words[2..5], ["Tornado signature detected by the radar\u{2019}s algorithm", "Strength 5 of 25", "Stronger rotation too: 18 of 25"]);
    }

    #[test]
    fn a_click_anywhere_on_a_ring_selects_its_cell() {
        let mut s = State::new();
        scene_cells(&mut s);
        for r in s.shown_cells().iter().flat_map(|c| &c.rotations) {
            let [x, y] = s.camera.project(r.at, s.size);
            // Where `gpu::cells` draws them.
            for radius in [11.0_f32, 15.0].into_iter().take(if r.tornado { 2 } else { 1 }) {
                let on_ring = (0..36).map(|i| (i as f32 * 10.0).to_radians().sin_cos());
                assert!(on_ring.clone().all(|(sin, cos)| cell_at(&s, [x + radius * cos, y + radius * sin]).is_some()));
            }
        }
    }

    #[test]
    fn no_cells_and_no_word_of_them_read_differently() {
        let mut s = State::new();
        s.show_no_cells();
        let quiet = note_words(&s, &s.showing_cells().unwrap());
        assert!(quiet.0.starts_with("No storm cells found by the radar at ") && !quiet.1);
        for lost in [Showing::Unavailable(None), Showing::Unavailable(Some(0)), Showing::Missing(0)] {
            let (words, doubtful) = note_words(&s, &lost);
            assert!(words.starts_with("Storm cells unavailable") && doubtful, "{words}");
        }
    }
}
