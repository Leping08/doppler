//! What the panels, cards and bars are put together from: styles of text, surfaces, small marks, and times in words.

use super::*;

pub const TITLE: TextStyle = TextStyle::new(13.5, 600.0);
pub const BODY: TextStyle = TextStyle::new(13.0, 450.0);
pub const STRONG: TextStyle = TextStyle::new(13.0, 550.0);
pub const SMALL: TextStyle = TextStyle::new(11.5, 450.0).features("\"tnum\"");
pub const NAMES: TextStyle = TextStyle::new(11.5, 600.0);
pub const CONTROL: TextStyle = TextStyle::new(11.0, 550.0);
pub const CLOCK: TextStyle = TextStyle::new(12.0, 550.0).features("\"tnum\"");
pub const VALUE: TextStyle = TextStyle::new(13.5, 600.0).features("\"tnum\"");
pub const TICK: TextStyle = TextStyle::new(10.0, 500.0).features("\"tnum\"");

pub fn rgb([r, g, b]: [u8; 3]) -> Color {
    Color::srgb((r as u32) << 16 | (g as u32) << 8 | b as u32)
}

/// How much larger small print is on a phone, and with it the room it's given.
pub fn grown() -> f32 {
    if phone::is_on() { phone::grown() } else { 1.0 }
}

pub fn sized(style: TextStyle) -> TextStyle {
    TextStyle { size: style.size * grown(), ..style }
}

/// The surface every control sits on.
pub fn glass(t: Theme, content: El) -> El {
    // Clear enough to look like glass, and solid enough to read small print on over the strongest echoes. Blurring what's behind
    // draws the screen in two goes, which costs a phone battery and which a Pixel 10's driver can get wrong.
    let content = if phone::is_on() { content.fill(t.surface().alpha(0.95)) } else { content.fill(t.surface().alpha(0.88)).backdrop_blur(22.0) };
    content.border(1.0, t.tint(0.08)).radius(13.0).shadow(8.0, 28.0, t.shadow())
}

/// Keeps drags, scrolls and hovers on a surface from reaching the map under it.
pub fn solid(surface: El) -> El {
    // A finger going up or down on it scrolls whatever list is there.
    surface.touch_drag_axis(true).on_drag(|_: &mut State, _, _| {}).on_pointer_move_local(|s: &mut State, _, _| s.forget_pointer())
}

/// Something as large as the map that only holds what's drawn on it.
pub fn over_map(key: &'static str) -> El {
    el().key(key).absolute(0.0, 0.0).w_full().h_full().inert()
}

/// Keeps a mark with its place on the map, which moves without easing.
pub fn pinned(mark: El) -> El {
    mark.frame_motion(Anim::INSTANT).transition(Transition::none())
}

/// The same, with its corner at a point on the map.
pub fn pinned_at(mark: El, key: String, [x, y]: [f32; 2]) -> El {
    pinned(mark.key(key).absolute(x.round(), y.round()))
}

/// The square this far each way from a point.
pub fn around([x, y]: [f32; 2], r: f32) -> [f32; 4] {
    [x - r, y - r, x + r, y + r]
}

pub fn dot(size: f32, color: Color) -> El {
    el().size(size, size).radius(size / 2.0).fill(color)
}

/// A group to choose one from. Fill it with [`segment`]s.
pub fn segments(t: Theme, key: &'static str, label: impl Into<String>) -> El {
    row().key(key).role("radiogroup").label(label).padding(2.5).radius(8.0).fill(t.tint(0.05))
}

/// One of a group, with its name as shown and as spoken. The caller says how big it is and what a press does.
pub fn segment(t: Theme, shown: impl Into<String>, spoken: &'static str, on: bool) -> El {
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
pub fn rule(t: Theme) -> El {
    el().w_full().h(1.0).fill(t.tint(0.07))
}

/// A switch, as part of a control that says what it's for.
pub fn knob(t: Theme, on: bool) -> El {
    const W: f32 = 26.0;
    const D: f32 = 11.0;
    let left = if on { W - D - 2.0 } else { 2.0 };
    let knob = el().absolute(left, 2.0).size(D, D).radius(D / 2.0).fill(Color::srgb(0xffffff));
    el().size(W, D + 4.0).radius(D / 2.0 + 2.0).fill(if on { t.accent() } else { t.tint(0.2) }).child(knob)
}

pub fn chevron(t: Theme) -> El {
    canvas(Shape::new().stroke(vec![[1.5, 3.0], [4.5, 6.0], [7.5, 3.0]], 1.4, t.soft())).size(9.0, 9.0)
}

pub fn chevron_up(t: Theme) -> El {
    canvas(Shape::new().stroke(vec![[1.5, 6.0], [4.5, 3.0], [7.5, 6.0]], 1.4, t.soft())).size(9.0, 9.0)
}

pub fn heading(t: Theme, name: &'static str) -> El {
    text(name).key(name).role("heading").font(CONTROL).color(t.soft()).px(10.0).pt(8.0).pb(3.0)
}

/// A time of day, with the day unless it's today.
pub fn clock(ms: i64) -> String {
    clock_at(ms, &jiff::Zoned::now())
}

pub fn clock_at(ms: i64, now: &jiff::Zoned) -> String {
    units::clock(jiff::Timestamp::from_millisecond(ms).unwrap_or_default(), now)
}

pub fn ago(seconds: i64) -> String {
    match seconds {
        ..60 => format!("{seconds}s ago"),
        60..5400 => format!("{} min ago", seconds / 60),
        _ => format!("{} hr ago", (seconds + 1800) / 3600),
    }
}
