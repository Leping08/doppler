//! What panels are made of on a computer and a phone alike: rows, groups, switches and choices, with room for a finger on a phone
//! and less for a mouse.

use super::icons::{self, TICK, small};
use super::*;

/// How many points something takes under a finger, and under a mouse.
pub fn by(finger: f32, mouse: f32) -> f32 {
    if phone::is_on() { finger } else { mouse }
}

/// Words are read from further off on a phone, and as large as its owner has them.
pub fn font(finger: f32, mouse: f32, weight: f32) -> TextStyle {
    if phone::is_on() { phone::font(finger, weight) } else { TextStyle::new(mouse, weight).features("\"tnum\"") }
}

/// A picture on a button in a row.
pub fn icon(path: &'static str, color: Color) -> El {
    small(path, by(24.0, 16.0), color)
}

/// Something to press, at least as large as a fingertip on a phone. The caller says what's in it.
pub fn button(t: Theme, key: impl Into<String>, spoken: impl Into<String>) -> El {
    let button = row().key(key.into()).role("button").label(spoken.into()).items_center().justify_center().focusable(true).press(t.tint(0.1));
    if phone::is_on() { button.min_h(phone::TOUCH).min_w(phone::TOUCH) } else { button.min_h(28.0).hover(t.tint(0.05)) }
}

pub fn title(t: Theme, name: &'static str) -> El {
    text(name).key(name).role("heading").font(font(13.5, 11.0, by(620.0, 600.0))).color(t.soft()).px(by(6.0, 8.0)).pt(by(10.0, 7.0)).pb(3.0)
}

pub fn group(t: Theme) -> El {
    let round = by(14.0, 9.0);
    col().w_full().radius(round).fill(t.tint(0.045)).clip_rounded(round)
}

/// A row, with small print under its name and something at its end.
pub fn line(t: Theme, key: impl Into<String>, name: impl Into<String>, more: Option<String>, can: bool) -> El {
    let name = name.into();
    let ink = if can { t.ink() } else { t.soft().alpha(0.6) };
    let named = text(name.clone()).font(font(16.0, 13.0, 540.0)).color(ink).w_full();
    let mut words = col().grow(1.0).shrink().min_w(0.0).py(by(6.0, 4.5)).child(if phone::is_on() { named.wrap() } else { named.truncate() });
    let height = if more.is_some() { 39.0 } else { 32.0 };
    if let Some(more) = more {
        words = words.child(text(more).font(font(13.5, 11.5, 450.0)).color(t.soft()).wrap().w_full());
    }
    let row = button(t, key, name).disabled(!can).w_full().min_h(by(54.0, height)).justify_start().px(by(14.0, 11.0)).gap(by(12.0, 10.0));
    if can { row.child(words) } else { row.hover(t.tint(0.0)).press(t.tint(0.0)).child(words) }
}

fn flip(t: Theme, on: bool, can: bool) -> El {
    let (w, d, inset) = (by(44.0, 28.0), by(20.0, 12.0), by(3.0, 2.0));
    let knob = el().absolute(if on { w - d - inset } else { inset }, inset).size(d, d).radius(d / 2.0).fill(Color::srgb(0xffffff));
    let h = d + 2.0 * inset;
    el().size(w, h).radius(h / 2.0).fill(if on { t.accent() } else { t.tint(0.2) }).opacity(if can { 1.0 } else { 0.4 }).child(knob)
}

/// A row with a switch at its end. The caller says what a press does.
pub fn flip_line(t: Theme, key: impl Into<String>, name: impl Into<String>, more: Option<String>, on: bool, can: bool) -> El {
    line(t, key, name, more, can).role("switch").checked(on).child(flip(t, on, can))
}

pub fn switch(s: &State, command: Command, more: Option<String>) -> El {
    let (on, can) = (s.is_on(command) == Some(true), s.can(command));
    flip_line(s.theme, command.name(), command.name(), more, on, can).on_press(move |s: &mut State, tx: &mut Tx| s.run(command, tx))
}

/// One to choose, with what it means under it, so that no one has to know its name already.
pub fn choice(t: Theme, name: impl Into<String>, more: Option<String>, on: bool, can: bool) -> El {
    let name = name.into();
    line(t, name.clone(), name, more, can).role("radio").checked(on).fill(t.tint(if on { 0.08 } else { 0.0 })).children(on.then(|| icon(TICK, t.accent())))
}

/// A few to choose from, side by side. Fill it with [`chip`]s.
pub fn chips(t: Theme, label: &'static str) -> El {
    row().key(label).role("radiogroup").label(label).w_full().padding(by(3.0, 2.5)).gap(by(2.0, 1.0)).radius(by(13.0, 9.0)).fill(t.tint(0.05)).flex_wrap()
}

/// One of a few to choose from.
pub fn chip(t: Theme, shown: impl Into<String>, spoken: &'static str, on: bool) -> El {
    let weight = by(if on { 620.0 } else { 520.0 }, 560.0);
    let font = if phone::is_on() { phone::bar_font(14.0, weight) } else { TextStyle::new(11.5, weight) };
    button(t, spoken, spoken)
        .role("radio")
        .checked(on)
        .min_h(by(44.0, 25.0))
        .px(by(12.0, 9.0))
        .radius(by(11.0, 7.0))
        .fill(if on { t.chosen() } else { t.tint(0.0) })
        .child(text(shown.into()).font(font).color(if on { t.ink() } else { t.soft() }))
}

/// Small print under a group.
pub fn note(t: Theme, words: impl Into<String>) -> El {
    text(words.into()).font(font(13.5, 11.5, 450.0)).color(t.soft()).wrap().w_full().px(by(6.0, 8.0)).py(2.0)
}

/// A button that steps something up or down, or back or onward.
pub fn stepper(s: &State, key: &'static str, command: Command, path: &'static str) -> El {
    let (t, can) = (s.theme, s.can(command));
    let button = button(t, key, command.name())
        .size(by(phone::TOUCH, 28.0), by(phone::TOUCH, 28.0))
        .radius(by(12.0, 8.0))
        .fill(t.tint(0.08))
        .disabled(!can)
        .opacity(if can { 1.0 } else { 0.4 });
    button.on_press(move |s: &mut State, tx: &mut Tx| s.run(command, tx)).child(icon(path, t.ink()))
}

/// A row that leads somewhere else.
pub fn onward(t: Theme, key: impl Into<String>, name: impl Into<String>, more: Option<String>) -> El {
    line(t, key, name, more, true).child(icon(icons::ONWARD, t.soft()))
}
