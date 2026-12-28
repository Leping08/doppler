//! What sets many forecasts together apart on screen from a single one. An average looks like any other map, so whatever shows
//! one says so, and of how many it is.

use super::*;
use crate::forecast::ensemble::{Chance, View};

/// How many forecasts a half's picture is from. That's in its file, since some stop sooner than others. `None` for a single forecast.
fn members(s: &State, side: Side) -> Option<u8> {
    model_in(s, side).members()?;
    s.forecast_picture(side).and_then(|picture| picture.members)
}

/// "14 forecasts", or before there's a picture that says, "many forecasts". `None` for a single one.
fn how_many(s: &State, side: Side) -> Option<String> {
    model_in(s, side).members()?;
    Some(members(s, side).map_or_else(|| "many forecasts".to_owned(), |of| format!("{of} forecasts")))
}

/// What a half shows of its forecasts, such as "Average of 14 forecasts". `None` for a single one.
pub fn what(s: &State, side: Side) -> Option<String> {
    let many = how_many(s, side)?;
    Some(match s.forecast.field().view() {
        View::Average => format!("Average of {many}"),
        View::Disagreement => format!("How far {many} disagree"),
        View::Chance => format!("Chance from {many}"),
    })
}

/// A half's forecast by name: "HRRR forecast", "REFS average".
pub fn title(s: &State, side: Side) -> String {
    let model = model_in(s, side);
    let word = match (model.members(), s.forecast.field().view()) {
        (None, _) => "forecast",
        (_, View::Average) => "average",
        (_, View::Disagreement) => "disagreement",
        (_, View::Chance) => "chance",
    };
    format!("{} {word}", model.name())
}

/// Both at once, where an older run has to be named beside it: "REFS average of 14". `None` for a single forecast.
pub fn counted(s: &State, side: Side) -> Option<String> {
    let model = model_in(s, side);
    model.members()?;
    let (what, word) = match s.forecast.field().view() {
        View::Average => ("average", "of"),
        // Shorter than disagreement, as the value at the pointer has it.
        View::Disagreement => ("spread", "of"),
        View::Chance => ("chance", "from"),
    };
    let of = members(s, side).map_or_else(String::new, |of| format!(" {word} {of}"));
    Some(format!("{} {what}{of}", model.name()))
}

/// What the numbers mean, for the bar. With something else to say there too, it's shorter.
pub fn meaning(s: &State, now: &Zoned, alone: bool) -> Option<String> {
    let many = how_many(s, Side::Left)?;
    Some(match s.forecast.field() {
        Field::Spread(spread) => {
            let near = pointed(s, Side::Left).flatten().map(|reading| spread.format(reading.value, s.units).trim_start_matches('\u{b1}').to_owned());
            format!("Mostly within {} of the average", near.as_deref().unwrap_or("this much"))
        }
        Field::Chance(chance) => period(s, chance, now),
        _ if alone => format!("Average of {many} (ensemble mean). It smooths out extremes"),
        // A total's colours leave little room, and its start matters more.
        field if field.is_total() => "Ensemble mean".to_owned(),
        _ => "Ensemble mean: it smooths out the worst weather".to_owned(),
    })
}

/// The same for a half's header, which has said already what it shows and of how many.
pub fn brief(s: &State, side: Side, now: &Zoned) -> Option<String> {
    model_in(s, side).members()?;
    Some(match s.forecast.field() {
        Field::Spread(_) => "Standard deviation".to_owned(),
        Field::Chance(chance) => period(s, chance, now),
        _ => "It smooths out the worst weather".to_owned(),
    })
}

/// When a chance is for.
fn period(s: &State, chance: Chance, now: &Zoned) -> String {
    match (s.forecast_ms().map(|ms| when(ms, now)), chance.hours()) {
        (Some(time), 0) => format!("At {time}"),
        (Some(time), hours) => format!("In the {hours} hours to {time}"),
        (None, 0) => "At one moment".to_owned(),
        (None, hours) => format!("In {hours} hours"),
    }
}

/// What the value at the pointer is, ahead of the place it's for.
pub fn short(s: &State, side: Side) -> Option<String> {
    model_in(s, side).members()?;
    let of = members(s, side).map_or_else(String::new, |of| format!(" of {of}"));
    Some(match s.forecast.field().view() {
        View::Average => format!("Average{of}"),
        View::Disagreement => format!("Spread{of}"),
        View::Chance => "Chance".to_owned(),
    })
}

/// What a model that puts many forecasts together has, for its button.
pub fn about(model: &dyn Model) -> Option<String> {
    let views: Vec<String> = views_of(model).into_iter().map(|view| view.name().to_lowercase()).collect();
    let (last, rest) = views.split_last()?;
    Some(format!("The {} and {last} of up to {} forecasts", rest.join(", "), model.members()?))
}

fn views_of(model: &dyn Model) -> Vec<View> {
    View::ALL.into_iter().filter(|view| model.fields().iter().any(|field| field.view() == *view)).collect()
}
