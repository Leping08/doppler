//! One day by the hour: the temperature as a line, and the chance of rain along its foot.

use super::*;

/// The temperature along a stretch of time.
struct Line<'a> {
    hours: &'a [Period],
    /// The time at its left and its right.
    from: i64,
    to: i64,
    size: [f32; 2],
    /// Kept clear for words above and below the line.
    room: [f32; 2],
}

impl Line<'_> {
    fn x(&self, at: Timestamp) -> f32 {
        (at.as_second() - self.from) as f32 / (self.to - self.from) as f32 * self.size[0]
    }

    /// Where each hour that has a temperature is.
    fn points(&self) -> Vec<Option<[f32; 2]>> {
        let all = || self.hours.iter().filter_map(|hour| hour.temperature);
        let (low, high) = (all().fold(f64::MAX, f64::min), all().fold(f64::MIN, f64::max));
        let tall = self.size[1] - self.room[0] - self.room[1];
        // A few degrees aren't made to look like many.
        let up = |celsius: f64| ((celsius - low) / (high - low).max(3.0)) as f32;
        self.hours.iter().map(|hour| Some([self.x(hour.starts), self.room[0] + tall * (1.0 - up(hour.temperature?))])).collect()
    }

    fn draw(&self, t: Theme, points: &[Option<[f32; 2]>]) -> El {
        let [w, h] = self.size;
        let mut shape = Shape::new();
        // Certain rain would fill what's under the line.
        let rain: Vec<[f32; 2]> =
            self.hours.iter().map(|hour| [self.x(hour.starts), h - (self.room[1] - 4.0) * hour.chance.unwrap_or(0) as f32 / 100.0]).collect();
        if let (Some(first), Some(last)) = (rain.first(), rain.last()) {
            let area: Vec<[f32; 2]> = [[first[0], h]].into_iter().chain(rain.iter().copied()).chain([[last[0], h]]).collect();
            shape = shape.fill(area, t.accent().alpha(0.28));
        }
        let points: Vec<[f32; 2]> = points.iter().copied().flatten().collect();
        canvas(shape.stroke(smooth(&points), 2.0, t.warm())).size(w, h).absolute(0.0, 0.0).inert()
    }
}

/// Rounds the corners off a line through some points.
pub fn smooth(points: &[[f32; 2]]) -> Vec<[f32; 2]> {
    const STEPS: usize = 5;
    let at = |i: isize| points[i.clamp(0, points.len() as isize - 1) as usize];
    let mut line = Vec::with_capacity(points.len() * STEPS);
    for i in 0..points.len().saturating_sub(1) as isize {
        let [a, b, c, d] = [at(i - 1), at(i), at(i + 1), at(i + 2)];
        for step in 0..STEPS {
            let u = step as f32 / STEPS as f32;
            line.push(std::array::from_fn(|k| {
                0.5 * (2.0 * b[k]
                    + (c[k] - a[k]) * u
                    + (2.0 * a[k] - 5.0 * b[k] + 4.0 * c[k] - d[k]) * u * u
                    + (3.0 * b[k] - a[k] - 3.0 * c[k] + d[k]) * u * u * u)
            }));
        }
    }
    line.extend(points.last());
    line
}

/// Words centred on a point across.
fn centred(key: String, x: f32, y: f32, words: String, style: TextStyle, color: Color) -> El {
    const W: f32 = 64.0;
    row().key(key).absolute(x - W / 2.0, y).w(W).justify_center().inert().child(text(words).font(style).color(color))
}

/// The hours that are left of a day, with the temperature, the time and the chance of rain.
pub(super) fn chart(s: &State, told: &Told, day: &Day, w: f32) -> El {
    let (t, hours) = (s.theme, day.hours(told.hours, told.now));
    let (Some(first), Some(last)) = (hours.first(), hours.last()) else {
        let words = if !told.hours.is_empty() {
            ("There are no temperatures by the hour this far ahead.", false)
        } else if told.on.trouble.is_some() {
            ("Can\u{2019}t get the temperatures by the hour. Trying again.", true)
        } else {
            ("Getting the temperatures by the hour", false)
        };
        return say(s, words);
    };
    let is_wet = hours.iter().any(|hour| !is_dry(hour.chance));
    let (inset, foot) = (grow(16.0), grow(if is_wet { 33.0 } else { 18.0 }));
    let (wide, tall) = (w - 2.0 * inset, grow(84.0));
    // An evening isn't stretched across it all.
    let to = last.starts.as_second().max(first.starts.as_second() + 6 * 3600);
    let line = Line { hours, from: first.starts.as_second(), to, size: [wide, tall], room: [grow(22.0), grow(20.0)] };
    let points = line.points();
    let mut chart = el().w(wide).h(tall + foot).child(line.draw(t, &points));
    // Every three hours, or fewer where the words wouldn't have room: a time is wider than a temperature.
    let hour_w = wide / ((to - first.starts.as_second()) as f32 / 3600.0);
    let every = |points: f32| [3, 6].into_iter().find(|n| hour_w * *n as f32 >= points * face(1.0, 0.0).size).unwrap_or(12);
    let (degrees, times) = (every(26.0), every(36.0));
    for (i, (hour, point)) in hours.iter().zip(&points).enumerate() {
        let x = line.x(hour.starts);
        if let (Some(celsius), Some([_, y]), 0) = (hour.temperature, point, i % degrees) {
            chart = chart.child(centred(format!("degrees-{i}"), x, y - grow(20.0), s.units.temperature(celsius), face(12.0, 600.0), t.ink()));
        }
        if i % times != 0 {
            continue;
        }
        let at = if hour.starts <= told.now { "Now".into() } else { told.hour(hour.starts) };
        chart = chart.child(centred(format!("hour-{i}"), x, tall + grow(3.0), at, face(10.5, 480.0), t.soft()));
        if let Some(chance) = chance(hour.chance).filter(|_| !is_dry(hour.chance)) {
            chart = chart.child(centred(format!("chance-{i}"), x, tall + grow(18.0), chance, face(10.5, 580.0), t.accent()));
        }
    }
    row().w(w).px(inset).child(chart)
}
