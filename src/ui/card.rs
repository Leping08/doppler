//! The small cards on the map, each beside the mark it's about.

use super::*;

const LINE_H: f32 = 17.0;

/// How tall a card is with a heading and this many lines.
pub fn height(lines: usize) -> f32 {
    41.0 + lines as f32 * LINE_H
}

/// The highest and lowest a card this tall may go, between the top bar and the dock.
pub fn heights(s: &State, h: f32) -> [f32; 2] {
    let highest = clear_top(s);
    [highest, (s.size[1] - dock_h(s) - 2.0 * MARGIN - h).max(highest)]
}

/// The furthest right a card this wide may go.
pub fn furthest(s: &State, w: f32) -> f32 {
    (s.size[0] - w).max(0.0)
}

/// Whether a point on the screen is on the map, so that a card there has something to be about.
pub fn on_map(s: &State, [x, y]: [f32; 2]) -> bool {
    (0.0..s.size[0]).contains(&x) && (0.0..s.size[1]).contains(&y)
}

/// A heading over lines, each with whether it stands out.
pub fn words(t: Theme, heading: String, lines: Vec<(String, bool)>) -> El {
    let words = col().role("status").h(height(lines.len())).px(14.0).items_center().justify_center();
    let words = words.child(text(heading).font(VALUE).color(t.ink()));
    lines.into_iter().fold(words, |words, (line, strong)| {
        let (font, color) = if strong { (TextStyle { weight: 600.0, ..SMALL }, t.ink()) } else { (SMALL, t.soft()) };
        words.child(text(line).font(font).color(color).h(LINE_H))
    })
}

/// Puts words on a card in the middle of a space this wide.
pub fn put(t: Theme, layer: El, [left, top]: [f32; 2], w: f32, words: El) -> El {
    let place = row().w(w).justify_center().child(glass(t, words).radius(12.0));
    layer.absolute(left.round(), top.round()).frame_motion(Anim::INSTANT).child(place)
}
