//! What a forecast writes on the map: highs, lows and the isobars' values over pressure.

use super::*;
use crate::forecast::isobars::{self, Center};

const LETTER: TextStyle = TextStyle::new(21.0, 750.0);
const DEPTH: TextStyle = TextStyle::new(11.0, 680.0).features("\"tnum\"");
const LINE: TextStyle = TextStyle::new(10.0, 640.0).features("\"tnum\"");

fn layer(key: &'static str) -> El {
    el().key(key).absolute(0.0, 0.0).w_full().h_full().inert()
}

/// A few letters in the middle of a box, set apart from whatever's under them.
fn written(words: String, style: TextStyle, halo: f32, color: Color, t: Theme, [x, y, w, h]: [f32; 4]) -> El {
    let words = text(words).font(style).color(color).text_stroke(halo, t.name_halo());
    row().w(w).h(h).items_center().justify_center().child(words).absolute((x - w / 2.0).round(), (y - h / 2.0).round()).frame_motion(Anim::INSTANT).transition(Transition::none())
}

fn in_view(s: &State, [x, y]: [f32; 2]) -> bool {
    x > 0.0 && y > 0.0 && x < s.size[0] && y < s.size[1]
}

/// The highs and lows worth a mark at this zoom, the deepest first, and where they are. Weaker ones, and those in the
/// neighbourhood of a stronger one, wait for a closer map.
fn standing_out(s: &State, side: Side) -> Vec<(Center, [f32; 2], [f32; 4])> {
    const APART: f64 = 110.0;
    let Some(isobars) = s.forecast_picture(side).and_then(|picture| picture.isobars.as_ref()) else { return Vec::new() };
    let least = (3.0 - (s.camera.zoom - 12.6) * 0.8).clamp(1.0, 3.0) as f32;
    let mut shown: Vec<(Center, [f32; 2], [f32; 4])> = Vec::new();
    for center in &isobars.centers {
        let at = s.camera.project(center.at, s.size);
        if center.depth < least || center.reach * s.camera.scale() < APART || !in_view(s, at) {
            continue;
        }
        let room = [at[0] - 19.0, at[1] - 13.0, at[0] + 19.0, at[1] + 25.0];
        if shown.iter().all(|other| !overlap(room, other.2)) {
            shown.push((*center, at, room));
        }
    }
    shown
}

/// Highs and lows with their pressure. While the map is split, the room for both halves' is taken in each, so that the same
/// towns are named.
pub fn centers(s: &State, side: Side, taken: &mut Vec<[f32; 4]>) -> El {
    let t = s.theme;
    let mut layer = layer("highs-and-lows");
    let hidden = taken.clone();
    for half in s.forecast.sides().iter().copied() {
        for (i, (center, [x, y], room)) in standing_out(s, half).into_iter().enumerate() {
            if hidden.iter().any(|hidden| overlap(room, *hidden)) {
                continue;
            }
            taken.push(room);
            if half != side && s.is_split() {
                continue;
            }
            let (letter, color) = if center.is_high { ("H", t.high()) } else { ("L", t.low()) };
            layer = layer
                .child(written(letter.to_owned(), LETTER, 3.0, color, t, [x, y, 30.0, 24.0]).key(format!("center-{i}")))
                .child(written(format!("{:.0}", center.value), DEPTH, 2.4, color, t, [x, y + 17.0, 40.0, 14.0]).key(format!("depth-{i}")));
        }
    }
    layer
}

/// Each line's pressure, here and there along it, where nothing else is written.
pub fn lines(s: &State, side: Side, taken: &mut Vec<[f32; 4]>) -> El {
    const APART: f64 = 270.0;
    let mut layer = layer("isobars");
    let Some(isobars) = s.forecast_picture(side).and_then(|picture| picture.isobars.as_ref()) else { return layer };
    let [twos, ones] = isobars::finer(s.camera.zoom).map(|shown| shown > 0.6);
    let corners = [[0.0, 0.0], s.size].map(|at| s.camera.unproject(at, s.size));
    let labels = isobars.labels(s.camera.scale(), APART, corners).filter(|label| label.value % 4 == 0 || twos && label.value % 2 == 0 || ones);
    for label in labels {
        let [x, y] = s.camera.project(label.at, s.size);
        let room = [x - 17.0, y - 8.0, x + 17.0, y + 8.0];
        if !in_view(s, [x, y]) || taken.iter().any(|taken| overlap(room, *taken)) {
            continue;
        }
        taken.push(room);
        let key = format!("isobar-{}-{:.0}-{:.0}", label.value, label.at.x * 1e6, label.at.y * 1e6);
        layer = layer.child(written(label.value.to_string(), LINE, 2.6, s.theme.ink(), s.theme, [x, y, 34.0, 14.0]).key(key));
    }
    layer
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(field: Field) -> State {
        let mut s = State::new();
        scene(&mut s, field);
        s
    }

    fn count(s: &State, draw: fn(&State, Side, &mut Vec<[f32; 4]>) -> El) -> usize {
        let mut taken = Vec::new();
        draw(s, Side::Left, &mut taken);
        for (i, a) in taken.iter().enumerate() {
            assert!(taken[..i].iter().all(|b| !overlap(*a, *b)), "{a:?}");
        }
        taken.len()
    }

    #[test]
    fn pressure_has_its_low_and_values_on_its_lines_and_other_fields_have_neither() {
        let s = state(Field::Pressure);
        let marked = standing_out(&s, Side::Left);
        assert!(marked.iter().any(|(center, ..)| !center.is_high && center.value < 992.0), "{marked:?}");
        assert!(count(&s, lines) > 5);
        let s = state(Field::Temperature);
        assert_eq!((count(&s, centers), count(&s, lines)), (0, 0));
    }
}
