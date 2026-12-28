//! The timeline on a phone: play, the past hour or the days ahead to drag along, and the time on show. Rainfall has its periods there.

use super::super::rows::chip;
use super::parts::touch;
use super::*;
use crate::recovery::now_ms;
use crate::satellite::Status;

/// Play, the timeline and the time, in one row this wide. Rainfall has no timeline, and has its periods here.
pub fn timeline(s: &State, width: f32) -> El {
    if let Some(period) = s.rainfall.shown {
        return row().key("timeline").w(width).min_h(TOUCH).gap(8.0).items_center().child(periods(s, period, width));
    }
    let time_w = if s.forecast.on { 84.0 } else { 76.0 } * bar_words();
    let track = width - TOUCH - time_w - 4.0;
    row().key("timeline").w(width).gap(2.0).items_center().child(play(s)).child(scrubber(s, track)).child(time(s, time_w))
}

fn play(s: &State) -> El {
    let (t, ready, playing) = (s.theme, s.can(Command::Play), s.is_on(Command::Play) == Some(true));
    let color = if ready { t.ink() } else { t.soft().alpha(0.5) };
    let shape = if playing {
        Shape::new().rounded_rect([4.0, 3.0, 4.6, 14.0], 1.2, color).rounded_rect([11.4, 3.0, 4.6, 14.0], 1.2, color)
    } else {
        Shape::new().fill(vec![[5.0, 2.4], [17.4, 10.0], [5.0, 17.6]], color)
    };
    touch("play", playing::play_name(s))
        .size(TOUCH, TOUCH)
        .disabled(!ready)
        .radius(TOUCH / 2.0)
        .fill(t.tint(if ready { 0.1 } else { 0.04 }))
        .press(t.tint(0.1))
        .on_press(|s: &mut State, tx: &mut Tx| s.run(Command::Play, tx))
        .child(canvas(shape).size(20.0, 20.0))
}

/// Between the ends of the track and those of its line.
const INSET: f32 = 12.0;
/// How far down the track its line is.
const LINE: f32 = 28.0;

/// The hour, or the days ahead, to drag along.
fn scrubber(s: &State, width: f32) -> El {
    let t = s.theme;
    let span = width - 2.0 * INSET;
    let line = el().key("line").absolute(INSET, LINE - 2.0).w(span).h(4.0).radius(2.0).fill(t.tint(0.14));
    let track = el().key("scrubber").role("slider").label("Time").w(width).h(TOUCH).focusable(true).child(still(line)).on_drag(|s: &mut State, d, tx| {
        tx.instant();
        let along = (d.x - INSET) / (d.w - 2.0 * INSET);
        if s.forecast.on { s.scrub_forecast(along) } else { s.scrub(along) }
    });
    let (marks, shown) = if s.forecast.on { days_ahead(s, span) } else { past_hour(s, span) };
    let Some(shown) = shown else { return track };
    let knob = el().key("knob").absolute(shown - 10.0, LINE - 10.0).size(20.0, 20.0).radius(10.0).fill(if s.forecast.on { t.forecast_ink() } else { t.ink() });
    track.children(marks).child(still(knob.outline(3.0, 0.0, t.surface())))
}

fn still(mark: El) -> El {
    mark.frame_motion(Anim::INSTANT).inert()
}

fn small(words: impl Into<String>, color: Color) -> El {
    text(words.into()).font(bar_font(11.0, 520.0)).color(color)
}

/// Each day's name and what has loaded, and how far across the hour on show is, once the hours are known.
fn days_ahead(s: &State, span: f32) -> (Vec<El>, Option<f32>) {
    let t = s.theme;
    let steps = s.forecast.timeline(now_ms());
    let (Some(first), Some(last)) = (steps.first(), steps.last()) else { return (Vec::new(), None) };
    let along = |ms: i64| INSET + span * crate::forecast::view::along_steps(&steps, ms).clamp(0.0, 1.0);
    let days = forecast::midnights(first.ms, last.ms, &jiff::Zoned::now());
    let starts: Vec<f32> = std::iter::once(INSET).chain(days.iter().map(|day| along(day.timestamp().as_millisecond()))).collect();
    let mut marks = Vec::new();
    for (i, x) in starts.iter().enumerate() {
        let room = starts.get(i + 1).copied().unwrap_or(INSET + span) - x;
        let (name, indent) = if i == 0 { ("Now".to_owned(), -2.0) } else { (days[i - 1].strftime("%a").to_string(), 5.0) };
        if i > 0 {
            marks.push(still(el().key(format!("day-line-{i}")).absolute(x - 0.5, 6.0).w(1.0).h(16.0).fill(t.tint(0.25))));
        }
        if room >= 32.0 {
            marks.push(still(row().key(format!("day-{i}")).absolute(x + indent, 4.0).child(small(name, t.soft()))));
        }
    }
    // What has loaded, as one line rather than a mark an hour.
    for step in steps.iter().filter(|step| s.forecast.has(step)) {
        marks.push(still(el().key(format!("mark-{}", step.ms)).absolute(along(step.ms) - 2.0, LINE - 2.0).w(4.0).h(4.0).fill(t.forecast_ink())));
    }
    (marks, Some(along(steps[s.forecast.index(&steps)].ms)))
}

/// A mark for each scan or picture, with the hour's ends or what's keeping it, and how far across the one on show is.
fn past_hour(s: &State, span: f32) -> (Vec<El>, Option<f32>) {
    let (t, times) = (s.theme, s.times());
    let along = |ms: i64| INSET + span * s.along(ms).clamp(0.0, 1.0);
    let from = |words: El| still(row().key("from").absolute(INSET - 2.0, 4.0).child(words));
    let mut marks = match s.history() {
        History::Failed if !s.is_satellite_view() => vec![from(small("Past scans unavailable. Trying again.", t.amber()))],
        History::Loading if times.len() < 2 => vec![from(small("Loading the past hour", t.soft()))],
        _ => {
            let to = row().key("to").absolute(INSET, 4.0).w(span + 2.0).justify_end().child(small("Now", t.soft()));
            vec![from(small("1 hour ago", t.soft())), still(to)]
        }
    };
    let mark = |ms: i64| still(el().key(format!("mark-{ms}")).absolute(along(ms) - 1.0, LINE - 5.0).w(2.0).h(10.0).radius(1.0).fill(t.tint(0.42)));
    marks.extend(times.into_iter().map(mark));
    (marks, Some(s.shown_ms().map_or(INSET + span, along)))
}

/// The time on show and how long ago or ahead that is, in two lines. A press leads to steps, speed and the way back to now.
fn time(s: &State, width: f32) -> El {
    let (t, (clock, note, color)) = (s.theme, time_words(s));
    let words = col()
        .items_end()
        .child(text(clock.clone()).font(bar_font(14.5, 620.0)).color(t.ink()))
        .child(text(note.clone()).font(bar_font(12.0, 500.0)).color(color));
    touch("time", format!("{clock}, {note}. Steps and speed"))
        .w(width)
        .justify_end()
        .pr(6.0)
        .radius(12.0)
        .press(t.tint(0.09))
        .on_press(|s: &mut State| toggle(s, Open::Pace))
        .child(words)
}

/// "in 13 min", "in 7 hr", with little room for more.
fn ahead(ms: i64, now_ms: i64) -> String {
    match units::time_until(ms, now_ms) {
        None => "now".to_owned(),
        Some((n, "hour" | "hours")) => format!("in {n} hr"),
        Some((n, unit)) => format!("in {n} {unit}"),
    }
}

/// When the picture or the scan on show is from.
fn shown_ms(s: &State) -> Option<i64> {
    if !s.is_satellite_view() {
        return s.shown_ms();
    }
    match s.satellite_status() {
        Some(Status::Shown { ms, .. }) => Some(ms),
        _ => None,
    }
}

/// The time on show, a word on how old or far off it is, and that word's colour.
fn time_words(s: &State) -> (String, String, Color) {
    let t = s.theme;
    if s.forecast.on {
        return match s.forecast_ms() {
            Some(ms) => (forecast::when(ms, &jiff::Zoned::now()), ahead(ms, now_ms()), t.forecast_ink()),
            None => ("\u{2013}".into(), "Loading".into(), t.soft()),
        };
    }
    let Some(ms) = shown_ms(s) else { return ("\u{2013}".into(), "Waiting".into(), t.soft()) };
    let age = (now_ms() - ms).max(0) / 1000;
    let (note, color) = match (s.is_at_newest(), s.is_live()) {
        (true, true) if !s.is_satellite_view() => ("Live".to_owned(), t.live()),
        (true, _) if s.is_satellite_view() && age < 30 * 60 => ("Newest".to_owned(), t.live()),
        _ => (ago(age), t.amber()),
    };
    let clock = jiff::Timestamp::from_millisecond(ms).unwrap_or_default().to_zoned(jiff::tz::TimeZone::system()).strftime("%-I:%M %p").to_string();
    (clock, note, color)
}

fn periods(s: &State, period: Period, width: f32) -> El {
    let t = s.theme;
    let group = row().role("radiogroup").label("Rainfall over").w(width).padding(3.0).radius(13.0).fill(t.tint(0.06));
    Period::ALL.into_iter().fold(group, |group, choice| {
        let on = choice == period;
        let words = format!("{} hours", choice.hours());
        group.child(chip(t, words, choice.name(), on).grow(1.0).on_press(move |s: &mut State| s.show_rainfall(choice)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_forecast_under_an_hour_off_is_told_in_minutes() {
        let said = [0, 13, 59, 60, 100, 72 * 60].map(|minutes| ahead(minutes * 60_000, 0));
        assert_eq!(said, ["now", "in 13 min", "in 59 min", "in 1 hr", "in 2 hr", "in 3 days"]);
    }
}
