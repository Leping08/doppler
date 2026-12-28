//! What the phone's controls are put together from: buttons a finger can hit, the timeline, the colours, and what's under a finger.

use super::*;
use crate::forecast::field::Kind as Falls;
use crate::rainfall::{BANDS, MM_PER_INCH, Reading as Fallen};
use crate::recovery::now_ms;
use crate::satellite::Status;

// ---- pictures on buttons

pub const RADAR: &str = "M12 21A9 9 0 1 1 21 12M12 16.6A4.6 4.6 0 1 1 16.6 12M12 12L18.6 5.4";
pub const CLOUD: &str = "M7 18.5H17A4 4 0 0 0 17.6 10.6A6 6 0 0 0 6.2 9.8A4.4 4.4 0 0 0 7 18.5Z";
pub const DROP: &str = "M12 3.5C12 3.5 6 10.2 6 14.8A6 6 0 0 0 18 14.8C18 10.2 12 3.5 12 3.5Z";
pub const AHEAD: &str = "M19.4 9.4A8 8 0 1 0 19.8 13.6M19.8 4.8V9.6H15M12 7.8V12.2L15 14.4";
pub const LAYERS: &str = "M12 4L21 9L12 14L3 9ZM3.6 13.6L12 18.3L20.4 13.6";
pub const HERE: &str =
    "M12 5.5A6.5 6.5 0 1 1 12 18.5A6.5 6.5 0 1 1 12 5.5ZM12 2V5.5M12 18.5V22M2 12H5.5M18.5 12H22M12 11.4A0.6 0.6 0 1 1 12 12.6A0.6 0.6 0 1 1 12 11.4Z";
pub const MORE: &str = "M5 7H19M5 12H19M5 17H19";
pub const CLOSE: &str = "M7 7L17 17M17 7L7 17";
pub const BACK: &str = "M14.5 5.5L8 12L14.5 18.5";
pub const ONWARD: &str = "M9.5 5.5L16 12L9.5 18.5";
pub const UP: &str = "M6 14.5L12 8.5L18 14.5";
pub const DOWN: &str = "M6 9.5L12 15.5L18 9.5";

pub fn icon(path: &'static str, color: Color) -> El {
    canvas(Shape::new().stroke_svg(path, 1.8, LineCap::Round, color)).size(24.0, 24.0)
}

pub const VIEWS: [(&str, &str); 4] = [("Radar", RADAR), ("Satellite", CLOUD), ("Rainfall", DROP), ("Forecast", AHEAD)];

pub fn view_shown(s: &State) -> usize {
    match () {
        _ if s.forecast.on => 3,
        _ if s.rainfall.shown.is_some() => 2,
        _ if s.is_satellite_view() => 1,
        _ => 0,
    }
}

pub fn show_view(s: &mut State, view: usize) {
    s.close_menu();
    if view_shown(s) != view {
        [State::show_radar, State::show_satellite, State::show_last_rainfall, State::show_forecast][view](s);
    }
}

/// Forecasts are violet wherever they're named, as on the Mac.
pub fn view_colors(t: Theme, view: usize, on: bool) -> (Color, Color) {
    match (on, view) {
        (false, _) => (t.tint(0.0), t.soft()),
        (true, 3) => (t.forecast(), Color::srgb(0xffffff)),
        (true, _) => (t.tint(0.14), t.ink()),
    }
}

// ---- buttons

pub const SIDE: f32 = 54.0;

/// Something to press, at least as large as a fingertip. The caller says how wide it is and what's in it.
pub fn touch(key: impl Into<String>, spoken: impl Into<String>) -> El {
    row().key(key.into()).role("button").label(spoken.into()).min_h(TOUCH).min_w(TOUCH).items_center().justify_center().focusable(true)
}

/// A button at the side of the map, with its name under its picture.
pub fn side(t: Theme, key: &'static str, name: &'static str, spoken: &'static str, picture: El) -> El {
    let named = text(name).font(bar_font(11.0, 600.0)).color(t.ink());
    let inside = col().items_center().child(picture).child(named);
    glass(t, touch(key, spoken).size(SIDE, SIDE).press(t.tint(0.1)).child(inside)).radius(16.0)
}

pub fn badge(count: usize) -> Option<El> {
    let number = || text(count.to_string()).font(TextStyle::new(11.0, 650.0)).color(Color::srgb(0xffffff));
    (count > 0).then(|| row().h(18.0).min_w(18.0).px(5.0).items_center().justify_center().radius(9.0).fill(Color::srgb(menus::BADGE)).child(number()))
}

/// Where the picture is from: the radar, or the model and its run. A press chooses another.
pub fn whence(s: &State) -> Option<El> {
    let t = s.theme;
    if s.forecast.on {
        let now = jiff::Zoned::now();
        let name = s.forecast.model().name();
        let run = forecast::source(s, Side::Left, &now);
        let (run, late) = run.unwrap_or(("Finding the newest run".to_owned(), false));
        let words =
            two_lines(text(format!("{name} forecast")).font(bar_font(14.5, 620.0)).color(t.forecast_ink()), run, if late { t.amber() } else { t.soft() });
        return Some(pill(t, "model", format!("{name} forecast. Choose the model and the run"), words).on_press(|s: &mut State| toggle(s, Open::Models)));
    }
    if !top_bar::names_radar(s) {
        return None;
    }
    let (color, status) = match (s.shown_link(), s.age()) {
        (Link::Connecting, None) => (t.soft(), "Connecting".to_owned()),
        (Link::Connecting, _) => (t.amber(), "Reconnecting".to_owned()),
        (Link::Offline, _) => (t.amber(), if s.is_online() { "No signal" } else { "Offline" }.to_owned()),
        (Link::Live, Some(age)) => (if s.is_live() { t.live() } else { t.amber() }, format!("Scan {}", ago(age))),
        (Link::Live, None) => (t.amber(), "No echoes yet".to_owned()),
    };
    let name = if s.national { "All radars" } else { s.site.name };
    let status_words = row().gap(5.0).items_center().child(dot(6.0, color)).child(text(status.clone()).font(bar_font(12.0, 480.0)).color(t.soft()).truncate());
    let words = col().shrink().min_w(0.0).child(text(name).font(bar_font(14.5, 620.0)).color(t.ink()).truncate()).child(status_words);
    Some(pill(t, "site", format!("{name}. {status}. Choose another radar"), words).on_press(|s: &mut State, tx: &mut Tx| {
        (s.list_open, s.selected) = (false, None);
        s.open_picker(tx);
    }))
}

fn pill(t: Theme, key: &'static str, spoken: String, words: El) -> El {
    let button = touch(key, spoken).pl(14.0).pr(8.0).gap(4.0).press(t.tint(0.09)).child(words).child(icon(DOWN, t.soft()));
    glass(t, button).radius(TOUCH / 2.0).shrink().min_w(0.0)
}

pub fn two_lines(first: El, second: String, color: Color) -> El {
    col().shrink().min_w(0.0).child(first.truncate()).child(text(second).font(bar_font(12.0, 480.0)).color(color).truncate())
}

/// What the view shows now, which opens the choice of others.
pub fn shows(s: &State) -> El {
    let (t, open) = (s.theme, s.is_open(Open::Fields));
    let name = shown_name(s);
    touch("shows", format!("Showing {name}. Choose something else"))
        .pl(12.0)
        .pr(4.0)
        .gap(2.0)
        .radius(12.0)
        .fill(t.tint(if open { 0.16 } else { 0.08 }))
        .press(t.tint(0.1))
        .on_press(|s: &mut State| toggle(s, Open::Fields))
        .child(text(name).font(bar_font(14.0, 600.0)).color(t.ink()).shrink().min_w(0.0).truncate())
        .child(icon(UP, t.soft()))
}

pub fn shown_name(s: &State) -> String {
    match view_shown(s) {
        3 => s.forecast.field().short_name().to_owned(),
        2 => format!("{} hours", s.rainfall.shown.map_or(24, Period::hours)),
        1 => s.layers.clouds.name().to_owned(),
        _ => s.shown_product().name().to_owned(),
    }
}

// ---- the timeline

pub fn play(s: &State) -> El {
    let (t, ready, playing) = (s.theme, s.can(Command::Play), s.is_on(Command::Play) == Some(true));
    let color = if ready { t.ink() } else { t.soft().alpha(0.5) };
    let shape = if playing {
        Shape::new().rounded_rect([4.0, 3.0, 4.6, 14.0], 1.2, color).rounded_rect([11.4, 3.0, 4.6, 14.0], 1.2, color)
    } else {
        Shape::new().fill(vec![[5.0, 2.4], [17.4, 10.0], [5.0, 17.6]], color)
    };
    let name = if playing {
        "Pause"
    } else if s.forecast.on {
        "Play the forecast"
    } else {
        "Play the past hour"
    };
    touch("play", name)
        .size(TOUCH, TOUCH)
        .disabled(!ready)
        .radius(TOUCH / 2.0)
        .fill(t.tint(if ready { 0.1 } else { 0.04 }))
        .press(t.tint(0.1))
        .on_press(|s: &mut State, tx: &mut Tx| s.run(Command::Play, tx))
        .child(canvas(shape).size(20.0, 20.0))
}

/// The hour, or the days ahead, to drag along.
pub fn scrubber(s: &State, width: f32) -> El {
    const INSET: f32 = 12.0;
    const LINE: f32 = 28.0;
    let t = s.theme;
    let span = width - 2.0 * INSET;
    let steps = if s.forecast.on { s.forecast.timeline(now_ms()) } else { Vec::new() };
    let along = |ms: i64| INSET + span * if s.forecast.on { crate::forecast::view::along_steps(&steps, ms) } else { s.along(ms) }.clamp(0.0, 1.0);
    let still = |el: El| el.frame_motion(Anim::INSTANT).inert();
    let mut track = el().key("scrubber").role("slider").label("Time").w(width).h(TOUCH).focusable(true).on_drag(|s: &mut State, d, tx| {
        tx.instant();
        let along = (d.x - INSET) / (d.w - 2.0 * INSET);
        if s.forecast.on { s.scrub_forecast(along) } else { s.scrub(along) }
    });
    track = track.child(still(el().key("line").absolute(INSET, LINE - 2.0).w(span).h(4.0).radius(2.0).fill(t.tint(0.14))));
    let words = |words: String, color: Color| text(words).font(bar_font(11.0, 520.0)).color(color);
    let shown = if s.forecast.on {
        let now = jiff::Zoned::now();
        let (Some(first), Some(last)) = (steps.first(), steps.last()) else { return track };
        let days = forecast::midnights(first.ms, last.ms, &now);
        let starts: Vec<f32> = std::iter::once(INSET).chain(days.iter().map(|day| along(day.timestamp().as_millisecond()))).collect();
        for (i, x) in starts.iter().enumerate() {
            let room = starts.get(i + 1).copied().unwrap_or(INSET + span) - x;
            let name = if i == 0 { "Now".to_owned() } else { days[i - 1].strftime("%a").to_string() };
            if i > 0 {
                track = track.child(still(el().key(format!("day-line-{i}")).absolute(x - 0.5, 6.0).w(1.0).h(16.0).fill(t.tint(0.25))));
            }
            if room >= 32.0 {
                track = track.child(still(row().key(format!("day-{i}")).absolute(x + if i == 0 { -2.0 } else { 5.0 }, 4.0).child(words(name, t.soft()))));
            }
        }
        // What has loaded, as one line rather than a mark an hour.
        for step in steps.iter().filter(|step| s.forecast.has(step)) {
            track = track.child(still(el().key(format!("mark-{}", step.ms)).absolute(along(step.ms) - 2.0, LINE - 2.0).w(4.0).h(4.0).fill(t.forecast_ink())));
        }
        along(steps[s.forecast.index(&steps)].ms)
    } else {
        let times = s.times();
        let note = match s.history() {
            History::Failed if !s.is_satellite_view() => ("Past scans unavailable. Trying again.", t.amber()),
            History::Loading if times.len() < 2 => ("Loading the past hour", t.soft()),
            _ => ("", t.soft()),
        };
        if note.0.is_empty() {
            track = track.child(still(row().key("from").absolute(INSET - 2.0, 4.0).child(words("1 hour ago".into(), t.soft()))));
            track = track.child(still(row().key("to").absolute(INSET, 4.0).w(span + 2.0).justify_end().child(words("Now".into(), t.soft()))));
        } else {
            track = track.child(still(row().key("from").absolute(INSET - 2.0, 4.0).child(words(note.0.into(), note.1))));
        }
        for ms in times {
            track = track.child(still(el().key(format!("mark-{ms}")).absolute(along(ms) - 1.0, LINE - 5.0).w(2.0).h(10.0).radius(1.0).fill(t.tint(0.42))));
        }
        s.shown_ms().map_or(INSET + span, along)
    };
    let knob = el().key("knob").absolute(shown - 10.0, LINE - 10.0).size(20.0, 20.0).radius(10.0).fill(if s.forecast.on { t.forecast_ink() } else { t.ink() });
    track.child(still(knob.outline(3.0, 0.0, t.surface())))
}

/// The time on show and how long ago or ahead that is, in two lines. A press leads to steps, speed and the way back to now.
pub fn time(s: &State, width: f32) -> El {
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

pub fn time_words(s: &State) -> (String, String, Color) {
    let t = s.theme;
    let clock = |ms: i64| jiff::Timestamp::from_millisecond(ms).unwrap_or_default().to_zoned(jiff::tz::TimeZone::system()).strftime("%-I:%M %p").to_string();
    if s.forecast.on {
        let now = jiff::Zoned::now();
        return match s.forecast_ms() {
            Some(ms) => (forecast::when(ms, &now), ahead(ms, now_ms()), t.forecast_ink()),
            None => ("\u{2013}".into(), "Loading".into(), t.soft()),
        };
    }
    let shown = if s.is_satellite_view() {
        match s.satellite_status() {
            Some(Status::Shown { ms, .. }) => Some(ms),
            _ => None,
        }
    } else {
        s.shown_ms()
    };
    let Some(ms) = shown else { return ("\u{2013}".into(), "Waiting".into(), t.soft()) };
    let age = (now_ms() - ms).max(0) / 1000;
    let (note, color) = match (s.is_at_newest(), s.is_live()) {
        (true, true) if !s.is_satellite_view() => ("Live".to_owned(), t.live()),
        (true, _) if s.is_satellite_view() && age < 30 * 60 => ("Newest".to_owned(), t.live()),
        _ => (ago(age), t.amber()),
    };
    (clock(ms), note, color)
}

/// Play, the timeline and the time, in one row this wide. Rainfall has no timeline, and has its periods here.
pub fn timeline(s: &State, width: f32) -> El {
    if let Some(period) = s.rainfall.shown {
        return row().key("timeline").w(width).min_h(TOUCH).gap(8.0).items_center().child(periods(s, period, width));
    }
    let time_w = if s.forecast.on { 84.0 } else { 76.0 } * glass_now().words.min(1.25);
    let track = width - TOUCH - time_w - 4.0;
    row().key("timeline").w(width).gap(2.0).items_center().child(play(s)).child(scrubber(s, track)).child(time(s, time_w))
}

pub fn periods(s: &State, period: Period, width: f32) -> El {
    let t = s.theme;
    let group = row().role("radiogroup").label("Rainfall over").w(width).padding(3.0).radius(13.0).fill(t.tint(0.06));
    Period::ALL.into_iter().fold(group, |group, choice| {
        let on = choice == period;
        let words = format!("{} hours", choice.hours());
        group.child(chip(t, words, choice.name(), on).grow(1.0).on_press(move |s: &mut State| s.show_rainfall(choice)))
    })
}

/// One of a few to choose from.
pub fn chip(t: Theme, shown: impl Into<String>, spoken: &'static str, on: bool) -> El {
    touch(spoken, spoken)
        .role("radio")
        .checked(on)
        .min_h(44.0)
        .px(12.0)
        .radius(11.0)
        .fill(if on { t.chosen() } else { t.tint(0.0) })
        .press(t.tint(0.08))
        .child(text(shown.into()).font(bar_font(14.0, if on { 620.0 } else { 520.0 })).color(if on { t.ink() } else { t.soft() }))
}

// ---- the colours

/// What the colours on the map mean: its bars, the marks along them, and the value under a finger.
pub struct Key {
    bars: Vec<Vec<Color>>,
    marks: Vec<(f32, String)>,
    at: Option<f32>,
}

const SHADES: usize = 48;

fn paint([r, g, b, a]: [u8; 4]) -> Color {
    rgb([r, g, b]).alpha(a as f32 / 255.0)
}

pub fn key(s: &State) -> Option<Key> {
    let share = |i: usize| (i as f32 + 0.5) / SHADES as f32;
    Some(match view_shown(s) {
        3 => {
            let field = s.forecast.field();
            let kinds: &[Option<Falls>] = if field.has_kinds() { &[Some(Falls::Rain), Some(Falls::Snow), Some(Falls::Mix)] } else { &[None] };
            let bars = kinds.iter().map(|kind| (0..SHADES).map(|i| paint(field.color(field.on_legend(share(i)), *kind))).collect()).collect();
            let marks = field.ticks(s.units).into_iter().map(|(value, tick)| (field.along_legend(value), tick)).collect();
            Key { bars, marks, at: forecast::pointed(s, Side::Left).flatten().map(|reading| field.along_legend(reading.value)) }
        }
        2 => {
            let each = 1.0 / BANDS.len() as f32;
            let marks = BANDS
                .iter()
                .enumerate()
                .filter(|(i, _)| i % 2 == 1)
                .map(|(i, (inches, _))| ((i as f32) * each, rainfall::short(&s.units.rain(inches * MM_PER_INCH))))
                .collect();
            let at = match fallen(s) {
                Some(Fallen::Rain(mm)) => crate::rainfall::band(mm).map(|band| (band as f32 + 0.5) * each),
                _ => None,
            };
            Key { bars: vec![BANDS.iter().map(|band| paint(band.1)).collect()], marks, at }
        }
        1 => {
            let kind = s.layers.clouds;
            let (from, to) = kind.key()?;
            let bars = vec![(0..SHADES).map(|i| satellite::shade(s, from + (to - from) * share(i))).collect()];
            let marks = kind.marks(s.units).into_iter().map(|(at, mark)| ((at - from) / (to - from), mark)).collect();
            Key { bars, marks, at: s.cloud_at_pointer().and_then(|code| kind.along_key(code)) }
        }
        _ => {
            let product = s.shown_product();
            let (lo, hi) = product.range();
            let bars = vec![(0..SHADES).map(|i| paint(product.color(lo + share(i) * (hi - lo)))).collect()];
            let marks = product.ticks(s.units).into_iter().map(|(at, tick)| ((at - lo) / (hi - lo), tick)).collect();
            let value = if s.national { dock::national_probe(s).and_then(|p| p.0) } else { dock::probe(s, product).and_then(|p| p.value) };
            Key { bars, marks, at: value.map(|value| ((value - lo) / (hi - lo)).clamp(0.0, 1.0)) }
        }
    })
}

/// The colours along a row this wide.
pub fn key_across(s: &State, width: f32) -> Option<El> {
    let (t, key) = (s.theme, key(s)?);
    let tall = if key.bars.len() > 1 { 5.0 } else { 10.0 };
    let bars_h = key.bars.len() as f32 * (tall + 1.0);
    let mut scale = el().key("legend").inert().w(width).h(bars_h + 18.0 * glass_now().words.min(1.25));
    for (i, colors) in key.bars.iter().enumerate() {
        let each = width / colors.len() as f32;
        let bar = row().absolute(0.0, i as f32 * (tall + 1.0)).w(width).h(tall).clip_rounded(tall / 2.0);
        scale = scale.child(bar.children(colors.iter().map(|color| el().w(each).h(tall).fill(*color))));
    }
    // Every other one, where they'd run into each other.
    let every = if key.marks.len() as f32 * 23.0 * glass_now().words.min(1.25) > width { 2 } else { 1 };
    for (along, mark) in key.marks.into_iter().step_by(every) {
        // Those at the ends stay over the bar.
        let left = (along * width - 25.0).min(width - 36.0).max(-14.0);
        scale = scale.child(
            row()
                .key(format!("tick-{mark}"))
                .absolute(left, bars_h + 1.0)
                .w(50.0)
                .justify_center()
                .child(text(mark).font(bar_font(11.5, 520.0)).color(t.soft())),
        );
    }
    if let Some(along) = key.at {
        let marker = el().w(4.0).h(bars_h + 5.0).radius(2.0).fill(t.ink()).outline(2.0, 0.0, t.surface());
        scale = scale.child(marker.key("marker").absolute(along * width - 2.0, -3.0).frame_motion(Anim::INSTANT));
    }
    Some(scale)
}

// ---- under a finger

fn fallen(s: &State) -> Option<Fallen> {
    Some(s.rainfall.total()?.at(s.camera.unproject(s.pointer?, s.size)))
}

/// Whether a spot on the map was held to read it.
pub fn is_held(s: &State) -> bool {
    s.pointer.is_some() && !panels::uses_tool(s)
}

/// The amount where a finger was held, and where that is.
fn amount(s: &State) -> Option<(String, String)> {
    let at = s.camera.unproject(s.pointer?, s.size);
    let near = || format!("Near {}", dock::nearest_city(at).name);
    Some(match view_shown(s) {
        3 => match forecast::pointed(s, Side::Left)? {
            Some(reading) => (forecast::value_words(s.forecast.field(), &reading, s.units), forecast::whereabouts(at)),
            None => ("No forecast here".to_owned(), format!("Outside {}\u{2019}s area", s.forecast.model().name())),
        },
        2 => (
            match fallen(s)? {
                Fallen::NoData => "No data here".to_owned(),
                Fallen::Dry => "No rain".to_owned(),
                Fallen::Rain(mm) => s.units.rain(mm),
            },
            near(),
        ),
        1 => {
            let kind = s.layers.clouds;
            let ((from, to), along) = (kind.key()?, kind.along_key(s.cloud_at_pointer()?)?);
            (format!("{} cloud top", s.units.temperature((from + (to - from) * along) as f64)), near())
        }
        _ if s.national => (dock::national_probe(s)?.0.map_or_else(|| "No echo".to_owned(), |v| s.shown_product().format(v, s.units)), near()),
        _ => {
            let probe = dock::probe(s, s.product)?;
            (probe.value.map_or_else(|| "No echo".to_owned(), |v| s.product.format(v, s.units)), dock::whereabouts(s, &probe))
        }
    })
}

/// A ring where a finger was held, and a card above it that the finger doesn't hide.
pub fn under_the_finger(s: &State) -> Vec<El> {
    const W: f32 = 240.0;
    let (Some([x, y]), Some((value, place))) = (s.pointer.filter(|_| is_held(s)), amount(s)) else { return Vec::new() };
    let t = s.theme;
    let ring = el()
        .key("finger")
        .absolute(x - 13.0, y - 13.0)
        .size(26.0, 26.0)
        .radius(13.0)
        .border(2.5, Color::srgb(0xffffff))
        .outline(1.5, 0.0, Color::srgb(0x10131a))
        .inert();
    let words = col()
        .role("status")
        .px(14.0)
        .py(8.0)
        .items_center()
        .child(text(value).font(font(17.0, 650.0)).color(t.ink()))
        .child(text(place).font(font(13.0, 480.0)).color(t.soft()));
    let left = (x - W / 2.0).clamp(EDGE, (s.window[0] - W - EDGE).max(EDGE));
    // Right under the buttons at the top there's only room below the finger.
    let above = y - 84.0;
    let top = if above > top_h(s) { above } else { y + 34.0 };
    let card = row().key("finger-card").absolute(left, top).w(W).justify_center().inert().child(glass(t, words));
    vec![ring.frame_motion(Anim::INSTANT), card.frame_motion(Anim::INSTANT)]
}

// ---- small print on the map

/// Whose map this is, over the controls at the bottom. It takes a second line rather than leave anyone out.
pub fn credits(s: &State) -> El {
    let clear = if is_sideways(s) { glass_now().pads[3] } else { 0.0 };
    let place = col().key("credits-place").absolute(clear, 0.0).w(s.window[0] - clear).h(s.window[1] - bottom_h(s) - 2.0).justify_end();
    place.child(streets::credit_words(s))
}

/// Where the notes begin, and how far up from the bottom. Photos have two lines of credits.
fn notes_from(s: &State) -> [f32; 2] {
    let left = if is_sideways(s) { tabs::RAIL_W + glass_now().pads[3] } else { 0.0 };
    [EDGE + left, bottom_h(s) + if s.credits() == (true, true) { 34.0 } else { 20.0 }]
}

/// What the notes hide of the map, about.
pub fn notes_room(s: &State) -> Option<[f32; 4]> {
    let tall: f32 = super::super::notes(s).iter().take(2).map(|note| note.1).sum::<f32>() + if view_shown(s) == 1 || view_shown(s) == 2 { 36.0 } else { 0.0 };
    let ([left, up], h) = (notes_from(s), s.window[1]);
    (tall > 0.0).then_some([left, h - up - tall, left + 270.0, h - up])
}

/// What each layer has to say for itself, over the credits.
pub fn notes(s: &State) -> El {
    let mut notes: Vec<El> = super::super::notes(s).into_iter().take(2).map(|note| note.0).collect();
    if s.forecast.on {
        let (words, bad) = forecast::time_or_trouble(s, &jiff::Zoned::now());
        if bad {
            notes.insert(0, note(s.theme, words, true));
        }
    }
    if s.is_satellite_view() {
        let (words, trouble) = satellite::about(s);
        notes.insert(0, note(s.theme, words, trouble));
    }
    if let Some(period) = s.rainfall.shown {
        let (words, color) = rainfall::covering(s, period, s.rainfall.total());
        let unit = if s.units.rain(1.0).ends_with("mm") { "millimetres" } else { "inches" };
        notes.insert(0, note(s.theme, format!("{words}, in {unit}"), color == s.theme.amber()));
    }
    let [left, up] = notes_from(s);
    col()
        .key("layer-notes")
        .absolute(left, 0.0)
        .w((s.window[0] - left - EDGE).min(note_w()))
        .h((s.window[1] - up).max(0.0))
        .justify_end()
        .items_start()
        .gap(6.0)
        .inert()
        .children(notes)
}

fn note(t: Theme, words: String, trouble: bool) -> El {
    let words = text(words).font(bar_font(12.5, 500.0)).color(if trouble { t.amber() } else { t.ink() }).shrink().min_w(0.0).wrap();
    glass(t, row().role("status").px(12.0).py(6.0).max_w(note_w()).child(words)).radius(13.0).inert()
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
