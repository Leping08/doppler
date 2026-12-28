//! A forecast's timeline: the days and hours ahead, which run each comes from, and where in them the map is.

use super::*;

pub fn timeline(s: &State, now: &Zoned) -> El {
    const GAP: f32 = 10.0;
    let steps = s.forecast.timeline(now.timestamp().as_millisecond());
    let track = WIDE - playing::W - GAP;
    row().key("timeline").w_full().h(30.0).gap(GAP).items_center().child(playing::buttons(s)).child(scrubber(s, &steps, track, now))
}

/// Midnights between two times, where the user is.
pub fn midnights(from: i64, to: i64, now: &Zoned) -> Vec<Zoned> {
    let Ok(first) = at(from, now).start_of_day() else { return Vec::new() };
    let days = (1..).map_while(|day| first.checked_add(day.days()).ok()?.start_of_day().ok());
    days.take_while(|day| day.timestamp().as_millisecond() <= to).take(20).collect()
}

/// The timeline as it's drawn, and how many points long it is.
struct Line<'a> {
    steps: &'a [Step],
    span: f32,
}

impl Line<'_> {
    const INSET: f32 = 7.0;
    /// How far down the track it is.
    const DOWN: f32 = 20.0;

    /// How far along the track a time goes, so that wider steps look wider.
    fn place(&self, ms: i64) -> f32 {
        Self::INSET + along_steps(self.steps, ms).clamp(0.0, 1.0) * self.span
    }
}

fn scrubber(s: &State, steps: &[Step], width: f32, now: &Zoned) -> El {
    let t = s.theme;
    let line = Line { steps, span: width - 2.0 * Line::INSET };
    let index = s.forecast.index(steps);
    let track = el()
        .key("scrubber")
        .role("slider")
        .label("Forecast time")
        .range_value(index as f64, 0.0, steps.len().saturating_sub(1) as f64)
        .w(width)
        .h(30.0)
        .radius(8.0)
        .focusable(true)
        .on_step(|s: &mut State, by, _| s.step_forecast(by))
        .on_drag(|s: &mut State, d, tx| {
            tx.instant();
            s.scrub_forecast((d.x - Line::INSET) / (d.w - 2.0 * Line::INSET));
        })
        .child(still(el().key("line").absolute(Line::INSET, Line::DOWN - 1.5).w(line.span).h(3.0).radius(1.5).fill(t.tint(0.09))));
    let (Some(first), Some(last)) = (steps.first(), steps.last()) else { return track };
    let days = midnights(first.ms, last.ms, now);
    let track = with_days(track, &line, at(first.ms, now), &days, t);
    let track = with_marks(with_run_changes(track, &line, t), &line, last.ms - first.ms, s);
    let knob = el().key("knob").absolute(line.place(steps[index].ms) - 5.5, Line::DOWN - 5.5).size(11.0, 11.0).radius(5.5).fill(t.forecast_ink());
    track.child(still(knob.outline(2.0, 0.0, t.surface())))
}

fn still(el: El) -> El {
    el.frame_motion(Anim::INSTANT).inert()
}

/// Days are named over their own stretch of the line, where there's room.
fn with_days(mut track: El, line: &Line, first: Zoned, days: &[Zoned], t: Theme) -> El {
    let starts: Vec<f32> = std::iter::once(Line::INSET).chain(days.iter().map(|day| line.place(day.timestamp().as_millisecond()))).collect();
    for (i, x) in starts.iter().enumerate() {
        let room = starts.get(i + 1).copied().unwrap_or(Line::INSET + line.span) - x;
        if i > 0 {
            track = track.child(still(el().key(format!("day-line-{i}")).absolute(x - 0.5, 1.0).w(1.0).h(14.0).fill(t.tint(0.22))));
        }
        if room >= 27.0 {
            let name = if i == 0 { &first } else { &days[i - 1] }.strftime("%a").to_string();
            let place = row().key(format!("day-{i}")).absolute(x + if i == 0 { 0.0 } else { 4.0 }, 0.5);
            track = track.child(still(place.child(text(name).font(TICK).color(t.soft()))));
        }
    }
    track
}

/// A stroke between two times that come from different runs.
fn with_run_changes(mut track: El, line: &Line, t: Theme) -> El {
    let runs = |step: &Step| step.from.map(|from| from.map(|from| from.run.ms));
    for pair in line.steps.windows(2).filter(|pair| runs(&pair[0]) != runs(&pair[1])) {
        let x = (line.place(pair[0].ms) + line.place(pair[1].ms)) / 2.0;
        let stroke = el().key(format!("run-{}", pair[1].ms)).absolute(x - 1.0, Line::DOWN - 7.0).w(2.0).h(14.0).radius(1.0);
        track = track.child(still(stroke.fill(t.forecast_ink())));
    }
    track
}

/// Every time there is. Quarter hours have shorter marks, and those loaded stand out.
fn with_marks(mut track: El, line: &Line, lasts_ms: i64, s: &State) -> El {
    // Hundreds of hours need thinner marks.
    let hours = line.steps.iter().filter(|step| is_on_hour(step)).count();
    let hour = if line.span / hours as f32 > 5.0 { 2.0 } else { 1.0 };
    // Quarters stay apart even where an hour is only a few points wide.
    let quarter = (line.span / (lasts_ms as f32 / HOUR_MS as f32) / 10.0).clamp(0.5, 1.0);
    for step in line.steps {
        let (thick, tall) = if is_on_hour(step) { (hour, 7.0) } else { (quarter, 3.0) };
        let mark = el().key(format!("mark-{}", step.ms)).absolute(line.place(step.ms) - thick / 2.0, Line::DOWN - tall / 2.0);
        let color = s.theme.tint(if s.forecast.has(step) { 0.62 } else { 0.2 });
        track = track.child(still(mark.w(thick).h(tall).radius(thick / 2.0).fill(color)));
    }
    track
}

fn is_on_hour(step: &Step) -> bool {
    step.ms % HOUR_MS == 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::forecast::tests::ms;

    #[test]
    fn days_change_at_midnight_where_the_user_is_even_as_clocks_change() {
        // Clocks go back on 1 November 2026, a day of 25 hours.
        let now: Zoned = "2026-10-31T09:00[America/New_York]".parse().unwrap();
        let found = midnights(ms("2026-10-31T14:00:00Z"), ms("2026-11-03T04:00:00Z"), &now);
        let found: Vec<i64> = found.iter().map(|day| day.timestamp().as_millisecond()).collect();
        assert_eq!(found, [ms("2026-11-01T04:00:00Z"), ms("2026-11-02T05:00:00Z")]);
    }
}
