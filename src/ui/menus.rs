//! The menus that come down from the top bar: their buttons, their rows, and what's in *Tools*, *Go to* and *Map*. The layers have
//! a file of their own.

use super::*;
use crate::theme::Appearance;

const BUTTONS: [(Open, &str, f32); 4] = [(Open::Layers, "Layers", 98.0), (Open::Tools, "Tools", 68.0), (Open::GoTo, "Go to", 70.0), (Open::Map, "Map", 62.0)];
/// The button for the next seven days, after those.
const WEEK_W: f32 = 88.0;
const TICK_W: f32 = 14.0;
/// White is legible on it, on every map.
pub const BADGE: u32 = 0x1f66e0;

/// In a narrow window the radar's name, or a forecast's longer words on the warnings, leave the menus no room for arrows.
fn is_tight(s: &State) -> bool {
    is_narrow(s) && !s.is_satellite_view()
}

fn button_w(s: &State, width: f32) -> f32 {
    if is_tight(s) { width - 16.0 } else { width }
}

/// The menus' buttons, and the week's where there's room.
pub fn buttons(s: &State) -> El {
    let menus = row().key("menus").children(BUTTONS.map(|(menu, name, width)| menu_button(s, menu, name, width)));
    glass(s.theme, menus.children(has_week(s).then(|| week_opener(s)))).radius(17.0).on_layout(|s: &mut State, [x, ..]| s.menus_at = x)
}

fn menu_button(s: &State, menu: Open, name: &'static str, width: f32) -> El {
    let open = s.is_open(menu) || menu == Open::GoTo && (s.is_open(Open::Places) || s.is_open(Open::Week) && !has_week(s));
    let count = if menu == Open::Layers { layers::how_many_on(s) } else { 0 };
    top_button(s.theme, name, button_w(s, width), open)
        .label(if count > 0 { format!("{name}, {count} on") } else { name.to_owned() })
        // Pressing it again puts away the places too, which it led to.
        .on_press(move |s: &mut State| if open { s.open = None } else { s.toggle(menu) })
        .child(text(name).font(STRONG).color(s.theme.ink()))
        .children((count > 0).then(|| badge(count)))
        .children((!is_tight(s)).then(|| chevron(s.theme)))
}

/// A button in the top bar. The caller says what it's called aloud, what's in it and what a press does.
fn top_button(t: Theme, key: &'static str, width: f32, open: bool) -> El {
    row()
        .key(key)
        .role("button")
        .size(width, 34.0)
        .gap(6.0)
        .items_center()
        .justify_center()
        .radius(17.0)
        .fill(t.tint(if open { 0.12 } else { 0.0 }))
        .hover(t.tint(0.05))
        .press(t.tint(0.09))
        .focusable(true)
}

fn badge(count: usize) -> El {
    let number = text(count.to_string()).font(TICK).color(Color::srgb(0xffffff));
    row().h(16.0).min_w(16.0).px(4.0).items_center().justify_center().radius(8.0).fill(Color::srgb(BADGE)).child(number)
}

/// Whether there's room for its button. *Go to* has the week too.
fn has_week(s: &State) -> bool {
    s.window[0] >= ROOMY_W + WEEK_W
}

fn week_opener(s: &State) -> El {
    let t = s.theme;
    top_button(t, "7 days", WEEK_W, s.is_open(Open::Week))
        .label("Next 7 days")
        .on_press(State::toggle_week)
        .child(week::sign(t, 18.0))
        .child(text("7 days").font(STRONG).color(t.ink()))
}

/// Puts a menu under its button, and beside the warnings rather than over them.
pub fn under(s: &State, menu: Open, width: f32, rows: El) -> El {
    let before: f32 = BUTTONS.iter().take_while(|button| button.0 != menu).map(|button| button_w(s, button.2)).sum();
    let left = (s.menus_at + before).min(beside_list(s) - width).max(MARGIN);
    let list = col().key("menu-list").w_full().shrink().min_h(0.0).padding(6.0).gap(1.0).scroll(ScrollSpec::default()).child(rows);
    let menu = solid(glass(s.theme, col().child(list))).key("menu").w(width).max_h(side_h(s)).clip_rounded(13.0);
    el().key("menu-place").absolute(left, 52.0).frame_motion(Anim::INSTANT).child(menu)
}

/// The menu that's open, if it's one of the top bar's.
pub fn panel(s: &State) -> Option<El> {
    Some(match s.open? {
        Open::Layers => under(s, Open::Layers, 290.0, layers::rows(s)),
        Open::Tools => under(s, Open::Tools, 270.0, tools(s)),
        Open::GoTo => under(s, Open::GoTo, 280.0, go_to(s)),
        Open::Map => under(s, Open::Map, if platform::HAS_MENU_BAR { 190.0 } else { 260.0 }, maps(s)),
        // Only a phone asks about the hour, and the rest aren't menus.
        Open::Hour | Open::Places | Open::Week | Open::Pace | Open::Fields | Open::Models => return None,
    })
}

/// A row, with something before its name or room for it. The caller says what a press does.
pub fn line(t: Theme, key: impl Into<String>, name: impl Into<String>, before: Option<El>, can: bool) -> El {
    let (key, name): (String, String) = (key.into(), name.into());
    row()
        .key(key)
        .role("button")
        .label(name.clone())
        .disabled(!can)
        .w_full()
        .h(30.0)
        .px(9.0)
        .gap(9.0)
        .items_center()
        .radius(8.0)
        .hover(t.tint(if can { 0.05 } else { 0.0 }))
        .press(t.tint(if can { 0.09 } else { 0.0 }))
        .focusable(true)
        .child(row().w(TICK_W).justify_center().children(before))
        .child(text(name).font(STRONG).color(if can { t.ink() } else { t.soft().alpha(0.5) }).shrink().min_w(0.0).truncate())
}

fn tick(t: Theme, on: bool) -> Option<El> {
    on.then(|| canvas(Shape::new().stroke(vec![[2.0, 7.4], [5.4, 10.8], [12.0, 3.4]], 1.9, t.accent())).size(14.0, 14.0))
}

/// A row for a command that turns something on, ticked while it is, with a word on it at the right.
pub fn toggle(s: &State, command: Command, note: Option<&'static str>) -> El {
    let (t, on, can) = (s.theme, s.is_on(command) == Some(true), s.can(command));
    let line = line(t, command.name(), command.name(), tick(t, on), can).role("switch").checked(on).child(spacer());
    line.children(note.map(|note| text(note).font(SMALL).color(t.soft())))
}

/// Puts the menu away and does what was chosen in it.
fn close_and_run(command: Command) -> impl Fn(&mut State, &mut Tx) + 'static {
    move |s, tx| {
        s.close_menu();
        s.run(command, tx);
    }
}

fn tools(s: &State) -> El {
    // A tool that reads the radar brings it back.
    let reads_radar = s.is_radar_hidden().then_some("Shows the radar");
    let far_out = (!s.can(Command::Section)).then_some("Zoom in to use");
    let tool = |command: Command, note| toggle(s, command, note).on_press(close_and_run(command));
    col()
        .w_full()
        .child(tool(Command::Measure, s.is_satellite_view().then_some("Without beam height")))
        .child(tool(Command::Rotation, reads_radar))
        .child(tool(Command::Section, far_out.or(reads_radar)))
        .child(tool(Command::Sounding, (!s.can(Command::Sounding)).then_some("In a forecast")))
        .child(divider(s.theme))
        .child(tool(Command::Compare, reads_radar.filter(|_| !s.forecast.on)))
}

pub fn divider(t: Theme) -> El {
    col().w_full().py(5.0).child(rule(t))
}

fn go_to(s: &State) -> El {
    let t = s.theme;
    let go = |command: Command, name: &'static str| line(t, command.name(), name, None, s.can(command)).on_press(close_and_run(command));
    let here = go(Command::Locate, if s.location.asking { "Finding your location" } else { "My location" });
    let edit = if s.places.is_empty() { "Save a place\u{2026}" } else { "Edit your places\u{2026}" };
    let find = line(t, "find-radar", "Find a radar\u{2026}", None, true).on_press(|s: &mut State, tx: &mut Tx| s.open_picker(tx));
    let spot = line(t, "week-spot", "Next 7 days at another spot\u{2026}", None, true).on_press(|s: &mut State| s.pick_week());
    col()
        .w_full()
        .child(with_week(t, here, State::show_week_here))
        .child(go(Command::National, country(s)))
        .child(divider(t))
        .children(s.places.iter().enumerate().map(|(i, place)| go_to_place(s, i, place)))
        .child(spot)
        .child(go(Command::Places, edit))
        .child(divider(t))
        .child(find)
        .child(go(Command::NextRadar, "See this spot from another radar"))
}

/// The way out to the whole country, or back from it.
fn country(s: &State) -> &'static str {
    if !s.national {
        "The whole country"
    } else if s.forecast.on || !s.layers.radar {
        "Zoom back in"
    } else {
        "Back to the radar"
    }
}

fn go_to_place(s: &State, index: usize, place: &Place) -> El {
    let t = s.theme;
    let mark = dot(8.0, places::color(t, &s.status(place)));
    let go = line(t, format!("go-{index}"), place.name.clone(), Some(mark), true).on_press(move |s: &mut State| {
        s.close_menu();
        s.visit(index);
    });
    with_week(t, go, move |s| s.open_week_of(&s.places[index].clone()))
}

/// A row with the next seven days there at its end.
fn with_week(t: Theme, line: El, press: impl Fn(&mut State) + 'static) -> El {
    line.pr(4.0).child(spacer()).child(week_button(t, press))
}

/// Opens the next seven days at the place it's beside.
fn week_button(t: Theme, press: impl Fn(&mut State) + 'static) -> El {
    row()
        .key("week")
        .role("button")
        .label("Next 7 days")
        .h(23.0)
        .px(8.0)
        .gap(5.0)
        .items_center()
        .radius(7.0)
        .fill(t.tint(0.07))
        .hover(t.tint(0.08))
        .press(t.tint(0.1))
        .focusable(true)
        .on_press(move |s: &mut State| press(s))
        .child(week::sign(t, 16.0))
        .child(text("7 days").font(CONTROL).color(t.ink()))
}

/// What a Mac has only in its menu bar.
fn in_place_of_menu_bar(t: Theme) -> El {
    let links = crate::menu::LINKS.map(|(name, open)| {
        line(t, name, name, None, true).role("link").on_press(move |s: &mut State, tx: &mut Tx| {
            s.close_menu();
            open(s, tx);
        })
    });
    let quit = line(t, "quit", "Quit Doppler", None, true).on_press(|_: &mut State, tx: &mut Tx| tx.quit());
    col().w_full().gap(1.0).children(links).child(divider(t)).child(quit)
}

fn maps(s: &State) -> El {
    let t = s.theme;
    let maps = [(Theme::Dark, Appearance::Dark, "Dark"), (Theme::Light, Appearance::Light, "White"), (Theme::Satellite, Appearance::Satellite, "Satellite")];
    let rows = maps.into_iter().fold(col().w_full(), |rows, (theme, appearance, name)| {
        let on = t == theme;
        rows.child(line(t, name, name, tick(t, on), true).role("radio").checked(on).on_press(move |s: &mut State| {
            s.set_appearance(appearance);
            s.save_prefs();
        }))
    });
    let settings = line(t, "settings", "Settings\u{2026}", None, true).on_press(|s: &mut State, tx: &mut Tx| {
        s.close_menu();
        s.open_settings(tx);
    });
    rows.child(divider(t)).child(settings).children((!platform::HAS_MENU_BAR).then(|| in_place_of_menu_bar(t)))
}
