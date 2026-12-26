//! A forecast's own bar, in place of the radar's: which model and field, the time on show, the timeline ahead, the
//! colours, and the value at the pointer. Violet says that none of it has happened.

use jiff::{Timestamp, ToSpan, Zoned};

use super::*;
use crate::forecast::field::{Field, Kind as Falls, SNOW_BANDS};
use crate::forecast::picture::{Picture, Reading};
use crate::forecast::view::{Status, Step, along_steps};
use crate::forecast::{HOUR_MS, MODELS, Model};
use crate::rainfall::{BANDS, MM_PER_INCH};
use crate::recovery::now_ms;

pub const H: f32 = 137.0;
const WIDE: f32 = DOCK_W - 2.0 * DOCK_PAD;
const WHITE: u32 = 0xffffff;
const HEAD: TextStyle = TextStyle::new(13.0, 620.0).features("\"tnum\"");

/// The four rows of the bar.
pub fn dock(s: &State) -> El {
    let now = Zoned::now();
    let bottom = row()
        .w_full()
        .h(34.0)
        .gap(12.0)
        .items_center()
        .child(legend(s))
        .child(notes(s, &now))
        .child(readout(s))
        .child(switch(s.theme, "smooth", "Smooth", "Smooth the forecast", s.smooth, |s| s.smooth = !s.smooth));
    col().key("dock").role("group").label("Forecast").w(DOCK_W).h(H).px(DOCK_PAD).pt(6.0).gap(3.0).child(strip(s, &now)).child(timeline(s, &now)).child(fields(s)).child(bottom)
}

/// A violet edge around the whole map.
pub fn frame(s: &State) -> El {
    el().key("forecast-frame").absolute(0.0, 0.0).w_full().h_full().border(3.0, s.theme.forecast()).inert().frame_motion(Anim::INSTANT)
}

/// The way back, where the radar's name was.
pub fn back_button(s: &State) -> El {
    let t = s.theme;
    let arrow = canvas(Shape::new().stroke(vec![[6.0, 1.5], [2.5, 5.0], [6.0, 8.5]], 1.6, t.ink())).size(9.0, 10.0);
    let button = row()
        .key("live-radar")
        .role("button")
        .label("Back to live radar")
        .help("Back to live radar (F)")
        .h(34.0)
        .px(13.0)
        .gap(8.0)
        .items_center()
        .child(arrow)
        .child(text("Back to live radar").font(TITLE).color(t.ink()))
        .hover(t.tint(0.05))
        .press(t.tint(0.09))
        .focusable(true)
        .on_press(State::hide_forecast);
    glass(t, button).radius(17.0)
}

// ---- words

/// A time to come, always with its day: "Sat 8 PM". A week on, that day could be either of two, so it has its date.
fn when(ms: i64, now: &Zoned) -> String {
    let time = at(ms, now);
    let far = now.date().checked_add(6.days()).is_ok_and(|week| time.date() >= week);
    let clock = hour_of(&time);
    if far { format!("{}, {clock}", time.strftime("%a, %b %-d")) } else { format!("{} {clock}", time.strftime("%a")) }
}

fn at(ms: i64, now: &Zoned) -> Zoned {
    Timestamp::from_millisecond(ms).unwrap_or_default().to_zoned(now.time_zone().clone())
}

/// "8 PM", or "8:30 PM" where clocks are half an hour off.
fn hour_of(time: &Zoned) -> String {
    time.strftime(if time.minute() == 0 { "%-I %p" } else { "%-I:%M %p" }).to_string()
}

fn ahead(ms: i64, now_ms: i64) -> String {
    let minutes = (ms - now_ms).max(0) / 60_000;
    let hours = (minutes + 30) / 60;
    match minutes {
        ..60 => format!("{} min ahead", minutes.max(1)),
        60..90 => "1 hour ahead".to_owned(),
        _ if hours < 72 => format!("{hours} hours ahead"),
        _ => format!("{} days ahead", (hours + 12) / 24),
    }
}

/// When a run began, with the day unless it's today: "11 AM run", "Fri 7 PM run".
fn run_words(ms: i64, now: &Zoned) -> String {
    let time = at(ms, now);
    let clock = hour_of(&time);
    if time.date() == now.date() { format!("{clock} run") } else { format!("{} {clock} run", time.strftime("%a")) }
}

/// What the strip says, and whether it's bad news. The model and the word "forecast" are always in it.
fn headline(s: &State, now: &Zoned) -> (String, bool) {
    let model = s.forecast.model().name();
    let time = s.forecast_ms().map(|ms| when(ms, now));
    let trouble = if s.online() { "Can\u{2019}t connect. Trying again." } else { "Offline" };
    let (words, bad) = match (s.forecast_status(), time) {
        (Status::Shown, Some(time)) => (format!("{time} \u{b7} {}", ahead(s.forecast_ms().unwrap_or_default(), now.timestamp().as_millisecond())), false),
        (Status::Offline, Some(time)) => (format!("{time} isn\u{2019}t loaded \u{b7} {trouble}"), true),
        (Status::Offline, None) => (trouble.to_owned(), true),
        (Status::NoRuns, _) => ("No recent run has been published".to_owned(), true),
        (_, Some(time)) => (format!("{time} \u{b7} Loading"), false),
        (_, None) => ("Finding the newest run".to_owned(), false),
    };
    (format!("{model} forecast \u{b7} {words}"), bad)
}

/// Which run the hour on show comes from and how old that is, and whether that's older than it should be.
fn source(s: &State, now: &Zoned) -> Option<(String, bool)> {
    let now_ms = now.timestamp().as_millisecond();
    let step = s.forecast.step(now_ms)?;
    let run = s.forecast.picture_of(&step).map_or(step.run, |picture| picture.run);
    let words = run_words(run.ms, now);
    Some(match s.forecast.link {
        Link::Offline => (format!("{words} \u{b7} not updating"), true),
        _ => (format!("{words} \u{b7} {}", ago((now_ms - run.ms) / 1000)), s.forecast.is_late(now_ms)),
    })
}

/// What a model is, for its button.
fn about_model(model: &dyn Model) -> String {
    let start = |hour: &u8| crate::forecast::Run { ms: *hour as i64 * HOUR_MS };
    let furthest = model.runs().iter().filter_map(|hour| model.hours(start(hour)).last().copied()).max().unwrap_or_default();
    let far = if furthest > 72 { format!("{} days", furthest / 24) } else { format!("{furthest} hours") };
    format!("{}. {}, {:.0} km, up to {far} ahead", model.full_name(), model.covers(), model.cell_km())
}

// ---- the strip

fn strip(s: &State, now: &Zoned) -> El {
    let white = Color::srgb(WHITE);
    let (words, bad) = headline(s, now);
    let mut models = row().key("models").role("radiogroup").label("Model").gap(2.0);
    for (i, model) in MODELS.iter().enumerate() {
        let on = i == s.forecast.model;
        models = models.child(
            row()
                .key(model.id())
                .role("radio")
                .label(model.name())
                .help(about_model(*model))
                .checked(on)
                .h(22.0)
                .px(8.0)
                .items_center()
                .radius(6.0)
                .fill(white.alpha(if on { 0.24 } else { 0.0 }))
                .hover(white.alpha(if on { 0.0 } else { 0.1 }))
                .focusable(true)
                .on_press(move |s: &mut State| s.choose_model(i))
                .child(text(model.name()).font(CONTROL).color(white.alpha(if on { 1.0 } else { 0.82 }))),
        );
    }
    let color = if bad { Color::srgb(0xffe08a) } else { white };
    row()
        .key("strip")
        .w_full()
        .h(29.0)
        .pl(11.0)
        .pr(4.0)
        .gap(10.0)
        .items_center()
        .radius(8.0)
        .fill(s.theme.forecast())
        .child(row().role("status").shrink().min_w(0.0).child(text(words).font(HEAD).color(color).truncate()))
        .child(spacer())
        .child(models)
}

// ---- the timeline

fn timeline(s: &State, now: &Zoned) -> El {
    const PLAY_W: f32 = 28.0;
    const RUN_W: f32 = 168.0;
    const GAP: f32 = 10.0;
    let t = s.theme;
    let steps = s.forecast.steps(now.timestamp().as_millisecond());
    let mut run = row().key("run").w(RUN_W).justify_end().pr(6.0);
    if let Some((words, old)) = source(s, now) {
        let help = if old { "Newer runs are late or can\u{2019}t be reached" } else { "When this forecast was started" };
        run = run.child(text(words).font(SMALL).color(if old { t.amber() } else { t.soft() }).truncate()).help(help);
    }
    let track = WIDE - PLAY_W - RUN_W - 2.0 * GAP;
    row().key("timeline").w_full().h(30.0).gap(GAP).items_center().child(play_button(s).w(PLAY_W)).child(scrubber(s, &steps, track, now)).child(run)
}

/// Midnights between two times, where the user is.
fn midnights(from: i64, to: i64, now: &Zoned) -> Vec<Zoned> {
    let Ok(first) = at(from, now).start_of_day() else { return Vec::new() };
    let days = (1..).map_while(|day| first.checked_add(day.days()).ok()?.start_of_day().ok());
    days.take_while(|day| day.timestamp().as_millisecond() <= to).take(20).collect()
}

/// Every hour there is, in its place in time, so that wider steps look wider. Those loaded stand out.
fn scrubber(s: &State, steps: &[Step], width: f32, now: &Zoned) -> El {
    const INSET: f32 = 7.0;
    const LINE: f32 = 20.0;
    let t = s.theme;
    let span = width - 2.0 * INSET;
    let place = |ms: i64| INSET + along_steps(steps, ms).clamp(0.0, 1.0) * span;
    let index = s.forecast.index(steps);
    let mut track = el()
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
            s.scrub_forecast((d.x - INSET) / (d.w - 2.0 * INSET));
        });
    let still = |el: El| el.frame_motion(Anim::INSTANT).inert();
    track = track.child(still(el().key("line").absolute(INSET, LINE - 1.5).w(span).h(3.0).radius(1.5).fill(t.tint(0.09))));
    let (Some(first), Some(last)) = (steps.first(), steps.last()) else { return track };
    // Days are named over their own stretch of it, where there's room.
    let days = midnights(first.ms, last.ms, now);
    let starts: Vec<f32> = std::iter::once(INSET).chain(days.iter().map(|day| place(day.timestamp().as_millisecond()))).collect();
    for (i, x) in starts.iter().enumerate() {
        let room = starts.get(i + 1).copied().unwrap_or(INSET + span) - x;
        let name = if i == 0 { at(first.ms, now).strftime("%a").to_string() } else { days[i - 1].strftime("%a").to_string() };
        if i > 0 {
            track = track.child(still(el().key(format!("day-line-{i}")).absolute(x - 0.5, 1.0).w(1.0).h(14.0).fill(t.tint(0.22))));
        }
        if room >= 27.0 {
            track = track.child(still(row().key(format!("day-{i}")).absolute(x + if i == 0 { 0.0 } else { 4.0 }, 0.5).child(text(name).font(TICK).color(t.soft()))));
        }
    }
    // Hundreds of hours need thinner marks.
    let thick = if span / steps.len() as f32 > 5.0 { 2.0 } else { 1.0 };
    for pair in steps.windows(2).filter(|pair| pair[0].run != pair[1].run) {
        let x = (place(pair[0].ms) + place(pair[1].ms)) / 2.0;
        track = track.child(still(el().key(format!("run-{}", pair[1].ms)).absolute(x - 1.0, LINE - 7.0).w(2.0).h(14.0).radius(1.0).fill(t.forecast())));
    }
    for step in steps {
        let mark = el().key(format!("mark-{}", step.ms)).absolute(place(step.ms) - thick / 2.0, LINE - 3.5).w(thick).h(7.0).radius(thick / 2.0);
        track = track.child(still(mark.fill(t.tint(if s.forecast.has(step) { 0.62 } else { 0.2 }))));
    }
    let knob = el().key("knob").absolute(place(steps[index].ms) - 5.5, LINE - 5.5).size(11.0, 11.0).radius(5.5).fill(t.ink());
    track.child(still(knob.outline(2.0, 0.0, t.surface())))
}

// ---- the fields

fn fields(s: &State) -> El {
    let t = s.theme;
    let mut group = row().key("fields").role("radiogroup").label("What to show").padding(2.5).radius(8.0).fill(t.tint(0.05));
    for field in s.forecast.model().fields().iter().copied() {
        let on = field == s.forecast.field();
        group = group.child(
            row()
                .key(field.name())
                .role("radio")
                .label(field.name())
                .help(field.name())
                .checked(on)
                .h(22.0)
                .px(8.0)
                .items_center()
                .radius(6.0)
                .fill(if on { t.chosen() } else { t.tint(0.0) })
                .hover(t.tint(if on { 0.0 } else { 0.04 }))
                .focusable(true)
                .on_press(move |s: &mut State| s.choose_field(field))
                .child(text(field.short_name()).font(CONTROL).color(if on { t.ink() } else { t.soft() })),
        );
    }
    row().w_full().h(28.0).items_center().child(group)
}

// ---- the colours

/// What the model says where the pointer is. `None` with no pointer or picture, and `Some(None)` off the model's map.
fn pointed(s: &State) -> Option<Option<Reading>> {
    Some(s.forecast_picture()?.at(s.camera.unproject(s.pointer?, s.size)))
}

fn legend(s: &State) -> El {
    let (t, field) = (s.theme, s.forecast.field());
    let reading = pointed(s).flatten();
    let depths = match field {
        Field::Precipitation => Some((&BANDS[..], s.units.rain(MM_PER_INCH))),
        Field::Snowfall => Some((&SNOW_BANDS[..], s.units.snow(MM_PER_INCH))),
        _ => None,
    };
    if let Some((bands, inch)) = depths {
        let unit = inch.split(' ').next_back().unwrap_or_default().to_owned();
        let depth = |inches: f64| if field == Field::Snowfall { s.units.snow(inches * MM_PER_INCH) } else { s.units.rain(inches * MM_PER_INCH) };
        let bands: Vec<_> = bands.iter().map(|(inches, color)| (depth(*inches), *color)).collect();
        let value = reading.and_then(|r| if field == Field::Snowfall { snow_band(r.value) } else { band(r.value) });
        return rainfall::bands(t, &bands, unit, value);
    }
    const STEPS: usize = 80;
    let kinds: &[Option<Falls>] = if field.has_kinds() { &[Some(Falls::Rain), Some(Falls::Snow), Some(Falls::Mix)] } else { &[None] };
    let (top, tall, apart) = if field.has_kinds() { (1.0, 5.0, 6.0) } else { (8.0, 8.0, 0.0) };
    let mut scale = el().key("legend").inert().w(LEGEND_W).h(34.0);
    for (i, kind) in kinds.iter().enumerate() {
        let mut bar = row().key(format!("bar-{i}")).absolute(0.0, top + i as f32 * apart).w(LEGEND_W).h(tall).clip_rounded(tall / 2.0);
        for step in 0..STEPS {
            let [r, g, b, a] = field.color(field.on_legend((step as f32 + 0.5) / STEPS as f32), *kind);
            bar = bar.child(el().w(LEGEND_W / STEPS as f32).h(tall).fill(rgb([r, g, b]).alpha(a as f32 / 255.0)));
        }
        scale = scale.child(bar);
    }
    for (value, tick) in field.ticks(s.units) {
        let label = row().key(format!("tick-{tick}")).absolute(field.along_legend(value) * LEGEND_W - 16.0, 20.0).w(32.0).justify_center();
        scale = scale.child(label.child(text(tick).font(TICK).color(t.soft())));
    }
    if let Some(reading) = reading.filter(|r| says(field, r).is_some()) {
        let marker = el().w(3.0).h(18.0).radius(1.5).fill(t.ink()).outline(1.5, 0.0, t.surface());
        scale = scale.child(marker.key("marker").absolute(field.along_legend(reading.value) * LEGEND_W - 1.5, 1.5).frame_motion(Anim::INSTANT));
    }
    scale
}

fn band(mm: f32) -> Option<usize> {
    crate::rainfall::band(mm as f64)
}

fn snow_band(mm: f32) -> Option<usize> {
    SNOW_BANDS.partition_point(|band| band.0 * MM_PER_INCH <= mm as f64).checked_sub(1)
}

/// What the colours stand for, when a total began, and what's particular to the model.
fn notes(s: &State, now: &Zoned) -> El {
    let (t, field) = (s.theme, s.forecast.field());
    let place = col().key("forecast-notes").grow(1.0).shrink().min_w(0.0).justify_center();
    let note = s.forecast.model().note(field);
    let step = s.forecast.step(now.timestamp().as_millisecond());
    if field.has_kinds() {
        let mut key = row().gap(10.0);
        for kind in Falls::ALL {
            // A colour from the middle of each.
            let [r, g, b, _] = field.color(field.on_legend(0.36), Some(kind));
            key = key.child(row().gap(5.0).items_center().child(dot(7.0, rgb([r, g, b]))).child(text(kind.name()).font(SMALL).color(t.soft())));
        }
        let place = place.gap(1.0).child(key);
        let average = step.filter(|_| field == Field::Rate).map(|step| averaged(s, &step, now));
        let words = average.into_iter().chain(note.map(str::to_owned)).collect::<Vec<_>>().join(". ");
        return if words.is_empty() { place } else { place.help(words.clone()).child(text(words).font(SMALL).color(t.soft()).w_full().truncate()) };
    }
    let since = step.filter(|_| field.is_total()).map(|step| {
        let run = s.forecast.picture_of(&step).map_or(step.run, |picture| picture.run);
        format!("Total since {} {}", at(run.ms, now).strftime("%a"), hour_of(&at(run.ms, now)))
    });
    let words = since.into_iter().chain(note.map(str::to_owned)).collect::<Vec<_>>().join(". ");
    if words.is_empty() { place } else { place.help(words.clone()).child(text(words).font(SMALL).color(t.soft()).wrap().w_full()) }
}

/// The hours that a rate is the average of, which grow longer further ahead: "Average from 1 PM to 7 PM".
fn averaged(s: &State, step: &Step, now: &Zoned) -> String {
    let (run, hour) = s.forecast.picture_of(step).map_or((step.run, step.hour), |picture| (picture.run, picture.hour));
    let clock = |hour: u16| hour_of(&at(run.at(hour), now));
    format!("Average from {} to {}", clock(s.forecast.hour_before(run, hour)), clock(hour))
}

/// A value in words. `None` where there's nothing to speak of.
fn says(field: Field, reading: &Reading) -> Option<f32> {
    let seen = match field {
        Field::Radar => reading.value >= 5.0,
        Field::Rate => reading.value >= crate::forecast::field::DRY_RATE,
        Field::Precipitation => band(reading.value).is_some(),
        Field::Snowfall => snow_band(reading.value).is_some(),
        _ => true,
    };
    seen.then_some(reading.value)
}

fn value_words(field: Field, reading: &Reading, units: Units) -> String {
    match (says(field, reading), reading.bearing) {
        (Some(value), Some(from)) => format!("{} {}", geo::compass(from), field.format(value, units)),
        (Some(value), None) => field.format(value, units),
        (None, _) => match field {
            Field::Radar => "No echo",
            Field::Snowfall => "No new snow",
            _ => "Dry",
        }
        .to_owned(),
    }
}

/// The value under the pointer, what's falling there, and the nearest city.
fn readout(s: &State) -> El {
    let (t, field) = (s.theme, s.forecast.field());
    let (value, detail) = match pointed(s) {
        Some(Some(reading)) => {
            let at = s.pointer.map(|at| s.camera.unproject(at, s.size)).unwrap_or(s.camera.center);
            let kind = reading.kind.filter(|_| says(field, &reading).is_some()).map(|kind| format!("{} \u{b7} ", kind.name()));
            (value_words(field, &reading, s.units), format!("{}{}", kind.unwrap_or_default(), whereabouts(at)))
        }
        Some(None) => ("No forecast here".to_owned(), format!("Outside {}\u{2019}s area", s.forecast.model().name())),
        None => (field.name().to_owned(), field.about().to_owned()),
    };
    col()
        .key("readout")
        .w(142.0)
        .gap(1.0)
        .child(text(value).font(VALUE).color(t.ink()))
        .child(text(detail).font(SMALL).color(t.soft()).w_full().truncate())
}

/// The nearest city, or far from any, the coordinates.
fn whereabouts(at: geo::Point) -> String {
    const NEAR_M: f64 = 160_000.0;
    let city = nearest_city(at);
    if geo::distance_bearing(city.at, at).0 < NEAR_M {
        return format!("Near {}", city.name);
    }
    let (lat, lon) = (at.lat(), at.lon());
    format!("{:.1}\u{b0} {}, {:.1}\u{b0} {}", lat.abs(), if lat < 0.0 { "S" } else { "N" }, lon.abs(), if lon < 0.0 { "W" } else { "E" })
}

// ---- over the map

/// What needs saying over the map: that the warnings are of now, and where the model stops.
pub fn map_notes(s: &State) -> Vec<String> {
    let Some(ms) = s.forecast_ms().filter(|_| s.forecast.on) else { return Vec::new() };
    let then = when(ms, &Zoned::now());
    let warned = s.warnings.iter().any(|w| in_sight(s, w)).then(|| match (s.warnings_link, s.warnings_ms) {
        (Link::Live, _) | (_, None) => format!("Outlined warnings are in effect now, not {then}"),
        (_, Some(checked)) => format!("Outlined warnings are from {}, not {then}", clock(checked)),
    });
    let outside = s.forecast_picture().filter(|picture| reaches_past(s, picture)).map(|_| format!("Stripes are outside {}\u{2019}s area", s.forecast.model().name()));
    warned.into_iter().chain(outside).collect()
}

fn reaches_past(s: &State, picture: &Picture) -> bool {
    let [w, h] = s.size;
    let spots = [[0.5, 0.5], [0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [1.0, 1.0], [0.0, 0.5], [1.0, 0.5], [0.5, 0.0], [0.5, 1.0]];
    spots.into_iter().any(|[x, y]| picture.grid.place(s.camera.unproject([x * w, y * h], s.size)).is_none())
}

/// Everything the model's licence asks to have said.
pub fn credit_card(s: &State) -> Option<El> {
    let t = s.theme;
    let credit = s.forecast.model().credit().filter(|_| s.forecast.on && s.forecast.credit_open)?;
    let close = row()
        .key("credit-close")
        .role("button")
        .label("Close")
        .h(26.0)
        .px(10.0)
        .items_center()
        .radius(7.0)
        .fill(t.tint(0.07))
        .hover(t.tint(0.05))
        .focusable(true)
        .on_press(|s: &mut State| s.forecast.credit_open = false)
        .child(text("Close").font(CONTROL).color(t.ink()));
    let words = col()
        .w(420.0)
        .padding(14.0)
        .gap(10.0)
        .child(text(s.forecast.model().full_name()).font(TITLE).color(t.ink()))
        .child(text(credit.full).font(BODY).color(t.prose()).wrap().w_full())
        .child(row().w_full().justify_end().child(close));
    let card = solid(glass(t, words)).key("credit-card");
    let place = col().key("credit-place").absolute(0.0, 0.0).w_full().h((s.window[1] - dock_h(s) - 2.0 * MARGIN).max(0.0)).justify_end().items_center();
    Some(place.frame_motion(Anim::INSTANT).child(card))
}

// ---- states for headless snapshots

/// A made-up winter storm over the middle of the country, on its way for nine hours.
pub fn scene(s: &mut State, field: Field) {
    scene_run(s, field, 0, 2);
}

/// From a model's run that started so many hours ago.
fn scene_run(s: &mut State, field: Field, model: usize, hours_ago: i64) {
    let run = crate::forecast::Run { ms: (now_ms() / HOUR_MS - hours_ago) * HOUR_MS };
    let hours = MODELS[model].hours(crate::forecast::Run { ms: 0 });
    let shown = hours.iter().copied().find(|hour| *hour as i64 >= hours_ago + 7).unwrap_or(9);
    let later = hours.iter().copied().filter(|hour| *hour > shown).take(3);
    let pictures = std::iter::once(shown).chain(later).map(|hour| Picture::example(field, run, hour)).collect();
    s.size = [1280.0, 820.0];
    s.camera = geo::Camera::around(geo::Point::from_lat_lon(39.5, -94.5), 900_000.0, s.size);
    s.put_radar_aside();
    s.show_example_forecast(model, run, hours, pictures);
    (s.warnings_link, s.warnings_ms) = (Link::Live, Some(now_ms()));
    s.pointer = Some([700.0, 390.0]);
}

pub fn scene_warned(s: &mut State) {
    stage_storm(s, &[(-28.0, -6.0)]);
    let camera = geo::Camera::around(s.site.at, 260_000.0, s.size);
    let warnings = s.warnings.clone();
    scene(s, Field::Radar);
    (s.camera, s.warnings, s.list_open) = (camera, warnings, true);
}

pub fn scene_late(s: &mut State) {
    scene_run(s, Field::Temperature, 0, 9);
}

pub fn scene_world(s: &mut State) {
    scene_run(s, Field::Rate, model("ifs"), 8);
    s.forecast.credit_open = true;
}

pub fn scene_loading(s: &mut State) {
    scene(s, Field::Radar);
    s.step_forecast(6);
}

pub fn scene_offline(s: &mut State) {
    scene_loading(s);
    crate::recovery::outage(s);
    s.forecast.link = Link::Offline;
}

fn model(id: &str) -> usize {
    MODELS.iter().position(|model| model.id() == id).expect("it's in the list")
}

/// The feed's own, over the country.
pub fn scene_live(s: &mut State, id: &str, field: Field, hours: i64) {
    (s.national, s.camera) = (true, geo::country(s.size));
    s.show_forecast();
    s.choose_model(model(id));
    s.choose_field(field);
    s.show_forecast_at(now_ms() + hours * HOUR_MS);
}

#[cfg(test)]
mod tests {
    use super::*;

    const NEW_YORK: &str = "2026-12-26T09:20[America/New_York]";

    fn ms(time: &str) -> i64 {
        time.parse::<Timestamp>().unwrap().as_millisecond()
    }

    #[test]
    fn a_time_to_come_always_names_its_day() {
        let now: Zoned = NEW_YORK.parse().unwrap();
        assert_eq!(when(ms("2026-12-26T17:00:00Z"), &now), "Sat 12 PM");
        assert_eq!(when(ms("2026-12-27T01:00:00Z"), &now), "Sat 8 PM");
        assert_eq!(when(ms("2026-12-31T18:00:00Z"), &now), "Thu 1 PM");
        assert_eq!(when(ms("2027-01-01T18:00:00Z"), &now), "Fri, Jan 1, 1 PM", "nearly a week on, the day alone could mislead");
        let kathmandu: Zoned = "2026-12-26T09:20[Asia/Kathmandu]".parse().unwrap();
        assert_eq!(when(ms("2026-12-26T12:00:00Z"), &kathmandu), "Sat 5:45 PM");
        assert_eq!(run_words(ms("2026-12-26T12:00:00Z"), &now), "7 AM run");
        assert_eq!(run_words(ms("2026-12-26T00:00:00Z"), &now), "Fri 7 PM run");
    }

    #[test]
    fn how_far_ahead_is_in_minutes_then_hours_then_days() {
        let said = [0, 20, 60, 89, 100, 7 * 60 + 10, 71 * 60, 72 * 60, 15 * 24 * 60].map(|minutes| ahead(minutes * 60_000, 0));
        assert_eq!(said, ["1 min ahead", "20 min ahead", "1 hour ahead", "1 hour ahead", "2 hours ahead", "7 hours ahead", "71 hours ahead", "3 days ahead", "15 days ahead"]);
    }

    #[test]
    fn days_change_at_midnight_where_the_user_is_even_as_clocks_change() {
        // Clocks go back on 1 November 2026, a day of 25 hours.
        let now: Zoned = "2026-10-31T09:00[America/New_York]".parse().unwrap();
        let found = midnights(ms("2026-10-31T14:00:00Z"), ms("2026-11-03T04:00:00Z"), &now);
        let found: Vec<i64> = found.iter().map(|day| day.timestamp().as_millisecond()).collect();
        assert_eq!(found, [ms("2026-11-01T04:00:00Z"), ms("2026-11-02T05:00:00Z")]);
    }

    #[test]
    fn every_state_says_forecast_and_none_reads_like_another() {
        let now = Zoned::now();
        let mut said: Vec<String> = Vec::new();
        let mut hear = |set: fn(&mut State)| {
            let mut s = State::new();
            set(&mut s);
            let (words, _) = headline(&s, &now);
            assert!(words.starts_with(&format!("{} forecast \u{b7} ", s.forecast.model().name())), "{words}");
            said.push(words);
        };
        hear(|s| scene(s, Field::Radar));
        hear(scene_loading);
        hear(scene_offline);
        hear(|s| {
            s.forecast.on = true;
            s.forecast.link = Link::Connecting;
        });
        hear(|s| {
            s.forecast.on = true;
            s.forecast.link = Link::Live;
        });
        hear(|s| {
            s.forecast.on = true;
            s.forecast.link = Link::Offline;
        });
        let words = said.join("\n");
        said.sort();
        said.dedup();
        assert_eq!(said.len(), 6, "{words}");
        assert!(words.contains("ahead") && words.contains("Loading") && words.contains("isn\u{2019}t loaded") && words.contains("No recent run"), "{words}");
    }

    #[test]
    fn an_old_run_says_how_old_and_that_it_is_late() {
        let now = Zoned::now();
        let mut s = State::new();
        scene(&mut s, Field::Radar);
        let (words, old) = source(&s, &now).unwrap();
        assert!(!old && words.contains(" run \u{b7} ") && words.ends_with("ago"), "{words}");
        s.forecast.link = Link::Offline;
        assert!(source(&s, &now).unwrap().0.ends_with("not updating"));
        scene_late(&mut s);
        let (words, old) = source(&s, &now).unwrap();
        assert!(old && (words.ends_with("9 hr ago") || words.ends_with("10 hr ago")), "{words}");
    }

    #[test]
    fn a_rate_says_which_hours_it_is_the_average_of() {
        let now: Zoned = NEW_YORK.parse().unwrap();
        let run = crate::forecast::Run { ms: ms("2026-12-26T12:00:00Z") };
        let mut s = State::new();
        let mut said = |id, hour| {
            s.show_example_forecast(model(id), run, vec![hour], Vec::new());
            averaged(&s, &Step { ms: run.at(hour), run, hour }, &now)
        };
        assert_eq!(said("ifs", 3), "Average from 7 AM to 10 AM", "from the run's start");
        assert_eq!(said("ifs", 144), "Average from 4 AM to 7 AM");
        assert_eq!(said("ifs", 150), "Average from 7 AM to 1 PM", "steps have grown longer");
        assert_eq!(said("aifs", 12), "Average from 1 PM to 7 PM");
    }

    #[test]
    fn a_reading_says_what_there_is_or_that_there_is_nothing() {
        let units = Units::default();
        let read = |value, kind, bearing| Reading { value, kind, bearing };
        assert_eq!(value_words(Field::Radar, &read(-10.0, None, None), units), "No echo");
        assert_eq!(value_words(Field::Radar, &read(42.0, Some(Falls::Snow), None), units), "42 dBZ");
        assert_eq!(value_words(Field::Precipitation, &read(0.0, None, None), units), "Dry");
        assert_eq!(value_words(Field::Snowfall, &read(1.0, None, None), units), "No new snow");
        assert!(value_words(Field::Wind, &read(10.0, None, Some(315.0)), units).starts_with("NW "));
        assert_eq!(whereabouts(geo::Point::from_lat_lon(-10.0, 100.0)), "10.0\u{b0} S, 100.0\u{b0} E");
        assert!(whereabouts(geo::Point::from_lat_lon(27.95, -82.46)).starts_with("Near "));
    }

    #[test]
    fn every_legend_has_marks_in_order_and_inside_it() {
        for units in [Units::default(), METRIC] {
            for field in Field::ALL.into_iter().filter(|field| field.legend().is_some()) {
                let ticks = field.ticks(units);
                let along: Vec<f32> = ticks.iter().map(|tick| field.along_legend(tick.0) * LEGEND_W).collect();
                assert!(ticks.len() >= 3 && along.windows(2).all(|w| w[1] - w[0] > 14.0), "{field:?}: {ticks:?} at {along:?}");
                assert!(along[0] >= 0.0 && along[along.len() - 1] < LEGEND_W, "{field:?}: {along:?}");
                for i in 0..=10 {
                    let there = i as f32 / 10.0;
                    assert!((field.along_legend(field.on_legend(there)) - there).abs() < 1e-3);
                }
            }
        }
    }
}
