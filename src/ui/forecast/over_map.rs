//! What a forecast says over the map: whose each half is, why one is empty, what the stripes mean, and the models' credits.

use super::*;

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
pub fn missing(s: &State, side: Side, now: &Zoned) -> Option<(String, bool)> {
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
    about_warnings(s, &when(ms, &Zoned::now())).into_iter().chain(about_stripes(s)).collect()
}

/// That those outlined are of now, or from when they were last heard of, and not of the time on show.
fn about_warnings(s: &State, then: &str) -> Option<String> {
    let outlined: Vec<&Warning> = s.warnings.list.iter().filter(|w| s.is_on_map(w) && is_in_sight(s, w)).collect();
    if outlined.is_empty() {
        return None;
    }
    let old = outlined.iter().filter(|w| !s.warnings.is_live(w.kind)).filter_map(|w| s.warnings.heard(w.kind.source()).at_ms).min();
    Some(match old {
        None => format!("Outlined warnings are as of now, not {then}"),
        Some(checked) => format!("Outlined warnings are from {}, not {then}", clock(checked)),
    })
}

/// What the stripes in view mean, if there are any.
fn about_stripes(s: &State) -> Option<String> {
    let pictures = || s.forecast.sides().iter().filter_map(|side| Some((*side, s.forecast_picture(*side)?)));
    let outside: Vec<String> =
        pictures().filter(|(_, picture)| reaches_past(s, picture)).map(|(side, _)| format!("{}\u{2019}s", model_in(s, side).name())).collect();
    let mut stripes = Vec::new();
    if !outside.is_empty() {
        stripes.push(format!("outside {} area{}", outside.join(" and "), if outside.len() > 1 { "s" } else { "" }));
    }
    if pictures().any(|(_, picture)| shows_buried(s, picture)) {
        stripes.push("where the land is higher than this".to_owned());
    }
    (!stripes.is_empty()).then(|| format!("Stripes are {}", stripes.join(", or ")))
}

/// Whether there's a stretch in view where the field's level is under the ground.
fn shows_buried(s: &State, picture: &Picture) -> bool {
    const ACROSS: usize = 24;
    const DOWN: usize = 16;
    let place =
        |i: usize| s.camera.unproject([(i % ACROSS) as f32 / (ACROSS - 1) as f32 * s.size[0], (i / ACROSS) as f32 / (DOWN - 1) as f32 * s.size[1]], s.size);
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
        words = words
            .children(models.into_iter().map(|name| text(name).font(TITLE).color(t.ink())))
            .child(text(credit.full).font(BODY).color(t.prose()).wrap().w_full());
    }
    let words = words.child(row().w_full().justify_end().child(close));
    let card = solid(glass(t, words)).key("credit-card");
    let place = col().key("credit-place").absolute(0.0, 0.0).w_full().h((s.window[1] - dock_h(s) - 2.0 * MARGIN).max(0.0)).justify_end().items_center();
    Some(place.frame_motion(Anim::INSTANT).child(card))
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
