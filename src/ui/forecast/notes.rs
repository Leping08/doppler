//! The small print of a forecast's bar: what its colours stand for, and what's particular to the field or the model.

use super::*;

/// What the colours stand for, and what's particular to the model. Side by side, the halves say that for themselves.
pub fn notes(s: &State, now: &Zoned) -> El {
    let (t, field, split) = (s.theme, s.forecast.field(), s.forecast.is_split());
    let place = col().key("forecast-notes").grow(1.0).shrink().min_w(0.0).justify_center();
    let (words, more) = if split { (String::new(), String::new()) } else { small_print(s, now) };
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
pub fn purpose(field: Field) -> Option<&'static str> {
    match field {
        Field::JetStream => Some("It steers storms, which form near its fastest parts"),
        Field::Spin => Some("Yellow to purple gives storms their push"),
        Field::TemperatureAloft => Some("Warm and cold air on the move. Dark line is freezing"),
        Field::Moisture => Some("All the vapor in the sky, as a depth of rain"),
        _ => None,
    }
}

/// Why the halves show another field than the one chosen.
pub fn instead(s: &State) -> Option<String> {
    let (model, chosen) = s.forecast.lacks_chosen().filter(|_| s.forecast.field() != s.forecast.chosen())?;
    if chosen.view() != View::Average && MODELS[model].members().is_none() {
        return Some(format!("{} is one forecast, so this is the average", MODELS[model].name()));
    }
    let name = if chosen == Field::Rate { "rain and snow rates".to_owned() } else { chosen.name().to_lowercase() };
    Some(format!("{} has no {name}", MODELS[model].name()))
}

/// When a half's total began or which hours its rate averages, how bad its smoke is, whether it lacks the quarter hours that other fields have, and what
/// sets its model apart.
pub fn particulars(s: &State, side: Side, now: &Zoned) -> Vec<String> {
    let field = s.forecast.field();
    let from = s.forecast.step(now.timestamp().as_millisecond()).and_then(|step| s.forecast.source_in(side, &step));
    let since = from.and_then(|from| match field {
        Field::Rate => Some(averaged(s, side, from, now)),
        Field::Smoke => Some(smoke_words(s, side)),
        Field::SmokeOverhead => Some("The air at the ground can still be clear".to_owned()),
        _ if field.is_total() => {
            let start = at(from.run.at(from.since), now);
            Some(format!("Total since {} {}", start.strftime("%a"), hour_of(&start)))
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::forecast::ensemble::Chance;
    use crate::ui::forecast::tests::{NEW_YORK, each_of_many, ms};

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
