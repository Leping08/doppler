//! The sheets of places: where to go, and the saved places with what to know about their alerts.

use super::super::parts::{HERE, ONWARD};
use super::*;
use crate::places::{Editing, Status, tidy};

/// What someone setting up alerts has to know, since nothing watches for them once this is closed.
pub const ONLY_WHILE_OPEN: &str =
    "Doppler checks for warnings only while it\u{2019}s open on your screen. Once you close it or lock your phone, it can\u{2019}t alert you.";
pub const KEEP_THE_PHONES_OWN: &str =
    "Keep your phone\u{2019}s own emergency alerts turned on. They\u{2019}re in your phone\u{2019}s Settings, usually under Safety and emergency.";

/// Where the user is, the whole country, their places and the radars.
pub fn go_to(s: &State) -> El {
    let t = s.theme;
    let go = |command: Command, name: &'static str| line(t, command.name(), name, None, s.can(command)).on_press(close_and_run(command));
    let country = match (s.national, s.forecast.on || !s.layers.radar) {
        (true, true) => "Zoom back in",
        (true, false) => "Back to one radar",
        (false, _) => "The whole country",
    };
    let here = go(Command::Locate, if s.location.asking { "Finding your location" } else { "My location" }).child(icon(HERE, t.accent()));
    let here = row().w_full().items_center().child(beside(here)).child(week_button(t, |s, _| s.show_week_here()));
    let spot = line(t, "week-spot", "Next 7 days at another spot\u{2026}", None, true).child(icon(ONWARD, t.soft())).on_press(|s: &mut State| s.pick_week());
    let edit = if s.places.is_empty() { "Save a place\u{2026}" } else { "Edit places and alerts\u{2026}" };
    let edit = line(t, "edit-places", edit, None, true).child(icon(ONWARD, t.soft())).on_press(|s: &mut State| s.open = Some(Open::Places));
    let find = line(t, "find-radar", "Find a radar\u{2026}", Some("By city or its letters".into()), true);
    let find = find.on_press(|s: &mut State, tx: &mut Tx| s.open_picker(tx));
    let saved = s.places.iter().enumerate().map(|(i, place)| go_to_place(s, i, place));
    col()
        .w_full()
        .gap(6.0)
        .child(group(t).child(here).child(go(Command::National, country)))
        .child(title(t, "Your places"))
        .child(group(t).children(saved).child(spot).child(edit))
        .child(title(t, "Radars"))
        .child(group(t).child(find).child(go(Command::NextRadar, "See this spot from another radar")))
}

fn go_to_place(s: &State, index: usize, place: &Place) -> El {
    let t = s.theme;
    let status = dot(10.0, places::color(t, &s.status(place)));
    let go = line(t, format!("go-{index}"), place.name.clone(), None, true).child(status).on_press(move |s: &mut State| {
        close(s);
        s.visit(index);
    });
    let week = week_button(t, move |s, tx| week::show_place(s, tx, index));
    row().key(format!("go-row-{index}")).w_full().items_center().child(beside(go)).child(week)
}

/// Leaves room in its row for what's beside a line.
fn beside(line: El) -> El {
    line.grow(1.0).shrink().min_w(0.0)
}

/// Opens the next seven days at the place it's beside.
fn week_button(t: Theme, press: impl Fn(&mut State, &mut Tx) + 'static) -> El {
    let words = text("7 days").font(bar_font(13.5, 600.0)).color(t.ink());
    el().px(6.0).child(
        touch("week", "Next 7 days")
            .px(12.0)
            .gap(6.0)
            .radius(12.0)
            .fill(t.tint(0.08))
            .press(t.tint(0.1))
            .on_press(move |s: &mut State, tx: &mut Tx| press(s, tx))
            .child(week::sign(t, 24.0))
            .child(words),
    )
}

/// That alerts stop when this closes. It comes before the places, where someone who is setting them up can't miss it.
fn only_while_open(t: Theme) -> El {
    let words = |words: &'static str, weight: f32| text(words).font(font(15.0, weight)).color(t.ink()).wrap().w_full();
    col()
        .key("only-while-open")
        .role("note")
        .w_full()
        .px(14.0)
        .py(12.0)
        .gap(6.0)
        .radius(14.0)
        .fill(t.amber().alpha(0.14))
        .border(1.5, t.amber())
        .child(words(ONLY_WHILE_OPEN, 620.0))
        .child(words(KEEP_THE_PHONES_OWN, 480.0))
}

/// The saved places and how each stands, after what someone setting up alerts has to know.
pub fn places(s: &State) -> El {
    let t = s.theme;
    let naming = matches!(s.editing, Some(Editing::Naming { .. } | Editing::Renaming { .. }));
    let notes = places::notes(s).into_iter().map(|(note, color)| text(note).font(font(14.5, 480.0)).color(color).wrap().w_full().px(6.0));
    let saved = (!s.places.is_empty()).then(|| group(t).children(s.places.iter().enumerate().map(|(i, place)| place_row(s, i, place))));
    let add = |key: &'static str, name: &'static str| {
        touch(key, name).grow(1.0).px(12.0).radius(13.0).fill(t.tint(0.09)).press(t.tint(0.1)).child(text(name).font(font(15.0, 580.0)).color(t.ink()))
    };
    let from_map = add("pick-place", if s.is_picking() { "Cancel" } else { "Add from the map" }).on_press(State::pick_place);
    let from_here = s.location.at.map(|here| add("add-here", "Add my location").on_press(move |s: &mut State| s.name_place(here)));
    col()
        .w_full()
        .gap(8.0)
        // Large words would leave the name below the fold.
        .children(naming.then(|| name_field(s)))
        .child(only_while_open(t))
        .children(notes)
        .children(saved)
        .child(row().w_full().gap(8.0).flex_wrap().child(from_map).children(from_here))
}

fn place_row(s: &State, index: usize, place: &Place) -> El {
    let (t, status) = (s.theme, s.status(place));
    let tool = |key: &'static str, name: &'static str, press: fn(&mut State, usize)| {
        touch(key, format!("{name} {}", place.name))
            .px(8.0)
            .radius(11.0)
            .press(t.tint(0.1))
            .on_press(move |s: &mut State| press(s, index))
            .child(text(name).font(font(14.5, 560.0)).color(t.accent()))
    };
    let go = line(t, format!("saved-{index}"), place.name.clone(), Some(status_words(&status)), true).pr(4.0).on_press(move |s: &mut State| s.visit(index));
    row()
        .key(format!("place-row-{index}"))
        .w_full()
        .items_center()
        .pr(6.0)
        .child(el().pl(14.0).child(dot(10.0, places::color(t, &status))))
        .child(beside(go))
        .child(tool("rename", "Rename", State::rename_place))
        .child(tool("remove", "Remove", State::remove_place))
}

fn status_words(status: &Status) -> String {
    match status {
        Status::Clear => "No warnings".to_owned(),
        Status::Warned(w, 0) => w.title(),
        Status::Warned(w, more) => format!("{} and {more} more", w.title()),
        Status::Outside => "Not covered by the Weather Service".to_owned(),
        Status::Incomplete => "Some warnings are missing".to_owned(),
        Status::Unchecked => "Can\u{2019}t check every warning yet".to_owned(),
        Status::Unknown => "Checking for warnings".to_owned(),
    }
}

/// What to call a place.
fn name_field(s: &State) -> El {
    let t = s.theme;
    let Some(name) = s.editing.as_ref().and_then(Editing::name) else { return el() };
    let field = places::name_input(t, name, font(17.0, 480.0)).px(14.0).py(13.0).radius(13.0).fill(t.tint(0.07));
    let blank = tidy(&name.text).is_none();
    let save = touch("save-place", "Save")
        .px(18.0)
        .radius(13.0)
        .fill(t.tint(0.12))
        .press(t.tint(0.1))
        .disabled(blank)
        .opacity(if blank { 0.5 } else { 1.0 })
        .on_press(State::finish_editing);
    row().key("naming").w_full().gap(8.0).items_center().child(field).child(save.child(text("Save").font(font(15.0, 620.0)).color(t.ink())))
}
