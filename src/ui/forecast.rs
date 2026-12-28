//! A forecast's own bar, in place of the radar's: which model and field, the time on show, the timeline ahead, the
//! colours, and the value at the pointer. Violet says that none of it has happened.
//!
//! With two models side by side, each half has a header that says whose it is, from which run, and in how much detail. The
//! bar has what they share.

pub mod marks;
mod runs;
mod together;

pub use runs::{ONE_LINE_H, header as run_header, header_h as run_header_h, is_listing as is_listing_runs, is_shaded, part as runs_part, scene_list, scene_live_run, scene_missing, scene_older, scene_older_of, scene_playing, scene_total};

use jiff::{Timestamp, ToSpan, Zoned};

use super::*;
use crate::forecast::ensemble::View;
use crate::forecast::field::{Field, Kind as Falls, LITTLE_OVERHEAD, LITTLE_SMOKE, LITTLE_SPIN, SNOW_BANDS, epa_category};
use crate::forecast::picture::{Picture, Reading};
use crate::forecast::view::{Source, Status, Step, along_steps};
use crate::forecast::{Credit, HOUR_MS, Lead, MODELS, Model, Run};
use crate::rainfall::{BANDS, MM_PER_INCH};
use crate::recovery::now_ms;

pub const H: f32 = 118.0;
const WIDE: f32 = DOCK_W - 2.0 * DOCK_PAD;
const HEAD: TextStyle = TextStyle::new(13.0, 620.0).features("\"tnum\"");

/// The three rows of the bar.
pub fn dock(s: &State) -> El {
    let now = Zoned::now();
    let bottom = row()
        .w_full()
        .h(34.0)
        .gap(12.0)
        .items_center()
        .child(menus::shows(s))
        .child(legend(s))
        .child(notes(s, &now))
        .child(readout(s));
    col().key("dock").role("group").label("Forecast").w(DOCK_W).h(H).px(DOCK_PAD).pt(6.0).gap(4.0).child(strip(s, &now)).child(timeline(s, &now)).child(bottom)
}

// ---- words

/// A time to come, always with its day: "Sat 8 PM". A week on, that day could be either of two, so it has its date.
pub fn when(ms: i64, now: &Zoned) -> String {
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
    units::time_until(ms, now_ms).map_or_else(|| "now".to_owned(), |(n, unit)| format!("{n} {unit} ahead"))
}

/// When a run began, with the day unless it's today: "11 AM run", "Fri 7 PM run".
pub fn run_words(ms: i64, now: &Zoned) -> String {
    let time = at(ms, now);
    let clock = hour_of(&time);
    if time.date() == now.date() { format!("{clock} run") } else { format!("{} {clock} run", time.strftime("%a")) }
}

fn model_in(s: &State, side: Side) -> &'static dyn Model {
    MODELS[s.forecast.model_in(side)]
}

pub fn trouble(s: &State) -> &'static str {
    if s.online() { "Can\u{2019}t connect. Trying again." } else { "Offline" }
}

/// All the strip says, and whether it's bad news.
#[cfg(test)]
fn headline(s: &State, now: &Zoned) -> (String, bool) {
    let (words, bad) = time_or_trouble(s, now);
    (format!("{} \u{b7} {words}", whose(s)), bad)
}

/// Which models' forecast it is. It says so whatever else there is to say.
fn whose(s: &State) -> String {
    if s.forecast.is_split() {
        if s.forecast.models().any(|id| MODELS[id].members().is_some()) {
            return Side::BOTH.map(|side| together::title(s, side)).join(" and ");
        }
        return format!("{} forecasts", Side::BOTH.map(|side| model_in(s, side).name()).join(" and "));
    }
    let name = s.forecast.model().name();
    match together::what(s, Side::Left) {
        None => format!("{name} forecast"),
        // The time comes after it, and an older run leaves less room for both.
        Some(_) if s.forecast.chosen_run().is_some() => together::counted(s, Side::Left).unwrap_or_default(),
        Some(what) => format!("{name}: {}", lower_first(&what)),
    }
}

/// The time on show, or why there's nothing for it, and whether that's bad news.
pub fn time_or_trouble(s: &State, now: &Zoned) -> (String, bool) {
    let now_ms = now.timestamp().as_millisecond();
    let time = s.forecast_ms().map(|ms| (when(ms, now), ahead(ms, now_ms)));
    let statuses: Vec<Status> = s.forecast.sides().iter().map(|side| s.forecast.status_in(*side, now_ms)).collect();
    if s.forecast.is_split() {
        // The halves' headers say how each of them is doing.
        return match time {
            Some((time, ahead)) => (format!("{time} \u{b7} {ahead}"), false),
            None if statuses.contains(&Status::Unmatched) => ("No totals that started together".to_owned(), true),
            None if statuses.contains(&Status::Loading) => ("Finding the newest runs".to_owned(), false),
            None => (trouble(s).to_owned(), true),
        };
    }
    match (statuses[0], time) {
        (Status::Shown, Some((time, ahead))) => (format!("{time} \u{b7} {}", runs::instead_of_ahead(s).unwrap_or(ahead)), false),
        (Status::Cannot(_), Some((time, _))) => (format!("{time} \u{b7} Nothing from this run"), true),
        (Status::Cannot(_), None) => ("This run has no hours left".to_owned(), true),
        (Status::Offline, Some((time, _))) => (format!("{time} isn\u{2019}t loaded \u{b7} {}", trouble(s)), true),
        (Status::Offline, None) => (trouble(s).to_owned(), true),
        (Status::NoRuns, _) => ("No recent run has been published".to_owned(), true),
        (_, Some((time, _))) => (format!("{time} \u{b7} Loading"), false),
        (_, None) => ("Finding the newest run".to_owned(), false),
    }
}

fn lower_first(words: &str) -> String {
    let mut letters = words.chars();
    letters.next().map_or_else(String::new, |first| first.to_lowercase().chain(letters).collect())
}

/// The run that a half's hour on show comes from.
fn run_in(s: &State, side: Side, now: &Zoned) -> Option<Run> {
    s.forecast.run_in(side, &s.forecast.step(now.timestamp().as_millisecond())?)
}

/// Whether the newest run is older than it should be. One that was chosen is old on purpose.
fn is_overdue(s: &State, side: Side, now: &Zoned) -> bool {
    s.forecast.chosen_run().is_none() && s.forecast.is_late(side, now.timestamp().as_millisecond())
}

/// Which run that is and how old, and whether that's older than it should be.
pub fn source(s: &State, side: Side, now: &Zoned) -> Option<(String, bool)> {
    let (now_ms, run) = (now.timestamp().as_millisecond(), run_in(s, side, now)?);
    let words = run_words(run.ms, now);
    Some(match s.forecast.link_in(side) {
        Link::Offline => (format!("{words} \u{b7} not updating"), true),
        _ => (format!("{words} \u{b7} {}", ago((now_ms - run.ms) / 1000)), is_overdue(s, side, now)),
    })
}

const OLD_RUN: &str = "Newer runs are late or can\u{2019}t be reached";

/// How far apart the points of a half's forecast are.
fn detail(s: &State, side: Side, now: &Zoned) -> String {
    let model = model_in(s, side);
    km(run_in(s, side, now).map_or_else(|| model.field_km(s.forecast.field()), |run| model.run_km(run)))
}

/// "10 km", or "2.5 km".
pub fn km(km: f64) -> String {
    format!("{} km", (km * 10.0).round() / 10.0)
}

/// When a run's finer points come out, if they're still to come.
fn finer_to_come(s: &State, side: Side, now: &Zoned) -> Option<String> {
    let model = model_in(s, side);
    let from = s.forecast.source_in(side, &s.forecast.step(now.timestamp().as_millisecond())?)?;
    if from.run.fine || s.forecast.chosen_run().is_some() || !model.has(from.run.finer(), from.lead, s.forecast.field()) {
        return None;
    }
    let hours = (model.fine_minutes(from.run)? + 30) / 60;
    Some(format!("Those {} apart come out about {hours} hours after the start", km(model.cell_km())))
}

/// What the run and the distance between its points mean, and whether finer ones are still to come.
fn about_run(s: &State, side: Side, now: &Zoned) -> String {
    let finer = finer_to_come(s, side, now).map(|finer| format!(". {finer}"));
    format!("When this forecast was started, and how far apart its points are: {}{}", detail(s, side, now), finer.unwrap_or_default())
}

/// How far ahead a model goes: "48 hours", "16 days".
pub fn reach_of(model: &dyn Model) -> String {
    let furthest = model.furthest();
    if furthest > 72 { format!("{} days", furthest / 24) } else { format!("{furthest} hours") }
}

/// How large a model's cells are. Some fields may only come in larger ones.
pub fn cells_of(model: &dyn Model) -> String {
    let coarsest = model.fields().iter().map(|field| model.field_km(*field)).fold(model.cell_km(), f64::max);
    if coarsest > model.cell_km() { format!("{} to {}", model.cell_km(), km(coarsest)) } else { km(coarsest) }
}

/// What a model is, in full.
pub fn about_model(model: &dyn Model) -> String {
    let (far, cells) = (reach_of(model), cells_of(model));
    let quarters = if model.quarters() > 0 { format!(", every 15 minutes for the first {} hours", model.quarters()) } else { String::new() };
    let many = together::about(model).map(|many| format!("{many}. ")).unwrap_or_default();
    format!("{}. {many}{}, {cells}, up to {far} ahead{quarters}", model.full_name(), model.covers())
}

// ---- the strip

/// Whose forecast it is in violet, which the radar's bar never has, and from which run. Then the time. Each opens its own choices.
fn strip(s: &State, now: &Zoned) -> El {
    let t = s.theme;
    let (words, bad) = time_or_trouble(s, now);
    // The halves can't say this for themselves.
    let words = if let Some(why) = instead(s).filter(|_| s.forecast.is_split()) { format!("{words} \u{b7} {why}") } else { words };
    let color = |bad: bool| if bad { t.amber() } else { t.ink() };
    let run = runs::in_strip(s, now.timestamp().as_millisecond()).map(|(words, bad)| text(words).key("strip-run").role("status").font(HEAD).color(color(bad)));
    let time = menus::opener(s, "time", format!("{words}. How fast the forecast plays"), Open::Pace, text(words).font(HEAD).color(color(bad)).truncate()).shrink().min_w(0.0);
    row().key("strip").w_full().h(30.0).gap(8.0).items_center().child(model_button(s, now)).child(time).children(run).children(runs::back_button(s))
}

/// The model and the run on show, which side by side each half has for itself.
fn model_button(s: &State, now: &Zoned) -> El {
    let (t, side, whose) = (s.theme, s.forecast.focus(), whose(s));
    let run = if s.forecast.is_split() { None } else { source(s, side, now) };
    let help = if run.as_ref().is_some_and(|(_, late)| *late) { OLD_RUN.to_owned() } else { about_run(s, side, now) };
    let spoken = format!("{whose}{}. Choose the model and the run", run.as_ref().map_or_else(String::new, |(run, _)| format!(", {run}")));
    let is_older = s.forecast.older_run(now.timestamp().as_millisecond()).is_some();
    let run = run.map(|(run, late)| text(run).key("run-of").font(SMALL).color(if late || is_older { t.amber() } else { t.soft() }));
    let words = row().gap(8.0).items_center().child(text(whose).key("whose").font(HEAD).color(t.forecast_ink())).children(run);
    menus::opener(s, "model", spoken, Open::Models, words).help(help)
}

/// How far ahead a model goes and how fine it is, for the list of them. In a split map, one that has nothing in common with the
/// other half's can't be chosen.
pub fn model_in_short(s: &State, i: usize) -> String {
    let model = MODELS[i];
    if !s.forecast.can_choose(i) {
        return format!("Nothing in common with {}", model_in(s, s.forecast.focus().across()).name());
    }
    // A finger can't point at it to ask for the rest.
    let name = if phone::is_on() { format!("{}. ", model.full_name()) } else { String::new() };
    format!("{name}{}, {} ahead, {}", model.covers(), reach_of(model), cells_of(model))
}

// ---- the timeline

fn timeline(s: &State, now: &Zoned) -> El {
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

/// Every time there is, in its place, so that wider steps look wider. Quarter hours have shorter marks, and those loaded stand out.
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
    let hours = steps.iter().filter(|step| is_on_hour(step)).count();
    let thick = if span / hours as f32 > 5.0 { 2.0 } else { 1.0 };
    // Quarters stay apart even where an hour is only a few points wide.
    let quarter = (span / ((last.ms - first.ms) as f32 / HOUR_MS as f32) / 10.0).clamp(0.5, 1.0);
    let runs = |step: &Step| step.from.map(|from| from.map(|from| from.run.ms));
    for pair in steps.windows(2).filter(|pair| runs(&pair[0]) != runs(&pair[1])) {
        let x = (place(pair[0].ms) + place(pair[1].ms)) / 2.0;
        track = track.child(still(el().key(format!("run-{}", pair[1].ms)).absolute(x - 1.0, LINE - 7.0).w(2.0).h(14.0).radius(1.0).fill(t.forecast_ink())));
    }
    for step in steps {
        let (thick, tall) = if is_on_hour(step) { (thick, 7.0) } else { (quarter, 3.0) };
        let mark = el().key(format!("mark-{}", step.ms)).absolute(place(step.ms) - thick / 2.0, LINE - tall / 2.0).w(thick).h(tall).radius(thick / 2.0);
        track = track.child(still(mark.fill(t.tint(if s.forecast.has(step) { 0.62 } else { 0.2 }))));
    }
    let knob = el().key("knob").absolute(place(steps[index].ms) - 5.5, LINE - 5.5).size(11.0, 11.0).radius(5.5).fill(t.forecast_ink());
    track.child(still(knob.outline(2.0, 0.0, t.surface())))
}

fn is_on_hour(step: &Step) -> bool {
    step.ms % HOUR_MS == 0
}

// ---- the colours

/// What a half's model says where the pointer is. `None` with no pointer or picture, and `Some(None)` off the model's map.
pub fn pointed(s: &State, side: Side) -> Option<Option<Reading>> {
    Some(s.forecast_picture(side)?.at(s.camera.unproject(s.pointer?, s.size)))
}

/// Where the pointer is, the field's level is under the ground, rather than off the model's map.
fn is_underground(s: &State, side: Side) -> bool {
    let place = s.pointer.map(|at| s.camera.unproject(at, s.size));
    s.forecast_picture(side).zip(place).is_some_and(|(picture, place)| is_buried(picture, place))
}

/// Models leave nothing else out of a field on a level.
fn is_buried(picture: &Picture, place: geo::Point) -> bool {
    picture.field.level_mb().is_some() && picture.grid.cell(place).is_some() && picture.at(place).is_none()
}

fn legend(s: &State) -> El {
    let (t, field) = (s.theme, s.forecast.field());
    // Two marks would leave it unsaid which is whose.
    let reading = pointed(s, Side::Left).flatten().filter(|_| !s.forecast.is_split());
    let depths = match field {
        Field::Precipitation => Some((&BANDS[..], s.units.rain(MM_PER_INCH))),
        Field::Snowfall => Some((&SNOW_BANDS[..], s.units.snow(MM_PER_INCH))),
        _ => None,
    };
    if let Some((bands, inch)) = depths {
        let unit = inch.split(' ').next_back().unwrap_or_default().to_owned();
        let depth = |inches: f64| if field == Field::Snowfall { s.units.snow(inches * MM_PER_INCH) } else { s.units.rain(inches * MM_PER_INCH) };
        // Each with its shades up to the next, or up to twice its depth for the last.
        const SHADES: usize = 6;
        let shades = |from: f64, to: f64| (0..SHADES).map(|i| field.color(((from + (to - from) * i as f64 / SHADES as f64) * MM_PER_INCH) as f32 + 1e-3, None)).collect();
        let next = |i: usize| bands.get(i + 1).map_or(bands[i].0 * 2.0, |band| band.0);
        let bands: Vec<_> = bands.iter().enumerate().map(|(i, (inches, _))| (depth(*inches), shades(*inches, next(i)))).collect();
        let value = reading.and_then(|r| if field == Field::Snowfall { snow_band(r.value) } else { band(r.value) });
        return rainfall::bands(t, &bands, unit, value);
    }
    const SHADES: usize = 80;
    // Where each colour begins along it, and where the last ends: the map's own steps, or shades too close to tell apart.
    let edges: Vec<f32> = match field.steps() {
        [] => (0..=SHADES).map(|shade| shade as f32 / SHADES as f32).collect(),
        steps => steps.iter().map(|step| field.along_legend(*step)).take_while(|along| *along < 1.0).chain([1.0]).collect(),
    };
    let kinds: &[Option<Falls>] = if field.has_kinds() { &[Some(Falls::Rain), Some(Falls::Snow), Some(Falls::Mix)] } else { &[None] };
    let (top, tall, apart) = if field.has_kinds() { (1.0, 5.0, 6.0) } else { (8.0, 8.0, 0.0) };
    let mut scale = el().key("legend").inert().w(LEGEND_W).h(34.0);
    for (i, kind) in kinds.iter().enumerate() {
        let from = edges[0] * LEGEND_W;
        let mut bar = row().key(format!("bar-{i}")).absolute(from, top + i as f32 * apart).w(LEGEND_W - from).h(tall).clip_rounded(tall / 2.0);
        for edge in edges.windows(2) {
            let [r, g, b, a] = field.color(field.on_legend((edge[0] + edge[1]) / 2.0), *kind);
            bar = bar.child(el().w((edge[1] - edge[0]) * LEGEND_W).h(tall).fill(rgb([r, g, b]).alpha(a as f32 / 255.0)));
        }
        scale = scale.child(bar);
    }
    for (value, tick) in field.ticks(s.units) {
        let label = row().key(format!("tick-{tick}")).absolute(field.along_legend(value) * LEGEND_W - 16.0, 20.0).w(32.0).justify_center();
        scale = scale.child(label.child(text(tick).font(TICK).color(t.soft())));
    }
    if let Some(reading) = reading.filter(|r| says(field, r).is_some() && field.along_legend(r.value) >= edges[0]) {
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

/// What the colours stand for, and what's particular to the model. Side by side, the halves say that for themselves.
fn notes(s: &State, now: &Zoned) -> El {
    let (t, field, split) = (s.theme, s.forecast.field(), s.forecast.is_split());
    let place = col().key("forecast-notes").grow(1.0).shrink().min_w(0.0).justify_center();
    let (words, more) = if split { Default::default() } else { small_print(s, now) };
    if field.has_kinds() {
        let kinds = Falls::ALL.map(|kind| {
            // A colour from the middle of each.
            let [r, g, b, _] = field.color(field.on_legend(0.36), Some(kind));
            row().gap(5.0).items_center().child(dot(7.0, rgb([r, g, b]))).child(text(kind.name()).font(SMALL).color(t.soft()))
        });
        let line = |kinds: &[El]| row().gap(8.0).children(kinds.iter().cloned());
        // Two models' values need the room beside it.
        let key = if split { col().child(line(&kinds[..2])).child(line(&kinds[2..])) } else { line(&kinds) };
        let place = place.gap(1.0).child(key);
        return if words.is_empty() { place } else { place.help(words.clone()).child(text(words).font(SMALL).color(t.soft()).w_full().truncate()) };
    }
    // What the pointer is over can lengthen the words. A fourth line would run into the timeline.
    if words.is_empty() { place } else { place.help(more).child(text(words).font(SMALL).color(t.soft()).max_lines(3).w_full()) }
}

/// What the bar has room to say of the colours, and all there is to say.
fn small_print(s: &State, now: &Zoned) -> (String, String) {
    let (field, others) = (s.forecast.field(), particulars(s, Side::Left, now));
    let what_for = purpose(field).map(str::to_owned);
    let Some(meaning) = together::meaning(s, now, others.is_empty()) else {
        let more = what_for.into_iter().chain(others).collect::<Vec<_>>().join(". ");
        // A total's many colours leave no room for what sets its model apart.
        let caveat = model_in(s, Side::Left).note(field).filter(|_| field.is_total());
        let words = caveat.and_then(|caveat| more.strip_suffix(caveat)?.strip_suffix(". ")).unwrap_or(&more).to_owned();
        return (words, more);
    };
    // That it's an average matters more than what the field is for.
    let words = [vec![meaning], others].concat().join(". ");
    let measure = matches!(field, Field::Spread(_)).then(|| "This is the standard deviation".to_owned());
    let more = measure.into_iter().chain(what_for).fold(words.clone(), |words, more| format!("{words}. {more}"));
    (words, more)
}

/// What a field that's higher up has to do with the weather down here, whichever model it's from.
fn purpose(field: Field) -> Option<&'static str> {
    match field {
        Field::JetStream => Some("It steers storms, which form near its fastest parts"),
        Field::Spin => Some("Yellow to purple gives storms their push"),
        Field::TemperatureAloft => Some("Warm and cold air on the move. Dark line is freezing"),
        Field::Moisture => Some("All the vapor in the sky, as a depth of rain"),
        _ => None,
    }
}

/// Why the halves show another field than the one chosen.
fn instead(s: &State) -> Option<String> {
    let (model, chosen) = s.forecast.lacks_chosen().filter(|_| s.forecast.field() != s.forecast.chosen())?;
    if chosen.view() != View::Average && MODELS[model].members().is_none() {
        return Some(format!("{} is one forecast, so this is the average", MODELS[model].name()));
    }
    let name = if chosen == Field::Rate { "rain and snow rates".to_owned() } else { chosen.name().to_lowercase() };
    Some(format!("{} has no {name}", MODELS[model].name()))
}

/// When a half's total began or which hours its rate averages, how bad its smoke is, whether it lacks the quarter hours that other fields have, and what
/// sets its model apart.
fn particulars(s: &State, side: Side, now: &Zoned) -> Vec<String> {
    let field = s.forecast.field();
    let from = s.forecast.step(now.timestamp().as_millisecond()).and_then(|step| s.forecast.source_in(side, &step));
    let since = from.and_then(|from| match field {
        Field::Rate => Some(averaged(s, side, from, now)),
        Field::Smoke => Some(smoke_words(s, side)),
        Field::SmokeOverhead => Some("The air at the ground can still be clear".to_owned()),
        _ if field.is_total() => Some(format!("Total since {} {}", at(from.run.at(from.since), now).strftime("%a"), hour_of(&at(from.run.at(from.since), now)))),
        _ => None,
    });
    let model = model_in(s, side);
    let is_hourly = from.is_some_and(|from| model.quarters() > 0 && !model.has(from.run, Lead::minutes(15), field));
    let hourly = is_hourly.then(|| "Hourly only".to_owned());
    since.into_iter().chain(hourly).chain(model.note(field).map(str::to_owned)).collect()
}

/// What EPA would say of the smoke at the pointer, or what the legend's marks are. Its steps are for a day's average of all fine
/// particles, and this is one moment's smoke, so neither may pass for an air quality reading.
fn smoke_words(s: &State, side: Side) -> String {
    match pointed(s, side).flatten().and_then(|reading| says(Field::Smoke, &reading)) {
        Some(value) => format!("EPA calls 24 hours at this level {}. This is one moment", epa_category(value).to_lowercase()),
        None => "EPA\u{2019}s air quality steps, which are for 24 hours. This is one moment".to_owned(),
    }
}

/// The hours that a rate is the average of, which grow longer further ahead: "Average from 1 PM to 7 PM".
fn averaged(s: &State, side: Side, from: Source, now: &Zoned) -> String {
    let clock = |lead: Lead| hour_of(&at(from.run.at(lead), now));
    format!("Average from {} to {}", clock(s.forecast.lead_before(side, from)), clock(from.lead))
}

/// A value in words. `None` where there's nothing to speak of.
fn says(field: Field, reading: &Reading) -> Option<f32> {
    let seen = match field {
        Field::Radar => reading.value >= 5.0,
        Field::Rate => reading.value >= crate::forecast::field::DRY_RATE,
        Field::Precipitation => band(reading.value).is_some(),
        Field::Snowfall => snow_band(reading.value).is_some(),
        Field::Smoke => reading.value >= LITTLE_SMOKE,
        Field::SmokeOverhead => reading.value >= LITTLE_OVERHEAD,
        Field::Spin => reading.value.abs() >= LITTLE_SPIN,
        _ => true,
    };
    seen.then_some(reading.value)
}

pub fn value_words(field: Field, reading: &Reading, units: Units) -> String {
    match (says(field, reading), reading.bearing) {
        (Some(value), Some(from)) if field.is_wind() => format!("{} {}", geo::compass(from), field.format(value, units)),
        (Some(value), _) => field.format(value, units),
        (None, _) => match field {
            Field::Radar => "No echo",
            Field::Snowfall => "No new snow",
            Field::Smoke | Field::SmokeOverhead => "Little or no smoke",
            Field::Spin => "Little or no spin",
            _ => "Dry",
        }
        .to_owned(),
    }
}

/// The value under the pointer, what's falling there, and the nearest city. Side by side, both models' values, each with its
/// name.
fn readout(s: &State) -> El {
    let (t, field) = (s.theme, s.forecast.field());
    let place = || whereabouts(s.pointer.map(|at| s.camera.unproject(at, s.size)).unwrap_or(s.camera.center));
    let mut width = 142.0;
    let (value, detail) = if s.forecast.is_split() {
        width = if field.has_kinds() { 240.0 } else { 262.0 };
        let readings = Side::BOTH.map(|side| pointed(s, side));
        let value = |side: Side| {
            let value = match &readings[side as usize] {
                Some(Some(reading)) => value_words(field, reading, s.units),
                Some(None) if is_underground(s, side) => "underground".to_owned(),
                Some(None) => "outside".to_owned(),
                None => "\u{2013}".to_owned(),
            };
            let whose = if model_in(s, side).members().is_some() && field.view() == View::Average { together::title(s, side) } else { model_in(s, side).name().to_owned() };
            format!("{whose} {value}")
        };
        if readings.iter().all(Option::is_none) { (field.short_name().to_owned(), field.about().to_owned()) } else { (Side::BOTH.map(value).join(" \u{b7} "), place()) }
    } else {
        match pointed(s, Side::Left) {
            Some(Some(reading)) => {
                let kind = reading.kind.filter(|_| says(field, &reading).is_some()).map(|kind| format!("{} \u{b7} ", kind.name()));
                let wind = reading.bearing.filter(|_| !field.is_wind()).map(|from| format!("{} wind \u{b7} ", geo::compass(from)));
                let detail = match together::short(s, Side::Left) {
                    // Beside a total's long legend there's no room for the place too.
                    Some(of) if field.is_total() => of,
                    Some(of) => {
                        width = 178.0;
                        format!("{of} \u{b7} {}", place())
                    }
                    None => format!("{}{}", kind.or(wind).unwrap_or_default(), place()),
                };
                (value_words(field, &reading, s.units), detail)
            }
            Some(None) if is_underground(s, Side::Left) => ("Underground here".to_owned(), "The land is higher".to_owned()),
            Some(None) => ("No forecast here".to_owned(), format!("Outside {}\u{2019}s area", s.forecast.model().name())),
            None => (field.short_name().to_owned(), field.about().to_owned()),
        }
    };
    col()
        .key("readout")
        .w(width)
        .shrink()
        .gap(1.0)
        .child(text(value).font(VALUE).color(t.ink()).w_full().truncate())
        .child(text(detail).font(SMALL).color(t.soft()).w_full().truncate())
}

/// The nearest city, or far from any, the coordinates.
pub fn whereabouts(at: geo::Point) -> String {
    const NEAR_M: f64 = 160_000.0;
    let city = dock::nearest_city(at);
    if geo::distance_bearing(city.at, at).0 < NEAR_M {
        return format!("Near {}", city.name);
    }
    let (lat, lon) = (at.lat(), at.lon());
    format!("{:.1}\u{b0} {}, {:.1}\u{b0} {}", lat.abs(), if lat < 0.0 { "S" } else { "N" }, lon.abs(), if lon < 0.0 { "W" } else { "E" })
}

// ---- over the map

/// Whose forecast a half is, how large its cells are, which run it's from, and what's particular to it. If it has nothing for
/// the time on show, that comes first. The half in focus is ringed, and a press moves the focus.
pub fn header(s: &State, side: Side) -> El {
    let (t, model, focused, now) = (s.theme, model_in(s, side), s.forecast.focus() == side, Zoned::now());
    let cells = format!("{} cells", detail(s, side, &now));
    let small = |words: String, color: Color| text(words).font(SMALL).color(color).w_full();
    let title = row()
        .w_full()
        .items_center()
        .child(text(model.name()).font(STRONG).color(if focused { t.ink() } else { t.soft() }))
        .child(spacer())
        .child(text(cells.clone()).font(SMALL).color(t.soft()));
    let mut words = col()
        .key("header")
        .role("radio")
        .checked(focused)
        .help("Choose this half\u{2019}s model in the bar below")
        .w(super::compare::HEADER_W)
        .px(10.0)
        .pt(7.0)
        .pb(8.0)
        .gap(1.0)
        .hover(t.tint(0.05))
        .focusable(true)
        .on_press(move |s: &mut State| s.focus_half(side))
        .child(title)
        // Set against a single forecast, an average has to say what it is as plainly as whose.
        .children(together::what(s, side).map(|what| text(what).font(STRONG).color(if focused { t.ink() } else { t.soft() }).w_full()));
    let mut spoken = vec![name(s, side), cells];
    spoken.extend(together::what(s, side));
    if let Some((run, old)) = source(s, side, &now) {
        words = words.child(small(run.clone(), if old { t.amber() } else { t.soft() }).truncate());
        spoken.push(run);
    }
    if let Some((status, bad)) = missing(s, side, &now) {
        words = words.child(small(status.clone(), if bad { t.amber() } else { t.soft() }).wrap());
        spoken.push(status);
    } else {
        let notes: Vec<String> = together::brief(s, side, &now).into_iter().chain(particulars(s, side, &now)).collect();
        if !notes.is_empty() {
            words = words.children(notes.iter().map(|note| small(note.clone(), t.soft()).truncate())).help(notes.join(". "));
        }
        spoken.extend(notes);
    }
    let surface = glass(t, words.label(spoken.join(". "))).key("header-surface").radius(11.0);
    let surface = if focused { surface.border(1.5, t.forecast()) } else { surface };
    let [left, top] = super::compare::header_at(s, side);
    surface.absolute(left, top).on_pointer_move_local(|s: &mut State, _, _| s.forget_pointer())
}

/// Dims a half that has nothing for the time on show, so that its bare map never looks like a dry forecast.
pub fn shade(s: &State, side: Side) -> El {
    let empty = missing(s, side, &Zoned::now()).is_some_and(|(_, bad)| bad);
    let shade = el().key("shade").absolute(0.0, 0.0).w_full().h_full().inert();
    if empty { shade.fill(s.theme.surface().alpha(0.6)) } else { shade }
}

/// What a half is called aloud.
pub fn name(s: &State, side: Side) -> String {
    format!("{} half, {}", side.pick("Left", "Right"), together::title(s, side))
}

/// Why a half shows no forecast, and whether that's more than a wait.
fn missing(s: &State, side: Side, now: &Zoned) -> Option<(String, bool)> {
    let time = s.forecast_ms().map(|ms| when(ms, now));
    Some(match (s.forecast.status_in(side, now.timestamp().as_millisecond()), time) {
        (Status::Shown, _) => return None,
        (Status::Loading, Some(time)) => (format!("Loading {time}"), false),
        (Status::Loading, None) => ("Finding the newest run".to_owned(), false),
        (Status::Offline, Some(time)) => (format!("{time} isn\u{2019}t loaded. {}", trouble(s)), true),
        (Status::Offline, None) => (trouble(s).to_owned(), true),
        (Status::NoRuns, _) => ("No recent run has been published".to_owned(), true),
        (Status::Ended(last), Some(time)) => (format!("No forecast for {time}. It ends {}", when(last, now)), true),
        (Status::Ended(last), None) => (format!("It ends {}", when(last, now)), true),
        (Status::Cannot(why), _) => (runs::cannot(s, why, now), true),
        (Status::Unmatched, _) => (format!("No total that started with {}\u{2019}s", model_in(s, side.across()).name()), true),
    })
}

/// What needs saying over the map: that the warnings are of now, and where the model stops.
pub fn map_notes(s: &State) -> Vec<String> {
    let Some(ms) = s.forecast_ms().filter(|_| s.forecast.on) else { return Vec::new() };
    let then = when(ms, &Zoned::now());
    let outlined: Vec<&Warning> = s.warnings.list.iter().filter(|w| s.is_on_map(w) && in_sight(s, w)).collect();
    let old = outlined.iter().filter(|w| !s.warnings.is_live(w.kind)).filter_map(|w| s.warnings.heard(w.kind.source()).at_ms).min();
    let warned = (!outlined.is_empty()).then(|| match old {
        None => format!("Outlined warnings are as of now, not {then}"),
        Some(checked) => format!("Outlined warnings are from {}, not {then}", clock(checked)),
    });
    let outside: Vec<String> = s.forecast.sides().iter().filter(|side| s.forecast_picture(**side).is_some_and(|picture| reaches_past(s, picture))).map(|side| format!("{}\u{2019}s", model_in(s, *side).name())).collect();
    let mut stripes = Vec::new();
    if !outside.is_empty() {
        stripes.push(format!("outside {} area{}", outside.join(" and "), if outside.len() > 1 { "s" } else { "" }));
    }
    if s.forecast.sides().iter().filter_map(|side| s.forecast_picture(*side)).any(|picture| shows_buried(s, picture)) {
        stripes.push("where the land is higher than this".to_owned());
    }
    let stripes = (!stripes.is_empty()).then(|| format!("Stripes are {}", stripes.join(", or ")));
    warned.into_iter().chain(stripes).collect()
}

/// Whether there's a stretch in view where the field's level is under the ground.
fn shows_buried(s: &State, picture: &Picture) -> bool {
    const ACROSS: usize = 24;
    const DOWN: usize = 16;
    let place = |i: usize| s.camera.unproject([(i % ACROSS) as f32 / (ACROSS - 1) as f32 * s.size[0], (i / ACROSS) as f32 / (DOWN - 1) as f32 * s.size[1]], s.size);
    picture.field.level_mb().is_some() && (0..ACROSS * DOWN).any(|i| is_buried(picture, place(i)))
}

fn reaches_past(s: &State, picture: &Picture) -> bool {
    let [w, h] = s.size;
    let spots = [[0.5, 0.5], [0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [1.0, 1.0], [0.0, 0.5], [1.0, 0.5], [0.5, 0.0], [0.5, 1.0]];
    spots.into_iter().any(|[x, y]| picture.grid.place(s.camera.unproject([x * w, y * h], s.size)).is_none())
}

/// The credits that the models on show ask for, each once, with the models it's for.
pub fn credits(s: &State) -> Vec<(Credit, Vec<&'static str>)> {
    let mut credits: Vec<(Credit, Vec<&'static str>)> = Vec::new();
    for model in s.forecast.models().filter(|_| s.forecast.on).map(|id| MODELS[id]) {
        let Some(credit) = model.credit() else { continue };
        match credits.iter_mut().find(|held| held.0.full == credit.full) {
            Some(held) => held.1.push(model.full_name()),
            None => credits.push((credit, vec![model.full_name()])),
        }
    }
    credits
}

/// Everything the models' licences ask to have said.
pub fn credit_card(s: &State) -> Option<El> {
    let t = s.theme;
    let credits = credits(s);
    if credits.is_empty() || !s.forecast.credit_open {
        return None;
    }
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
    let mut words = col().w(420.0).padding(14.0).gap(10.0);
    for (credit, models) in credits {
        words = words.children(models.into_iter().map(|name| text(name).font(TITLE).color(t.ink()))).child(text(credit.full).font(BODY).color(t.prose()).wrap().w_full());
    }
    let words = words.child(row().w_full().justify_end().child(close));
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
    let run = Run::new((now_ms() / HOUR_MS - hours_ago) * HOUR_MS);
    let leads: Vec<Lead> = MODELS[model].leads(Run::new(0)).into_iter().filter(|lead| MODELS[model].has(run, *lead, field)).collect();
    let from = Lead::hours(hours_ago as u16 + 7);
    let pictures = leads.iter().filter(|lead| **lead >= from).take(4).map(|lead| Picture::example(field, run, *lead)).collect();
    s.size = [1280.0, 820.0];
    s.camera = geo::Camera::around(geo::Point::from_lat_lon(39.5, -94.5), 900_000.0, s.size);
    s.put_radar_aside();
    s.show_example_forecast(model, run, leads, pictures);
    s.warnings.stage(Vec::new());
    s.pointer = Some([700.0, 390.0]);
}

/// Smoke from a made-up fire on the plains, with the pointer in the thick of it.
pub fn scene_smoke(s: &mut State, field: Field) {
    scene(s, field);
    s.pointer = Some([590.0, 450.0]);
}

/// Higher up, as a model of the whole world has it.
pub fn scene_aloft(s: &mut State, field: Field) {
    scene_run(s, field, model("gfs"), 2);
}

pub fn scene_warned(s: &mut State) {
    scenes::stage_storm(s, &[(-28.0, -6.0)]);
    let camera = geo::Camera::around(s.site.at, 260_000.0, s.size);
    let warnings = s.warnings.list.clone();
    scene(s, Field::Radar);
    s.warnings.stage(warnings.to_vec());
    (s.camera, s.list_open) = (camera, true);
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
    s.forecast.links.fill(Link::Offline);
}

fn model(id: &str) -> usize {
    MODELS.iter().position(|model| model.id() == id).expect("it's in the list")
}

/// Two models' storms side by side, with the pointer over the left one.
pub fn scene_beside(s: &mut State, field: Field) {
    scene_run(s, field, model("hrrr"), 7);
    s.show_example_beside(model("gfs"));
    s.enter(Side::Left);
    s.pointer = Some([330.0, 390.0]);
}

/// An average of many forecasts, how far they disagree, or a chance.
pub fn scene_many(s: &mut State, id: &str, field: Field) {
    scene_run(s, field, model(id), 6);
}

/// One forecast beside an average of many, which looks just as sure of itself.
pub fn scene_beside_average(s: &mut State, field: Field) {
    scene_run(s, field, model("hrrr"), 7);
    s.show_example_beside(model("refs"));
    s.enter(Side::Left);
    s.pointer = Some([330.0, 390.0]);
}

/// Past the last hour of the one on the left.
pub fn scene_beside_ended(s: &mut State) {
    scene_beside(s, Field::Temperature);
    s.show_forecast_at(now_ms() + 50 * HOUR_MS);
}

/// The feed's own, over the country.
pub fn scene_live(s: &mut State, id: &str, field: Field, hours: i64) {
    (s.national, s.camera) = (true, geo::country(s.size));
    s.show_forecast();
    s.choose_model(model(id));
    s.choose_field(field);
    s.show_forecast_at(now_ms() + hours * HOUR_MS);
}

pub fn scene_live_beside(s: &mut State, [left, right]: [&str; 2], field: Field, hours: i64) {
    scene_live(s, left, field, hours);
    s.toggle_compare();
    s.focus_half(Side::Right);
    s.choose_model(model(right));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::forecast::ensemble::{Chance, Spread};

    const NEW_YORK: &str = "2026-12-26T09:20[America/New_York]";

    fn ms(time: &str) -> i64 {
        time.parse::<Timestamp>().unwrap().as_millisecond()
    }

    #[test]
    fn a_time_to_come_always_names_its_day() {
        let now: Zoned = NEW_YORK.parse().unwrap();
        assert_eq!(when(ms("2026-12-26T17:00:00Z"), &now), "Sat 12 PM");
        assert_eq!(when(ms("2026-12-27T01:00:00Z"), &now), "Sat 8 PM");
        assert_eq!(when(ms("2026-12-27T01:15:00Z"), &now), "Sat 8:15 PM");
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
        assert_eq!(said, ["now", "20 min ahead", "1 hour ahead", "1 hour ahead", "2 hours ahead", "7 hours ahead", "71 hours ahead", "3 days ahead", "15 days ahead"]);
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
            s.forecast.links.fill(Link::Connecting);
        });
        hear(|s| {
            s.forecast.on = true;
            s.forecast.links.fill(Link::Live);
        });
        hear(|s| {
            s.forecast.on = true;
            s.forecast.links.fill(Link::Offline);
        });
        let words = said.join("\n");
        said.sort();
        said.dedup();
        assert_eq!(said.len(), 6, "{words}");
        assert!(words.contains("ahead") && words.contains("Loading") && words.contains("isn\u{2019}t loaded") && words.contains("No recent run"), "{words}");
    }

    /// Every field of every model that puts many forecasts together, with a picture of it on show.
    fn each_of_many(mut see: impl FnMut(&State, &'static dyn Model, Field)) {
        for (i, model) in MODELS.iter().enumerate().filter(|(_, model)| model.members().is_some()) {
            for field in model.fields() {
                let mut s = State::new();
                scene_run(&mut s, *field, i, 6);
                see(&s, *model, *field);
            }
        }
    }

    #[test]
    fn many_forecasts_never_read_as_one_and_always_say_how_many_they_are() {
        let now = Zoned::now();
        each_of_many(|s, model, field| {
            let (words, bad) = headline(s, &now);
            let of = model.members().unwrap();
            let what = match field.view() {
                View::Average => format!("{}: average of {of} forecasts \u{b7} ", model.name()),
                View::Disagreement => format!("{}: how far {of} forecasts disagree \u{b7} ", model.name()),
                View::Chance => format!("{}: chance from {of} forecasts \u{b7} ", model.name()),
            };
            assert!(words.starts_with(&what) && !bad, "{field:?}: {words}");
            let said = together::short(s, Side::Left).unwrap();
            assert!(["Average of ", "Spread of ", "Chance"].iter().any(|word| said.starts_with(word)), "{field:?}: {said}");
            assert!(!name(s, Side::Left).ends_with(" forecast"), "{field:?}");
        });
    }

    #[test]
    fn what_many_forecasts_mean_fits_in_three_lines_of_the_bar() {
        let now = Zoned::now();
        each_of_many(|s, model, field| {
            let (words, more) = small_print(s, &now);
            assert!(words.chars().count() <= 80 && more.starts_with(&words), "{} {field:?}: {words}", model.name());
            let what = match field.view() {
                View::Average => "nsemble mean",
                View::Disagreement => "of the average",
                View::Chance => " to ",
            };
            assert_eq!(more.contains("standard deviation"), field.view() == View::Disagreement, "{field:?}: {more}");
            assert!(words.contains(what) || field == Field::Chance(Chance::Freezing) && words.starts_with("At "), "{field:?}: {words}");
        });
    }

    #[test]
    fn many_forecasts_say_when_they_are_late_or_out_of_reach_as_one_does() {
        let now = Zoned::now();
        let mut s = State::new();
        let run = Run::new(now_ms().div_euclid(HOUR_MS) * HOUR_MS);
        s.show_example_forecast(model("gefs"), run, [6, 9].map(Lead::hours).to_vec(), Vec::new());
        s.choose_field(Field::Temperature);
        let (words, _) = headline(&s, &now);
        assert!(words.starts_with("GEFS: average of many forecasts \u{b7} ") && words.contains("Loading"), "{words}");
        s.forecast.links.fill(Link::Offline);
        let (words, bad) = headline(&s, &now);
        assert!(bad && words.contains("isn\u{2019}t loaded"), "{words}");
        s.show_example_forecast(model("gefs"), run, Vec::new(), Vec::new());
        s.forecast.links.fill(Link::Offline);
        let (words, bad) = headline(&s, &now);
        assert!(bad && words.starts_with("GEFS: average of many forecasts \u{b7} "), "{words}");
    }

    #[test]
    fn an_average_beside_a_forecast_says_so_in_every_place_that_names_it() {
        let now = Zoned::now();
        let mut s = State::new();
        scene_beside_average(&mut s, Field::Temperature);
        assert!(headline(&s, &now).0.starts_with("HRRR forecast and REFS average \u{b7} "));
        assert_eq!(Side::BOTH.map(|side| name(&s, side)), ["Left half, HRRR forecast", "Right half, REFS average"]);
        assert_eq!(Side::BOTH.map(|side| together::what(&s, side)), [None, Some("Average of 14 forecasts".to_owned())]);
        assert_eq!(together::brief(&s, Side::Left, &now), None);
        assert_eq!(s.forecast.views(), [View::Average], "a single forecast has neither of the others");
    }

    #[test]
    fn an_older_run_of_many_forecasts_still_says_what_it_is() {
        for (id, field, said) in [
            ("refs", Field::Temperature, "REFS average"),
            ("gefs", Field::Spread(Spread::Temperature), "GEFS spread"),
            ("ifs_ens", Field::Chance(Chance::RainInch), "Euro ensemble chance"),
        ] {
            let mut s = State::new();
            scene_older_of(&mut s, id, field);
            assert!(runs::header_text(&s).starts_with(said), "{}", runs::header_text(&s));
            assert!(headline(&s, &Zoned::now()).0.starts_with(said), "{id}");
        }
    }

    #[test]
    fn a_half_says_whose_it_is_and_why_it_is_empty() {
        let now = Zoned::now();
        let mut s = State::new();
        scene_beside(&mut s, Field::Temperature);
        assert!(headline(&s, &now).0.starts_with("HRRR and GFS forecasts \u{b7} "));
        assert_eq!(Side::BOTH.map(|side| name(&s, side)), ["Left half, HRRR forecast", "Right half, GFS forecast"]);
        assert_eq!(Side::BOTH.map(|side| missing(&s, side, &now)), [None, None]);
        assert!(Side::BOTH.iter().all(|side| source(&s, *side, &now).unwrap().0.contains(" run \u{b7} ")));
        assert_eq!(Side::BOTH.map(|side| detail(&s, side, &now)), ["3 km", "25 km"]);
        scene_beside_ended(&mut s);
        let (words, bad) = missing(&s, Side::Left, &now).unwrap();
        assert!(bad && words.starts_with("No forecast for ") && words.contains(". It ends "), "{words}");
        assert_eq!(missing(&s, Side::Right, &now).unwrap().0.split(' ').next(), Some("Loading"));
        assert!(source(&s, Side::Left, &now).is_none(), "a run that isn't on show goes unnamed");
    }

    #[test]
    fn an_old_run_says_how_old_and_that_it_is_late() {
        let now = Zoned::now();
        let mut s = State::new();
        scene(&mut s, Field::Radar);
        let (words, old) = source(&s, Side::Left, &now).unwrap();
        assert!(!old && words.contains(" run \u{b7} ") && words.ends_with("ago"), "{words}");
        s.forecast.links.fill(Link::Offline);
        assert!(source(&s, Side::Left, &now).unwrap().0.ends_with("not updating"));
        scene_late(&mut s);
        let (words, old) = source(&s, Side::Left, &now).unwrap();
        assert!(old && (words.ends_with("9 hr ago") || words.ends_with("10 hr ago")), "{words}");
    }

    #[test]
    fn the_bar_says_how_far_apart_the_points_on_show_are() {
        let now = Zoned::now();
        let run = Run::new(now_ms().div_euclid(HOUR_MS) * HOUR_MS);
        let mut s = State::new();
        for (run, cells, more) in [(run, "25 km", true), (run.finer(), "10 km", false)] {
            s.show_example_forecast(model("ifs"), run, vec![Lead::hours(6)], Vec::new());
            let about = about_run(&s, Side::Left, &now);
            assert_eq!(detail(&s, Side::Left, &now), cells);
            assert!(about.contains(cells) && about.contains("Those 10 km apart come out") == more, "{about}");
        }
        assert_eq!([2.5, 3.0, 28.0].map(km), ["2.5 km", "3 km", "28 km"]);
    }

    #[test]
    fn a_field_that_only_comes_in_larger_cells_says_so() {
        let now = Zoned::now();
        let run = Run::new(now_ms().div_euclid(HOUR_MS) * HOUR_MS);
        let mut s = State::new();
        s.show_example_forecast(model("gfs"), run.finer(), [6, 60].map(Lead::hours).to_vec(), Vec::new());
        let mut shown = |field, hour| {
            s.choose_field(field);
            s.show_forecast_at(run.at(Lead::hours(hour)));
            (detail(&s, Side::Left, &now), about_run(&s, Side::Left, &now).contains("come out"))
        };
        assert_eq!(shown(Field::Temperature, 60), ("13 km".to_owned(), false));
        assert_eq!(shown(Field::Radar, 6), ("25 km".to_owned(), false), "none finer is on its way");
        assert_eq!(shown(Field::Precipitation, 6), ("13 km".to_owned(), false));
        assert_eq!(shown(Field::Precipitation, 60), ("25 km".to_owned(), false));
        assert!(about_model(MODELS[model("gfs")]).contains("The whole world, 13 to 25 km, up to 16 days"));
        assert!(about_model(MODELS[model("ifs")]).contains("The whole world, 10 km, up to 15 days"));
    }

    #[test]
    fn a_rate_says_which_hours_it_is_the_average_of() {
        let now: Zoned = NEW_YORK.parse().unwrap();
        let run = Run::new(ms("2026-12-26T12:00:00Z"));
        let mut s = State::new();
        let mut said = |id, hour| {
            let lead = Lead::hours(hour);
            s.show_example_forecast(model(id), run, vec![lead], Vec::new());
            averaged(&s, Side::Left, Source::new(run, lead), &now)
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
        assert_eq!(value_words(Field::Smoke, &read(0.4, None, None), units), "Little or no smoke");
        assert_eq!(value_words(Field::SmokeOverhead, &read(120.0, None, None), units), "120 mg/m\u{b2}");
        assert!(value_words(Field::Wind, &read(10.0, None, Some(315.0)), units).starts_with("NW "));
        assert_eq!(whereabouts(geo::Point::from_lat_lon(-10.0, 100.0)), "10.0\u{b0} S, 100.0\u{b0} E");
        assert!(whereabouts(geo::Point::from_lat_lon(27.95, -82.46)).starts_with("Near "));
    }

    #[test]
    fn what_is_higher_up_says_what_it_is_for_and_which_way_the_wind_blows() {
        let units = Units::default();
        let read = |value, bearing| Reading { value, kind: None, bearing };
        assert_eq!(value_words(Field::JetStream, &read(60.0, Some(270.0)), units), format!("W {}", units.wind(60.0)));
        assert_eq!(value_words(Field::TemperatureAloft, &read(-10.0, Some(315.0)), units), "14\u{b0}", "the wind isn't this many degrees");
        assert_eq!(value_words(Field::Spin, &read(-2.0, None), units), "Little or no spin");
        assert_eq!(value_words(Field::Spin, &read(24.3, None), units), "24 \u{d7} 10\u{207b}\u{2075}/s");
        assert_eq!(value_words(Field::Moisture, &read(25.4, None), units), "1.0 in");
        let mut s = State::new();
        for field in [Field::JetStream, Field::Spin, Field::TemperatureAloft, Field::Moisture] {
            scene_run(&mut s, field, model("gfs"), 2);
            // Side by side, the bar says it once and not each half.
            assert!(purpose(field).is_some() && particulars(&s, Side::Left, &Zoned::now()).is_empty(), "{field:?}");
        }
    }

    #[test]
    fn land_higher_than_the_level_is_not_said_to_be_off_the_map() {
        let mut s = State::new();
        let run = Run::new(now_ms() / HOUR_MS * HOUR_MS);
        scene_aloft(&mut s, Field::TemperatureAloft);
        assert!(!map_notes(&s).iter().any(|note| note.contains("higher")));
        let denver = geo::Point::from_lat_lon(39.7, -105.0);
        let mut picture = Picture::example(Field::TemperatureAloft, run, Lead::hours(7));
        let cell = picture.grid.cell(denver).unwrap();
        for row in 0..40 {
            picture.codes[cell + row * 640 - 20 * 640 - 20..][..40].fill(0);
        }
        assert!(is_buried(&picture, denver) && !is_buried(&picture, geo::Point::from_lat_lon(35.0, -90.0)) && !is_buried(&picture, geo::Point::from_lat_lon(60.0, -90.0)));
        s.show_example_forecast(model("gfs"), run, vec![Lead::hours(7)], vec![picture]);
        s.pointer = Some(s.camera.project(denver, s.size));
        assert!(is_underground(&s, Side::Left));
        assert_eq!(map_notes(&s), ["Stripes are where the land is higher than this"]);
    }

    #[test]
    fn smoke_is_never_said_to_be_an_air_quality_reading() {
        let mut s = State::new();
        scene_smoke(&mut s, Field::Smoke);
        let said = |s: &State| smoke_words(s, Side::Left);
        let there = pointed(&s, Side::Left).flatten().unwrap().value;
        assert!(there > 35.5, "{there}");
        assert!(said(&s).starts_with(&format!("EPA calls 24 hours at this level {}", epa_category(there).to_lowercase())) && said(&s).contains("one moment"));
        s.pointer = None;
        assert!(said(&s).contains("24 hours") && said(&s).contains("one moment"));
    }

    #[test]
    fn every_legend_has_marks_in_order_and_inside_it() {
        for units in [Units::default(), scenes::METRIC] {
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

    #[test]
    fn a_legend_in_steps_has_its_marks_where_they_begin() {
        for field in [Field::Radar, Field::Rate] {
            for units in [Units::default(), scenes::METRIC] {
                let ticks = field.ticks(units);
                assert!(ticks.iter().all(|(value, _)| field.steps().iter().any(|step| (step - value).abs() < 1e-3)), "{field:?}: {ticks:?}");
            }
        }
    }

    #[test]
    fn a_field_without_the_quarters_that_others_have_says_so() {
        let now = Zoned::now();
        let mut s = State::new();
        let mut said = |id, field| {
            scene_run(&mut s, field, model(id), 2);
            particulars(&s, Side::Left, &now).join(". ")
        };
        assert_eq!(said("hrrr", Field::Wind), "");
        assert_eq!(said("hrrr", Field::Pressure), "Hourly only");
        assert!(said("hrrr", Field::Smoke).ends_with("Hourly only") && said("rrfs", Field::Smoke).ends_with("Hourly only"));
        assert_eq!(said("rrfs", Field::Pressure), "");
        assert_eq!(said("rrfs", Field::Helicity), "Hourly only. The strongest in the hour before");
        assert!(!said("gfs", Field::Temperature).contains("Hourly"), "nothing of the GFS's comes more often");
        assert!(about_model(MODELS[model("hrrr")]).ends_with("up to 48 hours ahead, every 15 minutes for the first 18 hours"));
    }
}
