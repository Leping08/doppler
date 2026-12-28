//! What a forecast writes on the map: highs, lows and the lines' values over pressure or a level's height, and if asked for,
//! the field's own values all over.

use super::*;
use crate::forecast::isobars::{self, Center};

const LETTER: TextStyle = TextStyle::new(21.0, 750.0);
const DEPTH: TextStyle = TextStyle::new(11.0, 680.0).features("\"tnum\"");
const LINE: TextStyle = TextStyle::new(10.0, 640.0).features("\"tnum\"");
const SPOT: TextStyle = TextStyle::new(10.5, 600.0).features("\"tnum\"");

fn layer(key: &'static str) -> El {
    el().key(key).absolute(0.0, 0.0).w_full().h_full().inert()
}

/// A few letters in the middle of a box, set apart from whatever's under them.
fn written(words: String, style: TextStyle, halo: f32, color: Color, t: Theme, [x, y, w, h]: [f32; 4]) -> El {
    let words = text(words).font(style).color(color).text_stroke(halo, t.name_halo());
    row()
        .w(w)
        .h(h)
        .items_center()
        .justify_center()
        .child(words)
        .absolute((x - w / 2.0).round(), (y - h / 2.0).round())
        .frame_motion(Anim::INSTANT)
        .transition(Transition::none())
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

/// Each line's value, here and there along it, where nothing else is written.
pub fn lines(s: &State, side: Side, taken: &mut Vec<[f32; 4]>) -> El {
    const APART: f64 = 270.0;
    let mut layer = layer("isobars");
    let Some(isobars) = s.forecast_picture(side).and_then(|picture| picture.isobars.as_ref()) else { return layer };
    let [_, second, third] = isobars.steps;
    // The finest lines there are now.
    let step = match isobars::finer(s.camera.zoom).map(|shown| shown > 0.6) {
        [_, true] => third,
        [true, _] => second,
        _ => isobars.steps[0],
    };
    let corners = [[0.0, 0.0], s.size].map(|at| s.camera.unproject(at, s.size));
    let labels = isobars.labels(s.camera.scale(), APART, corners).filter(|label| label.value % step == 0);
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

/// The number a value reads as, without its unit. `None` where there's nothing to speak of.
fn number(field: Field, reading: &Reading, units: Units) -> Option<String> {
    says(field, reading).filter(|value| match field {
        Field::Cape => *value >= 100.0,
        // As where the map starts to colour one. A field of zeros would only hide it.
        Field::Chance(_) => *value >= 5.0,
        _ => true,
    })?;
    let words = field.format(reading.value, units);
    let number = words.split(' ').next()?.trim_end_matches('\u{b0}');
    number.ends_with(|c: char| c.is_ascii_digit() || c == '%').then(|| number.to_owned())
}

/// The model's own values at points an even way apart, which stay with the ground. Only if asked for.
pub fn values(s: &State, side: Side, taken: &mut Vec<[f32; 4]>) -> El {
    const LEAST_APART: f64 = 54.0;
    let mut layer = layer("forecast-values");
    let Some(picture) = s.forecast_picture(side).filter(|_| s.layers.values) else { return layer };
    // By halves of the world, as the wind's arrows are, and never on one of them.
    let apart = (LEAST_APART / s.camera.scale()).log2().ceil().exp2();
    let [from, to] = [[0.0, 0.0], s.size].map(|at| s.camera.unproject(at, s.size));
    let along = |from: f64, to: f64| (from / apart).ceil() as i64..=(to / apart).floor() as i64;
    for row in along(from.y, to.y) {
        for col in along(from.x, to.x) {
            let at = geo::Point { x: col as f64 * apart, y: row as f64 * apart };
            let [x, y] = s.camera.project(at, s.size);
            let Some(number) = picture.at(at).and_then(|reading| number(picture.field, &reading, s.units)) else { continue };
            let half = number.len() as f32 * 3.2 + 3.0;
            let room = [x - half, y - 7.0, x + half, y + 7.0];
            if taken.iter().any(|taken| overlap(room, *taken)) {
                continue;
            }
            taken.push(room);
            layer = layer.child(written(number, SPOT, 2.2, s.theme.ink(), s.theme, [x, y, 2.0 * half, 14.0]).key(format!("value-{row}-{col}")));
        }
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

    #[test]
    fn spin_has_its_levels_height_written_in_decametres() {
        let mut s = State::new();
        scene_aloft(&mut s, Field::Spin);
        assert!(count(&s, lines) > 5);
        assert!(standing_out(&s, Side::Left).iter().all(|(center, ..)| (480.0..600.0).contains(&center.value)));
    }

    #[test]
    fn values_come_only_when_asked_for_and_only_where_there_is_something() {
        let mut s = state(Field::Temperature);
        assert_eq!(count(&s, values), 0, "off until asked for");
        s.layers.values = true;
        assert!((60..500).contains(&count(&s, values)));
        let everywhere = count(&s, values);
        s = state(Field::Precipitation);
        s.layers.values = true;
        assert!((1..everywhere).contains(&count(&s, values)), "dry places have none");
        s.hide_forecast();
        assert_eq!(count(&s, values), 0);
    }

    #[test]
    fn a_number_is_what_the_pointer_says_without_its_unit() {
        let read = |value| Reading { value, kind: None, bearing: None };
        let units = Units::default();
        assert_eq!(number(Field::Temperature, &read(-20.0), units).as_deref(), Some("-4"));
        assert_eq!(number(Field::Precipitation, &read(12.7), units).as_deref(), Some("0.50"));
        assert_eq!(number(Field::Snowfall, &read(0.0), units), None);
        assert_eq!(number(Field::Radar, &read(-10.0), units), None);
        assert_eq!(number(Field::Cape, &read(2504.0), units).as_deref(), Some("2,500"));
        assert_eq!(number(Field::Pressure, &read(1013.2), units).as_deref(), Some("1013"));
    }
}
