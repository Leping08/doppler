//! Storm cells' IDs on the map, the card for the one selected, and what the layer has to say for itself.

use super::*;
use crate::cells::{Cell, Rotation, Showing};
use crate::geo::Point;

/// How far a mark reaches on the screen.
const MARK: f32 = 7.0;

/// How far a circulation's rings do.
fn reach(r: &Rotation) -> f32 {
    if r.tornado { 17.0 } else { 13.0 }
}

/// The cell whose mark, or whose rotation, is at a point on the map.
pub fn cell_at(s: &State, [x, y]: [f32; 2]) -> Option<&Cell> {
    let least = super::reach(14.0);
    let near = |p: Point, reach: f32| {
        let at = s.camera.project(p, s.size);
        Some((at[0] - x).hypot(at[1] - y)).filter(|away| *away < reach)
    };
    let away = |c: &Cell| c.rotations.iter().filter_map(|r| near(r.at, reach(r).max(least))).chain(near(c.at, least)).min_by(f32::total_cmp);
    s.shown_cells().iter().filter_map(|c| Some((c, away(c)?))).min_by(|a, b| a.1.total_cmp(&b.1)).map(|(c, _)| c)
}

/// Writes each cell's ID beside its mark where there's room, and marks both as `taken`.
pub fn names(s: &State, taken: &mut Vec<[f32; 4]>) -> El {
    const W: f32 = 19.0;
    let t = s.theme;
    let mut layer = over_map("cells");
    let on_map = |at: [f32; 2]| overlap([at[0], at[1], at[0], at[1]], [-20.0, -20.0, s.size[0] + 20.0, s.size[1] + 20.0]);
    taken.extend(s.shown_cells().iter().flat_map(|c| marks(s, c)).filter(|m| on_map([m[0], m[1]])));
    let mut cells: Vec<(&Cell, [f32; 2])> = s.shown_cells().iter().map(|c| (c, s.camera.project(c.at, s.size))).filter(|(_, at)| on_map(*at)).collect();
    // The ones that matter most are named first. The rest keep the radar's order, roughly by strength.
    cells.sort_by_key(|(c, ..)| (Some(&c.id) != s.cells.selected.as_ref(), c.rotations.is_empty()));
    for (cell, [x, y]) in cells {
        // Beside its mark, or beside the rings around that.
        let beside = |r: f32| [x + r + 1.0, x - r - 1.0 - W];
        let sides = [MARK, 13.0, 17.0].into_iter().flat_map(beside).map(|left| [left, y - 8.0, left + W, y + 8.0]);
        let Some(place) = sides.into_iter().find(|side| is_free(*side, taken)) else { continue };
        taken.push(place);
        let turning = cell.rotation().map_or("", |r| if r.tornado { ", tornado signature" } else { ", rotation" });
        let name = text(cell.id.clone())
            .label(format!("Storm cell {}{turning}", cell.id))
            .key(format!("cell-{}", cell.id))
            .font(NAMES)
            .color(t.ink())
            .text_stroke(2.0, t.name_halo());
        let name = name.absolute((place[0] + 2.0).round(), (y - 8.0).round());
        layer = layer.child(pinned(name));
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
    let [highest, lowest] = card::heights(s, h);
    let furthest = card::furthest(s, w);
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
        [furthest, highest],
    ];
    let places = places.map(|[left, top]| [left.clamp(0.0, furthest).round(), top.clamp(highest, lowest).round()]);
    let hidden = |[left, top]: [f32; 2]| {
        let card = [left - 4.0, top - 4.0, left + w + 4.0, top + h + 4.0];
        let count = |marks: &[[f32; 4]]| marks.iter().filter(|m| overlap(card, **m)).count();
        (count(&own), count(&others))
    };
    places.into_iter().min_by_key(|&place| hidden(place)).unwrap_or_default()
}

/// What the radar's algorithms make of the selected cell, clear of its mark and of any rotation.
pub fn card(s: &State) -> El {
    let w = card::wide(290.0);
    let (t, layer) = (s.theme, el().key("cell-card").inert());
    let (Some(cell), Some(Showing::Volume(volume))) = (s.selected_cell(), s.showing_cells()) else { return layer };
    if !card::on_map(s, s.camera.project(cell.at, s.size)) {
        return layer;
    }
    let mut lines = about(s, cell, volume.checked);
    lines.push((format!("Estimated by the radar at {}", clock(volume.ms)), false));
    let place = card_place(s, cell, [w, card::height(lines.len())]);
    card::put(t, layer, place, w, card::words(t, format!("Storm cell {}", cell.id), lines))
}

/// The card's lines, and whether each stands out. `checked` says the radar's circulations are known.
fn about(s: &State, cell: &Cell, checked: bool) -> Vec<(String, bool)> {
    let strongest = cell.echo.map(|(dbz, up)| {
        let echo = Product::Reflectivity.format(dbz, s.units);
        format!("Strongest echo {echo}, {} above the radar", s.units.height(up))
    });
    let mut lines = vec![(movement(s, cell), false)];
    lines.extend(strongest.map(|words| (words, false)));
    match cell.rotation() {
        Some(rotation) => lines.extend(about_rotation(s, cell, &rotation)),
        None if checked => lines.push(("No rotation flagged, which doesn\u{2019}t rule it out".to_owned(), false)),
        None => lines.push(("Rotation data unavailable".to_owned(), false)),
    }
    lines
}

fn movement(s: &State, cell: &Cell) -> String {
    const STILL_MPS: f32 = 1.5;
    match cell.motion {
        Some([east, north]) if east.hypot(north) < STILL_MPS => "Hardly moving".to_owned(),
        Some([east, north]) => {
            let toward = geo::bearing(east as f64, north as f64);
            let doubt = if cell.steady { "" } else { ", but uncertain" };
            format!("Moving {} at {}{doubt}", geo::compass(toward), s.units.wind(east.hypot(north) as f64))
        }
        None if cell.past.is_empty() => "New, so its movement isn\u{2019}t known yet".to_owned(),
        None => "Movement not known".to_owned(),
    }
}

/// What the algorithm found turning, how strongly, and that it can be wrong.
fn about_rotation(s: &State, cell: &Cell, rotation: &Rotation) -> Vec<(String, bool)> {
    let found =
        if rotation.tornado { "Tornado signature detected by the radar\u{2019}s algorithm" } else { "Rotation flagged by the radar\u{2019}s algorithm" };
    // A signature comes first even when a plain rotation outranks it.
    let stronger = cell.rotations.iter().filter(|r| r.rank > rotation.rank).max_by_key(|r| r.rank);
    let which = match cell.rotations.len() {
        all if all > 1 && stronger.is_none() => format!("Strongest of {all}:"),
        _ => "Strength".to_owned(),
    };
    let mut lines = vec![(found.to_owned(), true), (format!("{which} {}", rank(s, cell, rotation)), false)];
    lines.extend(stronger.map(|r| (format!("Stronger rotation too: {}", rank(s, cell, r)), false)));
    lines.push(("The algorithm can be wrong. Check for a warning".to_owned(), false));
    lines
}

/// A rotation's strength, and where it is if that's away from the cell's mark.
fn rank(s: &State, cell: &Cell, rotation: &Rotation) -> String {
    const APART_M: f64 = 3000.0;
    let (metres, bearing) = geo::distance_bearing(cell.at, rotation.at);
    let place = if metres > APART_M { format!(", {} {} of the mark", s.units.rough_distance(metres), geo::compass(bearing)) } else { String::new() };
    format!("{} of 25{place}", rotation.rank)
}

/// Says which volume the cells on show are from, or why there are none.
pub fn note(s: &State) -> Option<(String, bool)> {
    Some(note_words(s, &s.showing_cells()?))
}

/// The note, and whether it's a warning.
fn note_words(s: &State, showing: &Showing) -> (String, bool) {
    match showing {
        Showing::Volume(v) if v.cells.is_empty() => (format!("No storm cells found by the radar at {}", clock(v.ms)), s.are_cells_old(v)),
        Showing::Volume(v) if v.checked => (format!("Storm cells from {}", clock(v.ms)), s.are_cells_old(v)),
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
        scenes::cells(&mut s);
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
