//! Changing a forecast's run: the part of the model's card that chooses, steps to and plays the runs, and what says over the map
//! and in the bar that an older one is on show.

use super::super::icons::{BACK, DOWN, ONWARD, UP};
use super::super::rows::{by, group, note, stepper};
use super::*;
use crate::forecast::feed::Listed;
use crate::forecast::runs::{MOST, Stand, Why};

/// What a run's name over the map takes, with what's under it.
pub const ONE_LINE_H: f32 = 54.0;

/// Whether the runs are listed, in place of the models.
pub fn is_listing(s: &State) -> bool {
    s.forecast.older.listing && !s.forecast.is_split()
}

/// The time on show.
fn moment(s: &State) -> Option<i64> {
    s.forecast.time_on_show(now_ms())
}

// ---- in the model's card

/// The run on show between the steps to others, and once it's pressed, all of them.
pub fn part(s: &State, now: &Zoned) -> El {
    let t = s.theme;
    let part = col().key("run").w_full().gap(4.0);
    if s.forecast.is_split() {
        return part.children(beside(s, now));
    }
    let part =
        part.child(row().w_full().gap(4.0).items_center().child(stepper(s, "run-older", Command::OlderRun, BACK)).child(on_show(s, now)).child(stepper(
            s,
            "run-newer",
            Command::NewerRun,
            ONWARD,
        )));
    if !is_listing(s) {
        return part;
    }
    let line = |(words, bad): (String, bool)| note(t, words).color(if bad { t.amber() } else { t.soft() });
    part.child(list(s, now)).child(play_button(s)).child(line(progress(s, now)).role("status")).child(line(small_print(s, now)))
}

/// In a split map, what each half shows is all there is to know. It keeps to the newest.
fn beside(s: &State, now: &Zoned) -> Vec<El> {
    let t = s.theme;
    let only = note(t, "Show one map to look at older runs");
    let Some((run, old)) = source(s, s.forecast.focus(), now) else { return vec![note(t, "None has been found yet"), only] };
    let (print, bad) = small_print(s, now);
    let color = |bad: bool, usual: Color| if bad { t.amber() } else { usual };
    vec![note(t, run).color(color(old, t.ink())), note(t, print).color(color(bad, t.soft())), only]
}

/// How far apart the run's points are, and whether finer ones or a newer run are still to come.
fn small_print(s: &State, now: &Zoned) -> (String, bool) {
    let side = s.forecast.focus();
    if s.forecast.older_run(now_ms()).is_none() && source(s, side, now).is_some_and(|(_, old)| old) {
        return (OLD_RUN.to_owned(), true);
    }
    let finer = finer_to_come(s, side, now).map_or_else(String::new, |finer| format!(". {finer}"));
    (format!("Its points are {} apart{finer}", detail(s, side, now)), false)
}

/// The run on show and how old it is. A press lists the others.
fn on_show(s: &State, now: &Zoned) -> El {
    let (t, open) = (s.theme, is_listing(s));
    let (run, detail, old) = match run_in(s, Side::Left, now) {
        Some(run) => {
            let age = ago((now.timestamp().as_millisecond() - run.ms) / 1000);
            let (what, old) = match standing(s, now) {
                Standing::Older => ("Older run", true),
                Standing::Newest => ("Newest", false),
                Standing::Filling => ("Newer one loading", false),
            };
            (run_words(run.ms, now), format!("{what}, {age}"), old)
        }
        None => ("No run yet".to_owned(), if s.forecast.link_in(Side::Left) == Link::Offline { trouble(s) } else { "Finding the newest" }.to_owned(), false),
    };
    let words = col()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .child(text(run.clone()).font(rows::font(16.0, 13.0, 560.0)).color(t.ink()))
        .child(text(detail.clone()).font(rows::font(13.5, 11.5, 450.0)).color(if old { t.amber() } else { t.soft() }));
    let spoken = format!("{run}. {detail}. {} the runs", if open { "Close the list of" } else { "List" });
    let button = rows::button(t, "run-on-show", spoken)
        .help("Choose an older run of this model")
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .min_h(by(58.0, 42.0))
        .px(by(14.0, 11.0))
        .radius(by(14.0, 9.0));
    button.fill(t.tint(if open { 0.1 } else { 0.05 })).child(words).child(rows::icon(if open { UP } else { DOWN }, t.soft())).on_press(|s: &mut State| {
        s.forecast.older.listing = !s.forecast.older.listing;
        s.steer_forecast();
    })
}

enum Standing {
    Older,
    Newest,
    /// An earlier run's picture is up until the newest one's is here.
    Filling,
}

fn standing(s: &State, now: &Zoned) -> Standing {
    let now_ms = now.timestamp().as_millisecond();
    let step = s.forecast.step(now_ms);
    let is_filling =
        step.is_some_and(|step| step.source(Side::Left).zip(s.forecast.run_in(Side::Left, &step)).is_some_and(|(from, run)| from.run.ms != run.ms));
    match s.forecast.older_run(now_ms) {
        Some(_) => Standing::Older,
        None if is_filling => Standing::Filling,
        None => Standing::Newest,
    }
}

fn play_button(s: &State) -> El {
    let (t, ready, playing) = (s.theme, s.can(Command::PlayRuns), s.forecast.plays_runs());
    let color = if ready { t.ink() } else { t.soft().alpha(0.5) };
    let icon = if playing {
        Shape::new().rounded_rect([1.5, 1.0, 3.0, 9.0], 0.8, color).rounded_rect([6.5, 1.0, 3.0, 9.0], 0.8, color)
    } else {
        Shape::new().fill(vec![[2.0, 0.8], [10.0, 5.5], [2.0, 10.2]], color)
    };
    let name = if playing { "Pause the runs" } else { "Play the runs" };
    let button = rows::button(t, "run-play", name)
        .help("How the forecast for this time changed from run to run")
        .disabled(!ready)
        .w_full()
        .gap(7.0)
        .radius(by(14.0, 8.0));
    button
        .fill(t.tint(if ready { 0.09 } else { 0.04 }))
        .on_press(|s: &mut State, tx: &mut Tx| s.run(Command::PlayRuns, tx))
        .child(canvas(icon).size(11.0, 11.0))
        .child(text(name).font(rows::font(16.0, 12.5, 560.0)).color(color))
}

/// What playing the runs does, how far it has come, or what it's waiting for.
fn progress(s: &State, now: &Zoned) -> (String, bool) {
    let Some(at) = moment(s) else { return ("There\u{2019}s no time to show yet".to_owned(), false) };
    if let Some(waiting) = waiting(s) {
        return waiting;
    }
    match position(s) {
        Some(place) => (place, false),
        None => (format!("Each run for {}, oldest first", when(at, now)), false),
    }
}

/// Why a step or playing hasn't begun, if it hasn't.
fn waiting(s: &State) -> Option<(String, bool)> {
    let older = &s.forecast.older;
    if !older.is_waiting() {
        return None;
    }
    Some(match s.forecast.link_in(Side::Left) {
        Link::Offline => (format!("Can\u{2019}t look for older runs. {}", trouble(s)), true),
        _ if older.is_looking() => ("Finding older runs".to_owned(), false),
        _ => ("Loading the oldest run".to_owned(), false),
    })
}

/// "Same time, run 3 of 8", while it's runs that go by.
fn position(s: &State) -> Option<String> {
    let (place, count) = s.forecast.run_position(now_ms()).filter(|_| s.forecast.goes_by_runs())?;
    Some(format!("Same time, run {place} of {count}"))
}

/// The runs that should have the time on show, newest first, with why one can't be shown.
fn list(s: &State, now: &Zoned) -> El {
    let t = s.theme;
    let mut rows = group(t).key("run-list").role("radiogroup").label("Which run to show");
    let Some(at) = moment(s) else { return rows.child(text("There\u{2019}s no time to show yet").font(SMALL).color(t.soft())) };
    let stands = s.forecast.stands(at, now_ms());
    let newest = s.forecast.newest_at(at).map(|newest| newest.run.ms);
    let on_show = s.forecast.run_on_show(at);
    for stand in stands {
        rows = rows.child(run_row(s, &stand, Some(stand.ms) == newest, Some(stand.ms) == on_show, at, now));
    }
    rows
}

fn run_row(s: &State, stand: &Stand, is_newest: bool, on: bool, at: i64, now: &Zoned) -> El {
    let (t, ms) = (s.theme, stand.ms);
    let (run, age) = (run_words(ms, now), ago((now.timestamp().as_millisecond() - ms) / 1000));
    let (name, detail) = if is_newest { ("Newest".to_owned(), format!("{run}, {age}")) } else { (run.clone(), age) };
    let (detail, help, ready) = match stand.has {
        Some(Ok(_)) => (detail, format!("Show this run\u{2019}s forecast for {}", when(at, now)), true),
        Some(Err(why)) => (short_reason(why).to_owned(), reason(why, ms, at, now), false),
        None if s.forecast.link_in(Side::Left) == Link::Offline => ("Can\u{2019}t connect".to_owned(), trouble(s).to_owned(), false),
        None => ("Looking".to_owned(), format!("Finding out whether it has {}", when(at, now)), false),
    };
    let (ink, soft) = if on {
        (t.ink(), t.prose())
    } else if ready {
        (t.ink(), t.soft())
    } else {
        (t.soft().alpha(0.7), t.soft().alpha(0.7))
    };
    rows::button(t, format!("run-{ms}"), format!("{name}, {detail}"))
        .role("radio")
        .help(help)
        .checked(on)
        .disabled(!ready)
        .w_full()
        .px(by(14.0, 11.0))
        .fill(if on { t.forecast_wash() } else { t.tint(0.0) })
        .on_press(move |s: &mut State| if is_newest { s.show_newest_run() } else { s.choose_run(ms) })
        .child(text(name).font(rows::font(16.0, 12.5, 550.0)).color(ink))
        .child(spacer())
        .child(text(detail).font(rows::font(13.5, 11.5, 450.0)).color(soft))
}

fn short_reason(why: Why) -> &'static str {
    match why {
        Why::Gone => "No longer there",
        Why::Lacks => "Lacks this time",
        Why::Damaged => "Can\u{2019}t be read",
        Why::NoTotalFrom(_) => "No matching total",
        Why::OtherHours => "Averages other hours",
        Why::Over => "Over",
    }
}

/// Why a run has nothing to show for a time, in full.
fn reason(why: Why, run: i64, at: i64, now: &Zoned) -> String {
    let (run, time) = (run_words(run, now), when(at, now));
    match why {
        Why::Gone => format!("The {run} is no longer on the server"),
        Why::Lacks => format!("The {run} has no forecast for {time}"),
        Why::Damaged => format!("The {run}\u{2019}s file for {time} can\u{2019}t be read"),
        Why::NoTotalFrom(start) => format!("The {run} has no total from {}, when the newest one\u{2019}s begins", when(start, now)),
        Why::OtherHours => format!("The {run} averages its rate over other hours than the newest"),
        Why::Over => format!("The {run} has no hours left"),
    }
}

// ---- in the bar

/// What the strip says of the runs beside the time: which of them this is, or that it's an older one.
pub fn in_strip(s: &State, now_ms: i64) -> Option<(String, bool)> {
    match waiting(s) {
        // That it's an older run is only left out for worse news, which the map's header doesn't have.
        Some((words, true)) => Some((words, true)),
        waiting => s.forecast.older_run(now_ms).map(|_| ("Older run".to_owned(), true)).or(waiting),
    }
}

/// Instead of how far ahead the time is, while the runs for it go by.
pub fn instead_of_ahead(s: &State) -> Option<String> {
    position(s)
}

pub fn back_button(s: &State) -> Option<El> {
    let t = s.theme;
    s.forecast.chosen_run()?;
    let button = row()
        .key("run-newest")
        .role("button")
        .label("Back to the newest run")
        .help("Show each hour from the newest run that has it")
        .h(22.0)
        .px(9.0)
        .items_center()
        .radius(6.5)
        .fill(t.news(false))
        .hover(t.tint(0.05))
        .focusable(true)
        .on_press(State::show_newest_run)
        .child(text("Back to newest").font(CLOCK).color(t.ink()));
    Some(button)
}

// ---- over the map

/// How tall the header is, with the gap under it, for what else goes there.
pub fn header_h(s: &State) -> f32 {
    match header_words(s, &Zoned::now()) {
        Some((_, _, Some(_))) => 72.0,
        Some(_) => ONE_LINE_H,
        None => 0.0,
    }
}

/// What's on show, whether that's an older run, and why there's nothing if there isn't.
fn header_words(s: &State, now: &Zoned) -> Option<(String, bool, Option<String>)> {
    if !s.forecast.on {
        return None;
    }
    let (chosen, now_ms) = (s.forecast.chosen_run()?, now.timestamp().as_millisecond());
    let missing = missing(s, Side::Left, now).filter(|(_, bad)| *bad).map(|(words, _)| words);
    let whose = together::counted(s, Side::Left).map_or_else(|| s.forecast.model().name().to_owned(), |what| what + ",");
    let run = format!("{whose} {}, {}", run_words(chosen, now), ago((now_ms - chosen) / 1000));
    Some((run, s.forecast.older_run(now_ms).is_some(), missing))
}

#[cfg(test)]
pub fn header_text(s: &State) -> String {
    header_words(s, &Zoned::now()).map(|words| words.0).unwrap_or_default()
}

/// Says over the map that it's not the newest forecast. While the runs play it stays for the newest too, and says so.
pub fn header(s: &State) -> Option<El> {
    let (t, now) = (s.theme, Zoned::now());
    let (run, old, missing) = header_words(s, &now)?;
    let title = if old { "Older run" } else { "Newest run" };
    let words = col()
        .key("run-header")
        .role("status")
        .px(14.0)
        .py(6.0)
        .gap(1.0)
        .items_center()
        .child(text(title).font(TITLE).color(if old { t.amber() } else { t.ink() }))
        .child(text(run).font(SMALL).color(t.ink()))
        .children(missing.map(|why| text(why).font(SMALL).color(t.amber())));
    // Between whatever is open at either side.
    let [left, right] = super::sounding::between(s);
    Some(row().key("run-header-place").absolute(left, clear_top(s)).w(right - left).justify_center().inert().frame_motion(Anim::INSTANT).child(glass(t, words)))
}

/// Dims the whole map when the run chosen has nothing for it.
pub fn is_shaded(s: &State) -> bool {
    s.forecast.on && !s.forecast.is_split() && matches!(s.forecast.status_in(Side::Left, now_ms()), Status::Cannot(_))
}

/// Why the run chosen has nothing for the time on show.
pub fn cannot(s: &State, why: Why, now: &Zoned) -> String {
    reason(why, s.forecast.chosen_run().unwrap_or_default(), moment(s).unwrap_or_default(), now)
}

// ---- states for headless snapshots

/// The HRRR's last runs, an hour apart, each with its storm in another place.
fn stage(s: &mut State, field: Field) -> i64 {
    scene_run(s, field, model("hrrr"), 2);
    let newest = s.forecast.newest(Side::Left).expect("the scene has one");
    let runs = (0..MOST as i64).map(|back| Run::new(newest.ms - back * HOUR_MS)).map(|run| Listed { run, leads: MODELS[s.forecast.model].leads(run) });
    s.show_example_runs(runs.collect());
    s.size = [1280.0, 820.0];
    newest.ms
}

/// The list open, with one that the servers no longer have.
pub fn scene_list(s: &mut State) {
    let newest = stage(s, Field::Radar);
    s.show_example_runs_gone(newest - 6 * HOUR_MS);
    (s.open, s.forecast.older.listing) = (Some(Open::Models), true);
}

pub fn scene_older(s: &mut State) {
    let newest = stage(s, Field::Radar);
    s.choose_run(newest - 3 * HOUR_MS);
    s.open = Some(Open::Models);
}

/// The run before the newest of a model that starts every 12 hours or more often.
pub fn scene_older_of(s: &mut State, id: &str, field: Field) {
    scene_run(s, field, model(id), 6);
    let newest = s.forecast.newest(Side::Left).expect("the scene has one");
    let runs = [0, 12].map(|back| Run::new(newest.ms - back * HOUR_MS)).map(|run| Listed { run, leads: MODELS[s.forecast.model].leads(run) });
    s.show_example_runs(runs.to_vec());
    s.choose_run(newest.ms - 12 * HOUR_MS);
    s.open = Some(Open::Models);
}

pub fn scene_playing(s: &mut State) {
    stage(s, Field::Radar);
    s.step_run(-6);
    // It stays on this one for the picture.
    s.forecast.next_frame = Some(f64::MAX);
    s.open = Some(Open::Models);
}

pub fn scene_missing(s: &mut State) {
    let newest = stage(s, Field::Radar);
    s.choose_run(newest - 4 * HOUR_MS);
    s.show_example_runs_gone(newest - 4 * HOUR_MS);
}

/// A run without the total that the others' would have to be set beside.
pub fn scene_total(s: &mut State) {
    let newest = stage(s, Field::Precipitation);
    let run = Run::new(newest - 2 * HOUR_MS);
    s.choose_run(run.ms);
    let leads = MODELS[s.forecast.model].leads(run).into_iter().filter(|lead| *lead != Lead::hours(2)).collect();
    s.show_example_runs(vec![Listed { run, leads }]);
}

/// The feed's own: an older run of the Euro.
pub fn scene_live_run(s: &mut State) {
    scene_live(s, "ifs", Field::Precipitation, 30);
    s.step_run(-2);
    s.open = Some(Open::Models);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn staged(set: fn(&mut State)) -> (State, Zoned) {
        let mut s = State::new();
        set(&mut s);
        (s, Zoned::now())
    }

    #[test]
    fn an_older_run_is_named_in_the_bar_over_the_map_and_in_the_card() {
        let (mut s, now) = staged(scene_older);
        let run = s.forecast.chosen_run().unwrap();
        let (over_map, old, missing) = header_words(&s, &now).unwrap();
        assert!(old && missing.is_none() && over_map.contains(&run_words(run, &now)) && over_map.ends_with("ago"), "{over_map}");
        assert_eq!(in_strip(&s, now_ms()), Some(("Older run".to_owned(), true)));
        assert!(matches!(standing(&s, &now), Standing::Older) && back_button(&s).is_some());
        s.show_newest_run();
        assert!(header_words(&s, &now).is_none() && in_strip(&s, now_ms()).is_none() && back_button(&s).is_none(), "nothing is said of the newest");
        assert!(matches!(standing(&s, &now), Standing::Newest) && position(&s).is_none());
    }

    #[test]
    fn playing_says_which_run_it_is_at_the_same_time() {
        let (mut s, now) = staged(scene_playing);
        let time = when(moment(&s).unwrap(), &now);
        assert_eq!(headline(&s, &now).0, format!("HRRR forecast \u{b7} {time} \u{b7} Same time, run 4 of {MOST}"));
        s.step_run(MOST as i32);
        assert!(headline(&s, &now).0.ends_with("ahead"), "back on the newest it's as it was");
        assert!(progress(&s, &now).0.ends_with("oldest first"));
    }

    #[test]
    fn a_run_with_nothing_for_the_time_says_why_and_never_looks_dry() {
        let (s, now) = staged(scene_missing);
        assert!(missing(&s, Side::Left, &now).unwrap().0.ends_with("run is no longer on the server") && is_shaded(&s));
        assert!(headline(&s, &now).0.ends_with("Nothing from this run") && s.forecast_picture(Side::Left).is_none());
        let (s, now) = staged(scene_total);
        let (words, bad) = missing(&s, Side::Left, &now).unwrap();
        assert!(bad && words.contains("has no total from") && is_shaded(&s), "{words}");
        let every = [Why::Gone, Why::Lacks, Why::Damaged, Why::NoTotalFrom(0), Why::OtherHours, Why::Over];
        let mut said: Vec<String> = every.iter().flat_map(|why| [reason(*why, 0, HOUR_MS, &now), short_reason(*why).to_owned()]).collect();
        said.sort();
        said.dedup();
        assert_eq!(said.len(), 2 * every.len(), "no two are alike");
    }

    #[test]
    fn a_lost_connection_never_reads_as_no_older_runs() {
        let (mut s, now) = staged(|s| {
            // Only the newest run has been heard of.
            let run = Run::new((now_ms() / HOUR_MS).div_euclid(6) * 6 * HOUR_MS);
            s.show_example_forecast(model("gfs"), run, MODELS[model("gfs")].leads(run), Vec::new());
            s.show_forecast_at(run.at(Lead::hours(24)));
        });
        s.step_run(-1);
        assert!(s.forecast.older.is_waiting() && s.forecast.chosen_run().is_none());
        assert_eq!(progress(&s, &now), ("Finding older runs".to_owned(), false));
        s.forecast.links.fill(Link::Offline);
        let (words, bad) = progress(&s, &now);
        assert!(bad && words.starts_with("Can\u{2019}t look for older runs"), "{words}");
        assert_eq!(in_strip(&s, now_ms()), Some((words, true)));
        assert!(s.notice().is_none());
    }

    #[test]
    fn a_total_says_when_it_begins_whichever_run_it_is_from() {
        let (mut s, now) = staged(|s| _ = stage(s, Field::Precipitation));
        let newest = particulars(&s, Side::Left, &now);
        assert!(newest[0].starts_with("Total since "));
        s.step_run(-3);
        assert_eq!(particulars(&s, Side::Left, &now), newest);
    }
}
