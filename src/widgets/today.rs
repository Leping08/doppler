//! One day: its high and low, and the chance of rain or snow.

use super::layout::{FADED, KEPT, Look, PAD, Row, line, stack, that_fits};
use super::picture::{Align, Picture, height, width};
use super::{Told, degrees, share};
use crate::ui::week::is_dry;

/// Lower than this at the usual size of words, everything goes in a few lines beside the picture.
const LOW: f32 = 128.0;

pub fn draw(p: &mut Picture, look: &Look, told: &Told) {
    if look.size[1] < LOW * look.words.max(1.0) { small(p, look, told) } else { whole(p, look, told) }
}

fn from(told: &Told) -> String {
    format!("From {}", told.made)
}

fn whole(p: &mut Picture, look: &Look, told: &Told) {
    let (t, day) = (look.theme, told.days[0]);
    let (left, right) = (PAD, look.size[0] - PAD);
    let name = look.sized(16.0);
    let mut top = look.margin();
    line(p, told.name, [left, top, right, top + height(name)], Align::Left, name, 700, t.ink());
    top += height(name);

    let foot_top = age(p, look, told, top);

    // With the day over, tonight's low is what's left to come.
    let (which, main) = day.high().map_or(("Low", day.low()), |high| ("High", Some(high)));
    let (label, figure, row) = (look.sized(14.0), look.large(44.0), look.sized(14.5));
    let low = day.high().and(day.low());
    let rows = [Row(height(label), 1), Row(height(label) * 0.85 + figure, KEPT), Row(if low.is_some() { height(row) } else { 0.0 }, 2), Row(height(row), 3)];
    let marks = p.next();
    let [date, big, lows, chance] = stack(rows, top + 2.0, foot_top - 4.0);
    if let Some(y) = date {
        line(p, day.date.strftime("%a, %b %-d").to_string(), [left, y, right, y + height(label)], Align::Left, label, 400, t.soft());
    }
    if let Some(y) = big {
        let words = told.degrees(main);
        // The figure matters more than the picture of the weather, which gets smaller for it or goes.
        let icon = Some(look.large(40.0).min(look.wide() - width(&words, figure) - 9.0)).filter(|size| *size >= 24.0);
        let (beside, foot) = (left + icon.map_or(0.0, |icon| icon + 9.0), y + height(label) * 0.85);
        // Without its date it still has to say which day it is.
        let (label_words, from) =
            if date.is_some() { (which.to_owned(), beside) } else { (format!("{} {}", day.date.strftime("%a"), which.to_lowercase()), left) };
        line(p, label_words, [from, y, right, y + height(label)], Align::Left, label, 400, t.soft());
        line(p, words, [beside, foot, right + PAD / 2.0, foot + figure], Align::Left, figure, 700, t.ink());
        if let Some(icon) = icon {
            p.sky(t, day.main().kind, day.main().by_day, [left + icon / 2.0, foot + figure * 0.48], icon);
        }
    }
    let mut pair = |y: f32, words: String, figure: String, color| {
        let room = look.wide() - width(&figure, row) - 6.0;
        line(p, words, [left, y, left + room, y + height(row)], Align::Left, row, 400, t.soft());
        line(p, figure, [left, y, right, y + height(row)], Align::Right, row, 700, color);
    };
    if let (Some(y), Some(low)) = (lows, low) {
        pair(y, "Low".into(), degrees(told.units, low), t.ink());
    }
    if let Some(y) = chance {
        let room = look.wide() - width(&share(day.chance()), row) - 6.0;
        let words = that_fits(["Rain or snow".into(), "Rain/snow".into()], room, row);
        pair(y, words, share(day.chance()), if is_dry(day.chance()) { t.ink() } else { t.accent() });
    }
    if told.is_old {
        p.fade(marks.., FADED);
    }
}

/// When it's from, at the bottom, on two lines if there's room below the name, or if it's old and too long for one. It says where that starts.
fn age(p: &mut Picture, look: &Look, told: &Told, top: f32) -> f32 {
    let (t, [w, h]) = (look.theme, look.size);
    let (left, right, bottom) = (PAD, w - PAD, h - look.margin());
    let size = look.sized(12.5);
    let made = from(told);
    // One that's old has to say so. Who made it can go when there isn't room, since the app says so too.
    let (words, one, weight, color) = if told.is_old {
        (["Not updated since", &told.when], format!("Not updated since {}", told.when), 600, t.amber())
    } else {
        (["Weather Service", &made], from(told), 400, t.soft())
    };
    let is_tall = bottom - top > look.sized(150.0);
    if !is_tall && !(told.is_old && width(&one, size) > look.wide()) {
        let starts = bottom - height(size);
        line(p, one, [left, starts, right, bottom], Align::Left, size, weight, color);
        return starts;
    }
    let starts = bottom - 2.0 * height(size);
    for (i, words) in words.into_iter().enumerate() {
        let y = starts + i as f32 * height(size);
        line(p, words, [left, y, right, y + height(size)], Align::Left, size, weight, color);
    }
    starts
}

fn small(p: &mut Picture, look: &Look, told: &Told) {
    let (t, day, [w, h]) = (look.theme, told.days[0], look.size);
    let pad = PAD.min(w * 0.08);
    let icon = (h * 0.34).clamp(22.0, 34.0);
    let (left, right) = (pad + icon + 9.0, w - pad);
    let (name, figure, foot) = (look.sized(13.0), look.large(17.0), look.sized(12.0));
    let color = if told.is_old { t.amber() } else { t.soft() };
    let marks = p.next();
    p.sky(t, day.main().kind, day.main().by_day, [pad + icon / 2.0, h / 2.0], icon);
    let figures = match (day.high(), day.low()) {
        (Some(high), Some(low)) => format!("{} / {}", degrees(told.units, high), degrees(told.units, low)),
        (high, low) => told.degrees(high.or(low)),
    };
    let short = day.date.strftime("%a").to_string();
    let words = that_fits([format!("{short} {figures}, {}", share(day.chance())), format!("{short} {figures}"), figures.clone()], right - left, figure);
    let [names, middle, feet] = stack([Row(height(name), 1), Row(height(figure), KEPT), Row(height(foot), KEPT)], look.margin(), h - look.margin());
    if let Some(y) = middle {
        line(p, words, [left, y, right, y + height(figure)], Align::Left, figure, 700, t.ink());
    }
    if told.is_old {
        p.fade(marks.., FADED);
    }
    if let Some(y) = names {
        line(p, told.name, [left, y, right, y + height(name)], Align::Left, name, 600, t.ink());
    }
    if let Some(y) = feet {
        let words = if told.is_old { [format!("Not updated since {}", told.when), format!("Old: {}", told.when)] } else { [from(told), told.made.clone()] };
        line(p, that_fits(words, right - left, foot), [left, y, right, y + height(foot)], Align::Left, foot, if told.is_old { 600 } else { 400 }, color);
    }
}
