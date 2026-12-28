//! The next days side by side, or with room for more of them, a row for each.

use super::layout::{FADED, KEPT, Look, PAD, Row, line, stack};
use super::picture::{Align, Picture, height, width};
use super::{Told, degrees, foot, share};
use crate::ui::week::is_dry;

pub fn draw(p: &mut Picture, look: &Look, told: &Told) {
    let (t, [w, h]) = (look.theme, look.size);
    let (left, right) = (PAD, w - PAD);
    let (name, small) = (look.sized(16.0), look.sized(12.0));
    let top = look.margin();
    let under = top + height(name);
    let foot_top = h - look.margin() - height(small);
    foot(p, look, told, [left, foot_top, right, foot_top + height(small)]);

    let from = p.next();
    let (area, row) = ([left, under + 4.0, right, foot_top - 4.0], look.sized(29.0));
    let is_tall = area[3] - area[1] >= row * 5.0;
    let across = Across::new(look).filter(|_| is_tall);
    let has_chance = if let Some(across) = across { rows(p, look, told, area, row, across) } else { columns(p, look, told, area) };
    if told.is_old {
        p.fade(from.., FADED);
    }

    line(p, told.name, [left, top, right, under], Align::Left, name, 700, t.ink());
    // What the figures are, in the order they come.
    let keys = if has_chance { ["High, low, chance of rain or snow", "High, low, rain or snow"] } else { ["High, low", ""] };
    let room = look.wide() - width(told.name, name) - 12.0;
    if let Some(key) = keys.into_iter().find(|key| !key.is_empty() && width(key, small) <= room) {
        line(p, key, [left, top, right, under], Align::Right, small, 400, t.soft());
    }
}

/// It says whether the chance of rain or snow had room.
fn columns(p: &mut Picture, look: &Look, told: &Told, [left, top, right, bottom]: [f32; 4]) -> bool {
    let t = look.theme;
    let most = ((right - left) / look.sized(58.0)).floor().max(2.0) as usize;
    let days = &told.days[..told.days.len().min(most)];
    let across = (right - left) / days.len() as f32;
    let [name, high, low, chance] = [14.5, 17.0, 15.5, 13.0].map(|size| look.sized(size));
    let icon = look.large(27.0);
    let places = stack([Row(height(name), KEPT), Row(icon, 1), Row(height(high), KEPT), Row(height(low), 3), Row(height(chance), 2)], top, bottom);
    for (i, day) in days.iter().enumerate() {
        let (from, to) = (left + across * i as f32, left + across * (i + 1) as f32);
        let mut write = |y: Option<f32>, words: String, size: f32, weight, color| {
            if let Some(y) = y {
                line(p, words, [from, y, to, y + height(size)], Align::Middle, size, weight, color);
            }
        };
        let figure = |celsius: Option<f64>| celsius.map_or("\u{2013}".into(), |c| degrees(told.units, c));
        write(places[0], day.date.strftime("%a").to_string(), name, 600, t.ink());
        write(places[2], figure(day.high()), high, 700, t.ink());
        write(places[3], figure(day.low()), low, 400, t.soft());
        let dry = is_dry(day.chance());
        write(places[4], share(day.chance()), chance, if dry { 400 } else { 600 }, if dry { t.soft() } else { t.accent() });
        if let Some(y) = places[1] {
            p.sky(t, day.main().kind, day.main().by_day, [(from + to) / 2.0, y + icon / 2.0], icon);
        }
    }
    places[4].is_some()
}

/// Where a row's figures end, and the middle of its picture of the weather when that has room.
struct Across {
    high: f32,
    low: f32,
    icon: Option<f32>,
}

const NAME: f32 = 15.0;
const HIGH: f32 = 16.5;
const LOW: f32 = 15.5;
const ICON: f32 = 24.0;

impl Across {
    fn new(look: &Look) -> Option<Self> {
        const LEAST: f32 = 7.0;
        let [name, high, low, chance] =
            [("Wed", NAME), ("100\u{b0}", HIGH), ("100\u{b0}", LOW), ("100%", LOW)].map(|(words, size)| width(words, look.sized(size)));
        let icon = look.large(ICON);
        let over = look.wide() - name - high - low - chance;
        let (gap, has_icon) = if over - icon >= 4.0 * LEAST { ((over - icon) / 4.0, true) } else { (over / 3.0, false) };
        let gap = (gap >= LEAST).then(|| gap.min(13.0))?;
        let low_at = look.size[0] - PAD - chance - gap;
        let high_at = low_at - low - gap;
        Some(Self { high: high_at, low: low_at, icon: has_icon.then(|| high_at - high - gap - icon / 2.0) })
    }
}

fn rows(p: &mut Picture, look: &Look, told: &Told, [left, top, right, bottom]: [f32; 4], row: f32, across: Across) -> bool {
    let t = look.theme;
    let days = &told.days[..told.days.len().min(((bottom - top) / row).floor() as usize)];
    let tall = (bottom - top) / days.len() as f32;
    let [name, high, low] = [NAME, HIGH, LOW].map(|size| look.sized(size));
    for (i, day) in days.iter().enumerate() {
        let (from, to) = (top + tall * i as f32, top + tall * (i + 1) as f32);
        let mut write = |words: String, edge: f32, size: f32, weight, color| line(p, words, [left, from, edge, to], Align::Right, size, weight, color);
        let figure = |celsius: Option<f64>| celsius.map_or("\u{2013}".into(), |c| degrees(told.units, c));
        write(figure(day.high()), across.high, high, 700, t.ink());
        write(figure(day.low()), across.low, low, 400, t.soft());
        let dry = is_dry(day.chance());
        write(share(day.chance()), right, low, if dry { 400 } else { 600 }, if dry { t.soft() } else { t.accent() });
        line(p, day.date.strftime("%a").to_string(), [left, from, right, to], Align::Left, name, 600, t.ink());
        if let Some(x) = across.icon {
            p.sky(t, day.main().kind, day.main().by_day, [x, (from + to) / 2.0], look.large(ICON));
        }
    }
    true
}
