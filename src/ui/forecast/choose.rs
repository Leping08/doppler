//! The two buttons in a forecast's bar and the cards that rise from them: what to show, and which model and run it's from.

use super::*;
use crate::forecast::field::Group;

const FIELDS_W: f32 = 752.0;
const MODELS_W: f32 = 412.0 + runs::W;
pub(super) const PAD: f32 = 8.0;
pub const HEAD_H: f32 = 22.0;
const FIELD_H: f32 = 27.0;
const CELL_H: f32 = 44.0;
pub const CELL_GAP: f32 = 6.0;
const ACROSS: usize = 3;
const HALVES_H: f32 = 34.0;

/// What's on show, which a press changes.
pub fn field_button(s: &State) -> El {
    let (t, field, open) = (s.theme, s.forecast.field(), s.is_open(Open::Fields));
    row()
        .key("field")
        .role("button")
        .label(format!("Showing {}. Choose what to show", field.name()))
        .help(field.about())
        .h(26.0)
        .px(10.0)
        .gap(7.0)
        .items_center()
        .radius(8.0)
        .fill(t.tint(if open { 0.14 } else { 0.08 }))
        .hover(t.tint(0.05))
        .press(t.tint(0.09))
        .focusable(true)
        .on_press(|s: &mut State| s.toggle(Open::Fields))
        .child(text(field.short_name()).font(CLOCK).color(t.ink()))
        .child(chevron_up(t))
}

/// The model and the run on show, for the violet strip. In a split map, those of the half in focus.
pub fn model_button(s: &State, now: &Zoned) -> El {
    let (white, side, open) = (Color::srgb(WHITE), s.forecast.focus(), s.is_open(Open::Models));
    let model = model_in(s, side).name();
    let whose = if s.forecast.is_split() { format!("{} half: ", side.pick("Left", "Right")) } else { String::new() };
    // Side by side, each half says which run it's from.
    let run = run_in(s, side, now).filter(|_| !s.forecast.is_split());
    let (run, old) = match run {
        Some(run) => (format!(" \u{b7} {}", run_words(run.ms, now)), is_overdue(s, side, now)),
        None => (String::new(), false),
    };
    let cut_off = !s.forecast.is_split() && s.forecast.link_in(side) == Link::Offline;
    let words = format!("{whose}{model}{run}{}", if cut_off { " \u{b7} not updating" } else { "" });
    let is_older = s.forecast.older_run(now.timestamp().as_millisecond()).is_some();
    let color = if old || cut_off || is_older { Color::srgb(WARNING) } else { white };
    let arrow = Shape::new().stroke(vec![[1.5, 6.0], [4.5, 3.0], [7.5, 6.0]], 1.4, white);
    row()
        .key("model")
        .role("button")
        .label(format!("{words}. Choose the model and the run"))
        .help(if old || cut_off { OLD_RUN.to_owned() } else { about_run(s, side, now) })
        .h(22.0)
        .px(9.0)
        .gap(7.0)
        .items_center()
        .radius(6.5)
        .fill(white.alpha(if open { 0.28 } else { 0.17 }))
        .hover(white.alpha(0.1))
        .focusable(true)
        .on_press(|s: &mut State| {
            s.forecast.older.listing = false;
            s.toggle(Open::Models);
        })
        .child(text(words).font(CLOCK).color(color))
        .child(canvas(arrow).size(9.0, 9.0))
}

/// The fields on offer, by what they're about.
fn groups(s: &State) -> Vec<(Group, Vec<Field>)> {
    // Seen one way at a time, which the other card chooses.
    let fields: Vec<Field> = s.forecast.fields().into_iter().filter(|field| field.view() == s.forecast.field().view()).collect();
    let of = |group: Group| fields.iter().copied().filter(|field| field.group() == group).collect::<Vec<_>>();
    Group::ALL.into_iter().map(|group| (group, of(group))).filter(|(_, fields)| !fields.is_empty()).collect()
}

/// The open card's height, for what it lifts out of its way.
pub fn height(s: &State) -> Option<f32> {
    let tall = match s.open.filter(|_| s.forecast.on)? {
        Open::Fields => HEAD_H + groups(s).iter().map(|g| g.1.len()).max().unwrap_or(0) as f32 * FIELD_H,
        Open::Models => {
            let rows = MODELS.iter().filter(|model| model.members().is_none()).count().div_ceil(ACROSS) as f32;
            (HEAD_H + rows * (CELL_H + CELL_GAP) + together::GROUP_H + if s.forecast.is_split() { HALVES_H } else { 0.0 }).max(runs::height(s))
        }
        _ => return None,
    };
    Some(tall + 2.0 * PAD)
}

pub fn card(s: &State) -> Option<El> {
    let height = height(s)?;
    Some(match s.open? {
        Open::Fields => above(s, "fields-card", dock_left(s), height, fields(s)),
        _ => above(s, "models-card", dock_left(s) + DOCK_W - MODELS_W, height, models(s)),
    })
}

fn fields(s: &State) -> El {
    let t = s.theme;
    let item = |field: Field| {
        let on = field == s.forecast.field();
        row()
            .key(field.name())
            .role("radio")
            .label(field.name())
            .help(field.about())
            .checked(on)
            .w_full()
            .h(FIELD_H)
            .px(9.0)
            .items_center()
            .radius(7.0)
            .fill(if on { t.forecast() } else { t.tint(0.0) })
            .hover(t.tint(if on { 0.0 } else { 0.06 }))
            .focusable(true)
            .on_press(move |s: &mut State| {
                s.choose_field(field);
                s.close_menu();
            })
            .child(text(field.short_name()).font(CLOCK).color(if on { Color::srgb(WHITE) } else { t.ink() }))
    };
    let column = |(group, fields): (Group, Vec<Field>)| col().grow(1.0).child(head(t, group.name())).children(fields.into_iter().map(item));
    row().role("radiogroup").label("What to show").w(FIELDS_W).padding(PAD).gap(6.0).children(groups(s).into_iter().map(column))
}

pub fn head(t: Theme, name: &'static str) -> El {
    row().h(HEAD_H).px(9.0).items_center().child(text(name).role("heading").font(CONTROL).color(t.soft()))
}

fn models(s: &State) -> El {
    let (t, now) = (s.theme, Zoned::now());
    let mut choices = col().grow(1.0);
    if s.forecast.is_split() {
        let halves = Side::BOTH.into_iter().fold(segments(t, "halves", "Which half to choose for"), |group, side| {
            let name = side.pick("Left half", "Right half");
            group.child(segment(t, name, name, s.forecast.focus() == side).h(22.0).px(12.0).on_press(move |s: &mut State| s.focus_half(side)))
        });
        choices = choices.child(row().h(HALVES_H).child(halves));
    }
    choices = choices.child(head(t, "Model"));
    let cells: Vec<El> = MODELS.iter().enumerate().filter(|(_, model)| model.members().is_none()).map(|(i, model)| model_cell(s, i, *model)).collect();
    let mut cells = cells.into_iter().peekable();
    while cells.peek().is_some() {
        choices = choices.child(row().w_full().pb(CELL_GAP).gap(CELL_GAP).children(cells.by_ref().take(ACROSS)));
    }
    choices = choices.child(together::group(s));
    let line = el().w(1.0).h_full().fill(t.tint(0.09));
    row().w(MODELS_W).padding(PAD).gap(12.0).child(choices).child(line).child(runs::part(s, &now))
}

fn model_cell(s: &State, i: usize, model: &'static dyn Model) -> El {
    let detail = if i == s.forecast.model { Color::srgb(WHITE).alpha(0.85) } else { s.theme.soft() };
    let (cells, reach) = (cells_of(model), reach_of(model));
    pick(s, i, model, format!("{}, {cells}, {reach} ahead", model.name()), true).h(CELL_H).child(text(format!("{cells}, {reach}")).font(TICK).color(detail))
}

/// A model to choose, with its name. In a split map, one that has nothing in common with the other half's is dim.
pub fn pick(s: &State, i: usize, model: &'static dyn Model, label: String, closes: bool) -> El {
    let t = s.theme;
    let (on, can) = (i == s.forecast.model, s.forecast.can_choose(i));
    let across = s.forecast.is_split() && i == s.forecast.model_in(s.forecast.focus().across());
    let help = if can { about_model(model) } else { format!("{} has nothing in common with {}", model.name(), model_in(s, s.forecast.focus().across()).name()) };
    let cell = col()
        .key(model.id())
        .role("radio")
        .label(label)
        .help(help)
        .checked(on)
        .disabled(!can)
        .opacity(if can { 1.0 } else { 0.4 })
        .w(118.0)
        .px(10.0)
        .gap(1.0)
        .justify_center()
        .radius(8.0)
        .fill(if on { t.forecast() } else { t.tint(0.05) })
        .hover(t.tint(if on { 0.0 } else { 0.05 }))
        .focusable(true)
        .on_press(move |s: &mut State| {
            s.choose_model(i);
            if closes {
                s.close_menu();
            }
        })
        .child(text(model.name()).font(STRONG).color(if on { Color::srgb(WHITE) } else { t.ink() }));
    // The one in the half that isn't being chosen for.
    if across { cell.border(1.5, t.forecast()) } else { cell }
}
