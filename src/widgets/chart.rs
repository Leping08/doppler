//! The next 24 hours as two lines, one over the other on the same clock: the temperature, and the chance of rain or snow. They have
//! a scale each, so they never share one plot, where crossing would seem to mean something.

use rune::Color;

use super::layout::{FADED, Look, PAD, line};
use super::picture::{Align, Mark, Picture, height, width};
use super::{Told, degrees, foot, share};
use crate::ui::week::hours::smooth;
use crate::week::read::Period;

/// The hours from now to this time tomorrow.
const HOURS: usize = 25;
const LINE: f32 = 2.0;
/// How far a written-out hour's dot reaches.
const DOT: f32 = 2.6;

/// Where the hours are across the widget.
struct Clock<'a> {
    hours: &'a [Period],
    left: f32,
    right: f32,
}

impl Clock<'_> {
    fn x(&self, i: usize) -> f32 {
        self.left + (self.right - self.left) * i as f32 / (self.hours.len() - 1) as f32
    }
}

/// One of the two lines.
struct Plot {
    title: &'static str,
    color: Color,
    /// The top and bottom of all it has, with its title, and how high up each hour is, from 0 to 1.
    top: f32,
    bottom: f32,
    up: Vec<Option<f32>>,
    figures: Vec<String>,
    filled: bool,
}

pub fn draw(p: &mut Picture, look: &Look, told: &Told) {
    // Six lines of words and two of the chart's own have to go over each other, however large the words are.
    let largest = (look.size[1] - 2.0 * look.margin() - 44.0) / (6.0 * height(12.0));
    let look = &Look { words: look.words.min(largest.max(0.8)), ..*look };
    let (t, [w, h]) = (look.theme, look.size);
    let hours = &told.hours[..told.hours.len().min(HOURS)];
    let (left, right) = (PAD, w - PAD);
    let (name, small) = (look.sized(16.0), look.sized(12.0));
    let (from_top, to_bottom) = (look.margin(), h - look.margin());
    // The hours stay under the lines, and the time it's from never goes. The name moves down there when the lines need its room.
    let feet = to_bottom - height(small);
    let axis = feet - height(small) - 2.0;
    let under = from_top + height(name) + 4.0;
    let has_head = axis - under >= 2.0 * (2.0 * height(small) + 24.0);
    let top = if has_head { under } else { from_top };
    if has_head {
        line(p, told.name, [left, from_top, right, under - 4.0], Align::Left, name, 700, t.ink());
        const SPAN: &str = "Next 24 hours";
        if width(told.name, name) + width(SPAN, small) + 14.0 <= look.wide() {
            line(p, SPAN, [left, from_top, right, under - 4.0], Align::Right, small, 400, t.soft());
        }
        foot(p, look, told, [left, feet, right, feet + height(small)]);
    } else {
        // Whose it is goes beside the time, since there's no other room for it.
        let words = if told.is_old { format!("{}: not updated since {}", told.name, told.when) } else { format!("{}, from {}", told.name, told.made) };
        line(p, words, [left, feet, right, feet + height(small)], Align::Left, small, 500, if told.is_old { t.amber() } else { t.soft() });
    }

    let from = p.next();
    // Room for half a figure at each end.
    let clock = Clock { hours, left: left + look.sized(11.0), right: right - look.sized(11.0) };
    let middle = top + (axis - 4.0 - top) * 0.52;
    let plots = [temperature(look, told, hours, [top, middle - 4.0]), rain(look, hours, [middle, axis - 4.0])];
    let marked = marked(told, &clock, look);
    for &i in &marked {
        let x = clock.x(i);
        let color = t.ink().alpha(if starts_a_day(told, &hours[i]) { 0.22 } else { 0.08 });
        for plot in &plots {
            p.line(vec![[x, plot.top + height(small) + 2.0], [x, plot.bottom]], 1.0, color);
        }
    }
    for plot in &plots {
        plot.draw(p, look, &clock, &marked);
    }
    times(p, look, told, &clock, &marked, axis);
    if told.is_old {
        p.fade(from.., FADED);
    }
}

fn temperature(look: &Look, told: &Told, hours: &[Period], [top, bottom]: [f32; 2]) -> Plot {
    let all = || hours.iter().filter_map(|hour| hour.temperature);
    let (low, high) = (all().fold(f64::MAX, f64::min), all().fold(f64::MIN, f64::max));
    // A few degrees aren't made to look like many.
    let (floor, span) = if high - low < 6.0 { ((high + low) / 2.0 - 3.0, 6.0) } else { (low, high - low) };
    Plot {
        title: "Temperature",
        color: look.theme.warmth(),
        top,
        bottom,
        up: hours.iter().map(|hour| hour.temperature.map(|c| ((c - floor) / span) as f32)).collect(),
        figures: hours.iter().map(|hour| hour.temperature.map_or_else(String::new, |c| degrees(told.units, c))).collect(),
        filled: false,
    }
}

fn rain(look: &Look, hours: &[Period], [top, bottom]: [f32; 2]) -> Plot {
    Plot {
        title: "Chance of rain or snow",
        color: look.theme.accent(),
        top,
        bottom,
        up: hours.iter().map(|hour| hour.chance.map(|chance| chance as f32 / 100.0)).collect(),
        figures: hours.iter().map(|hour| share(hour.chance)).collect(),
        filled: true,
    }
}

/// The time under each hour that's written out.
fn times(p: &mut Picture, look: &Look, told: &Told, clock: &Clock, marked: &[usize], axis: f32) {
    let (t, small) = (look.theme, look.sized(12.0));
    for &i in marked {
        let (x, half) = (clock.x(i), look.sized(24.0));
        let there = told.forecast.there(clock.hours[i].starts);
        // Midnight is told by the day it begins, so that no one takes tomorrow for today.
        let (words, weight, color) = if starts_a_day(told, &clock.hours[i]) {
            (there.strftime("%a").to_string(), 700, t.ink())
        } else {
            (there.strftime("%-I %p").to_string(), 400, t.soft())
        };
        line(p, words, [x - half, axis, x + half, axis + height(small)], Align::Middle, look.sized(11.5), weight, color);
    }
}

fn starts_a_day(told: &Told, hour: &Period) -> bool {
    told.forecast.there(hour.starts).hour() == 0
}

/// The hours that are written out: every third on the clock there, or fewer when their words wouldn't have room.
fn marked(told: &Told, clock: &Clock, look: &Look) -> Vec<usize> {
    let hour_w = (clock.right - clock.left) / (clock.hours.len() - 1) as f32;
    let every = [3, 6].into_iter().find(|n| hour_w * *n as f32 >= width("12 AM", look.sized(11.5)) + 3.0).unwrap_or(12);
    (0..clock.hours.len()).filter(|&i| (told.forecast.there(clock.hours[i].starts).hour() as usize).is_multiple_of(every)).collect()
}

impl Plot {
    fn draw(&self, p: &mut Picture, look: &Look, clock: &Clock, marked: &[usize]) {
        let (t, small) = (look.theme, look.sized(12.0));
        let middle = self.top + height(small) / 2.0;
        p.line(vec![[PAD + 1.0, middle], [PAD + 13.0, middle]], LINE + 0.5, self.color);
        line(p, self.title, [PAD + 19.0, self.top, look.size[0] - PAD, self.top + height(small)], Align::Left, small, 500, t.soft());

        // Figures go above the line, and none goes over the title.
        let (ceiling, ground) = (self.top + 2.0 * height(small) + 4.0, self.bottom - LINE / 2.0);
        let point = |i: usize| self.up[i].map(|up| [clock.x(i), ground - (ground - ceiling) * up]);
        let points: Vec<[f32; 2]> = (0..self.up.len()).filter_map(point).collect();
        let mut curve = smooth(&points);
        // Rounding a corner mustn't take it past what the scale has.
        curve.iter_mut().for_each(|[_, y]| *y = y.clamp(ceiling.min(ground), ground));
        if self.filled {
            p.line(vec![[clock.left, ground], [clock.right, ground]], 1.0, t.ink().alpha(0.16));
            if let (Some(first), Some(last)) = (curve.first(), curve.last()) {
                let points = [[first[0], ground]].into_iter().chain(curve.iter().copied()).chain([[last[0], ground]]).collect();
                p.marks.push(Mark::Shape { points, color: self.color.alpha(0.18) });
            }
        }
        // How high the line gets between two places across, so that no figure is struck through.
        let highest = |from: f32, to: f32| curve.iter().filter(|[x, _]| (from..=to).contains(x)).map(|[_, y]| *y).fold(f32::MAX, f32::min);
        for &i in marked {
            let Some([x, y]) = point(i) else { continue };
            let half = width(&self.figures[i], small) / 2.0 + 1.0;
            // Beside a steep stretch it sits on the side that's lower.
            let (middle, foot) = [0.0, half, -half]
                .map(|aside| x + aside)
                .map(|middle| (middle, highest(middle - half, middle + half).min(y) - 3.0))
                .into_iter()
                .reduce(|best, one| if one.1 > best.1 + 3.0 { one } else { best })
                .expect("there are three");
            p.fill([x - DOT, y - DOT, x + DOT, y + DOT], DOT, self.color);
            line(p, self.figures[i].as_str(), [middle - half - 4.0, foot - height(small), middle + half + 4.0, foot], Align::Middle, small, 600, t.ink());
        }
        p.line(curve, LINE, self.color);
    }
}
