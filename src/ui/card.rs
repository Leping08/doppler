//! The small cards on the map, each beside the mark it's about.

use super::*;

/// How much larger than on a computer it is: as its words are, but never too wide for a phone's screen.
fn scale() -> f32 {
    const WIDEST: f32 = 310.0;
    grown().min(phone::room() / WIDEST)
}

/// How wide a card is that's this wide on a computer.
pub fn wide(w: f32) -> f32 {
    w * scale()
}

/// Words as large as the card's.
pub fn sized(style: TextStyle) -> TextStyle {
    TextStyle { size: style.size * scale(), ..style }
}

/// How tall a line is.
fn line_h() -> f32 {
    17.0 * scale()
}

/// How tall a card is with a heading and this many lines.
pub fn height(lines: usize) -> f32 {
    24.0 + 17.0 * scale() + lines as f32 * line_h()
}

/// The highest and lowest a card this tall may go, between the top bar and the dock.
pub fn heights(s: &State, h: f32) -> [f32; 2] {
    let highest = clear_top(s);
    let lowest = (s.size[1] - dock_h(s) - 2.0 * MARGIN).min(phone::buttons_top(s));
    [highest, (lowest - h).max(highest)]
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
    let words = words.child(text(heading).font(sized(VALUE)).color(t.ink()));
    lines.into_iter().fold(words, |words, (line, strong)| {
        let (font, color) = if strong { (TextStyle { weight: 600.0, ..SMALL }, t.ink()) } else { (SMALL, t.soft()) };
        words.child(text(line).font(sized(font)).color(color).h(line_h()))
    })
}

/// Puts words on a card in the middle of a space this wide.
pub fn put(t: Theme, layer: El, [left, top]: [f32; 2], w: f32, words: El) -> El {
    // A window has room to spare at its sides, and a phone hasn't.
    let left = if phone::is_on() { left.clamp(MARGIN, MARGIN + (phone::room() - w).max(0.0)) } else { left };
    let place = row().w(w).justify_center().child(glass(t, words).radius(12.0));
    layer.absolute(left.round(), top.round()).frame_motion(Anim::INSTANT).child(place)
}
