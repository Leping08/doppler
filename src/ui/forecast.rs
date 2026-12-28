//! A forecast's own bar, in place of the radar's: which model and field, the time on show, the timeline ahead, the
//! colours, and the value at the pointer. Violet says that none of it has happened.
//!
//! With two models side by side, each half has a header that says whose it is, from which run, and in how much detail. The
//! bar has what they share.

mod examples;
mod legend;
pub mod marks;
mod notes;
mod over_map;
mod readout;
mod runs;
mod timeline;
mod together;

pub use examples::{
    scene, scene_aloft, scene_beside, scene_beside_average, scene_beside_ended, scene_late, scene_live, scene_live_beside, scene_loading, scene_many,
    scene_offline, scene_smoke, scene_warned, scene_world,
};
pub use over_map::{credit_card, credits, header, map_notes, name, shade};
pub use readout::{pointed, value_words, whereabouts};
pub use runs::{
    ONE_LINE_H, header as run_header, header_h as run_header_h, is_listing as is_listing_runs, is_shaded, part as runs_part, scene_list, scene_live_run,
    scene_missing, scene_older, scene_older_of, scene_playing, scene_total,
};
pub use timeline::midnights;

use examples::{model, scene_run};
use legend::{band, snow_band};
use notes::particulars;
use over_map::missing;
use readout::{is_buried, says};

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
    let bottom =
        row().w_full().h(34.0).gap(12.0).items_center().child(menus::shows(s)).child(legend::legend(s)).child(notes::notes(s, &now)).child(readout::readout(s));
    col()
        .key("dock")
        .role("group")
        .label("Forecast")
        .w(DOCK_W)
        .h(H)
        .px(DOCK_PAD)
        .pt(6.0)
        .gap(4.0)
        .child(strip(s, &now))
        .child(timeline::timeline(s, &now))
        .child(bottom)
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
    if s.is_online() { "Can\u{2019}t connect. Trying again." } else { "Offline" }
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
    let words = if let Some(why) = notes::instead(s).filter(|_| s.forecast.is_split()) { format!("{words} \u{b7} {why}") } else { words };
    let color = |bad: bool| if bad { t.amber() } else { t.ink() };
    let run = runs::in_strip(s, now.timestamp().as_millisecond()).map(|(words, bad)| text(words).key("strip-run").role("status").font(HEAD).color(color(bad)));
    let time = menus::opener(s, "time", format!("{words}. How fast the forecast plays"), Open::Pace, text(words).font(HEAD).color(color(bad)).truncate())
        .shrink()
        .min_w(0.0);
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

/// Where a model covers and how far ahead it goes, for the list of them. In a split map, one that has nothing in common with the
/// other half's can't be chosen.
pub fn model_in_short(s: &State, i: usize) -> String {
    let model = MODELS[i];
    if !s.forecast.can_choose(i) {
        return format!("Nothing in common with {}", model_in(s, s.forecast.focus().across()).name());
    }
    let short = format!("{}, {}", model.covers(), reach_of(model));
    // A finger can't point at it to ask for the rest.
    if phone::is_on() { format!("{}. {short} ahead, {}", model.full_name(), cells_of(model)) } else { short }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::forecast::ensemble::{Chance, Spread};

    pub const NEW_YORK: &str = "2026-12-26T09:20[America/New_York]";

    pub fn ms(time: &str) -> i64 {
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
        assert_eq!(
            said,
            ["now", "20 min ahead", "1 hour ahead", "1 hour ahead", "2 hours ahead", "7 hours ahead", "71 hours ahead", "3 days ahead", "15 days ahead"]
        );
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
    pub fn each_of_many(mut see: impl FnMut(&State, &'static dyn Model, Field)) {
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
}
