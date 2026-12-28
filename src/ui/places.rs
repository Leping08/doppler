//! The user's saved places: their pins on the map, and the panel that keeps them.

use rune::{Key, TextEdit};

use super::*;
use crate::notify::{self, Remedy};
use crate::panel;
use crate::places::{Editing, NAME_MAX, Place, Status, tidy};

const NAME: TextStyle = TextStyle::new(12.5, 600.0);
const PIN_W: f32 = 18.0;
const PIN_H: f32 = 23.0;

/// A place's mark on the map.
struct Pin<'a> {
    /// Its place in the list; the one being named has none yet.
    index: Option<usize>,
    name: &'a str,
    body: [f32; 4],
    /// Where its name goes, if there's room.
    label: Option<[f32; 4]>,
}

/// Every pin in view, each named only where its name clears the other pins and the top bar.
fn layout(s: &State) -> Vec<Pin<'_>> {
    let mut pins = pins_in_view(s);
    let edge = if phone::is_on() { f32::MAX } else { beside_panels(s) };
    for i in 0..pins.len() {
        let Pin { name, body: [left, top, right, _], .. } = pins[i];
        if name.is_empty() {
            continue;
        }
        let w = 8.0 + width(name);
        let others: Vec<_> = pins.iter().enumerate().filter(|(j, _)| *j != i).flat_map(|(_, p)| [Some(p.body), p.label]).flatten().chain(covered(s)).collect();
        let is_clear = |label: &[f32; 4]| is_free(*label, &others);
        let [after, before] = [right, left - w].map(|x| [x, top, x + w, top + 19.0]);
        // A name goes before its pin when after it there's another pin, a panel or the edge of the map.
        let whole = [after, before].into_iter().find(|label| is_clear(label) && label[0] >= 0.0 && label[2] <= s.size[0].min(edge));
        pins[i].label = whole.or(Some(after).filter(is_clear));
    }
    pins
}

/// The saved places' pins and that of the one being named, without their names.
fn pins_in_view(s: &State) -> Vec<Pin<'_>> {
    let new = match &s.editing {
        Some(Editing::Naming { at, .. }) => Some((None, "", *at)),
        _ => None,
    };
    let saved = s.places.iter().enumerate().map(|(i, place)| (Some(i), place.name.as_str(), place.at()));
    let pin = |(index, name, at)| {
        let [x, y] = s.camera.project(at, s.size);
        let body = [x - PIN_W / 2.0, y - PIN_H, x + PIN_W / 2.0, y + 2.0];
        overlap(body, [0.0, 0.0, s.size[0], s.size[1]]).then_some(Pin { index, name, body, label: None })
    };
    saved.chain(new).filter_map(pin).collect()
}

/// Roughly how wide a name is drawn. Characters of East Asian scripts, and emoji, take a full square.
fn width(name: &str) -> f32 {
    name.chars().map(|c| if c >= '\u{1100}' { 13.5 } else { 7.2 }).sum()
}

/// The saved place whose pin or name is at a point on the map.
pub fn place_at(s: &State, [x, y]: [f32; 2]) -> Option<usize> {
    let inside = |r: [f32; 4]| (r[0]..r[2]).contains(&x) && (r[1]..r[3]).contains(&y);
    let pins = layout(s);
    // The last drawn is on top.
    pins.iter().rev().find(|p| inside(p.body) || p.label.is_some_and(inside))?.index
}

/// Draws the pins, and marks where they are as `taken`.
pub fn pins(s: &State, taken: &mut Vec<[f32; 4]>) -> El {
    let t = s.theme;
    let mut layer = over_map("pins");
    for (i, pin) in layout(s).iter().enumerate() {
        let color = pin.index.map_or(t.accent(), |i| color(t, &s.status(&s.places[i])));
        let [left, top, ..] = pin.body;
        layer = layer.child(pinned(icon(t, color).key(format!("pin-{i}")).absolute(left.round(), top.round())));
        taken.push(pin.body);
        if let Some(label) = pin.label {
            layer = layer.child(pinned(pin_name(t, i, pin, label)));
            taken.push(label);
        }
    }
    layer
}

/// A pin, whose tip is where the place is.
fn icon(t: Theme, color: Color) -> El {
    let shape = "M9 22.4C9 22.4 16 15 16 9A7 7 0 1 0 2 9C2 15 9 22.4 9 22.4Z";
    let icon = Shape::new()
        .stroke_svg(shape, 3.0, LineCap::Round, t.surface())
        .fill_svg(shape, color)
        .fill_svg("M9 6.4A2.6 2.6 0 1 1 9 11.6A2.6 2.6 0 1 1 9 6.4Z", t.surface());
    canvas(icon).size(PIN_W, PIN_H)
}

fn pin_name(t: Theme, i: usize, pin: &Pin, [left, top, right, _]: [f32; 4]) -> El {
    let name = text(pin.name.to_owned()).key(format!("pin-name-{i}")).font(NAME).color(t.ink()).text_stroke(2.0, t.name_halo());
    // How wide it is was only a guess, so it keeps to the side its pin is on.
    let is_before = right <= pin.body[0];
    let place = row().key(format!("pin-name-place-{i}")).w(right - left - 6.0);
    let place = if is_before { place.justify_end() } else { place };
    place.child(name).absolute((left + 3.0).round(), (top + 1.0).round())
}

/// How a place stands, the same wherever it's named.
pub fn color(t: Theme, status: &Status) -> Color {
    match status {
        Status::Unknown | Status::Outside => t.soft(),
        Status::Incomplete | Status::Unchecked => t.amber(),
        Status::Clear => t.accent(),
        Status::Warned(w, _) => rgb(t.warning(w.kind)),
    }
}

/// The saved places, and whether alerts would come. At the right, where the menu that leads here is.
pub fn panel(s: &State) -> El {
    let t = s.theme;
    let mut list = col().key("places-list").w_full().shrink().min_h(0.0).padding(6.0).gap(1.0).scroll(ScrollSpec::default());
    for (note, color) in notes(s) {
        list = list.child(text(note).font(BODY).color(color).wrap().w_full().px(10.0).py(8.0));
    }
    for (i, place) in s.places.iter().enumerate() {
        list = list.child(match &s.editing {
            Some(Editing::Renaming { index, .. }) if *index == i => name_field(s, "Save"),
            _ => place_row(s, i, place),
        });
    }
    if matches!(s.editing, Some(Editing::Naming { .. })) {
        list = list.child(name_field(s, "Add"));
    }
    let mut add = row().w_full().px(10.0).pb(10.0).gap(6.0).flex_wrap();
    add = add.child(action(t, "pick-place", if s.is_picking() { "Cancel" } else { "Add from the map" }, State::pick_place));
    if let Some(here) = s.location.at {
        add = add.child(action(t, "add-here", "Add your location", move |s| s.name_place(here)));
    }
    let content = col().child(list).child(add).child(rule(t)).child(alert_note(s));
    let panel = solid(glass(t, content)).key("places-panel").w(PANEL_W).max_h(side_h(s)).clip_rounded(13.0);
    el().key("places-place").absolute((beside_list(s) - PANEL_W).max(MARGIN), 52.0).frame_motion(Anim::INSTANT).child(panel)
}

/// What to know before trusting the list.
pub fn notes(s: &State) -> Vec<(&'static str, Color)> {
    let t = s.theme;
    let mut notes = Vec::new();
    if s.places_unreadable {
        notes.push((
            "Your saved places couldn\u{2019}t be read, so none are being watched. Adding one starts a new list and keeps the old file beside it.",
            t.amber(),
        ));
    } else if s.places.is_empty() {
        notes.push(("Save a place, such as home or a school, to be told when a warning covers it.", t.soft()));
    }
    if s.warnings.link() == Link::Offline && !s.places.is_empty() {
        notes.push(("Can\u{2019}t reach the National Weather Service, so new warnings won\u{2019}t show. Trying again.", t.amber()));
    } else if s.warnings.others.link == Link::Offline && !s.places.is_empty() {
        notes.push(("Only tornado, severe thunderstorm and flash flood alerts are up to date. Trying again for the rest.", t.amber()));
    }
    notes
}

/// What there is to say of a place, and the warning it's about.
fn status_words(s: &State, status: &Status) -> (String, Option<String>) {
    let left = |w: &Warning| panel::remaining(w, &jiff::Zoned::now());
    let words = match status {
        Status::Unknown if s.warnings.link() == Link::Connecting => "Checking for warnings",
        Status::Unknown => "Unknown",
        Status::Outside => "Not covered by the Weather Service",
        Status::Incomplete => "Some warnings are missing",
        Status::Unchecked => "Can\u{2019}t check every warning yet",
        Status::Clear => "No warnings",
        Status::Warned(w, 0) => return (format!("{} \u{b7} {}", w.title(), left(w)), Some(w.key.clone())),
        Status::Warned(w, more) => return (format!("{} and {more} more \u{b7} {}", w.title(), left(w)), Some(w.key.clone())),
    };
    (words.to_owned(), None)
}

fn place_row(s: &State, index: usize, place: &Place) -> El {
    let (t, status) = (s.theme, s.status(place));
    let (words, key) = status_words(s, &status);
    let spoken = format!("{}, {words}. Go there", place.name);
    let mut note = row().child(text(words).font(SMALL).color(if key.is_some() { t.ink() } else { t.soft() }).truncate());
    if let Some(key) = key {
        note = note.key("open-warning").role("button").label("Read the warning").focusable(true).on_press(move |s: &mut State| s.select(&key));
    }
    let names = col().grow(1.0).shrink().min_w(0.0).gap(2.0).child(text(place.name.clone()).font(STRONG).color(t.ink()).w_full().truncate()).child(note);
    let tool = |key: &'static str, name: &'static str, path: &str, press: fn(&mut State, usize)| {
        icon_button(t, key, name, path).label(format!("{name} {}", place.name)).on_press(move |s: &mut State| press(s, index))
    };
    row()
        .key(format!("saved-{index}"))
        .role("button")
        .label(spoken)
        .w_full()
        .pl(10.0)
        .pr(6.0)
        .py(7.0)
        .gap(10.0)
        .items_center()
        .radius(9.0)
        .hover(t.tint(0.05))
        .focusable(true)
        .on_press(move |s: &mut State| s.visit(index))
        .child(dot(8.0, color(t, &status)))
        .child(names)
        .child(tool("rename", "Rename", "M1.8 10.2L2.4 7.8L8.6 1.6L10.4 3.4L4.2 9.6Z", State::rename_place))
        .child(tool("remove", "Remove", "M2.5 2.5L9.5 9.5M9.5 2.5L2.5 9.5", State::remove_place))
}

/// A small button with only a picture on it. The caller says what it's called aloud and what a press does.
fn icon_button(t: Theme, key: &'static str, help: &'static str, path: &str) -> El {
    row()
        .key(key)
        .role("button")
        .help(help)
        .size(24.0, 24.0)
        .items_center()
        .justify_center()
        .radius(7.0)
        .hover(t.tint(0.08))
        .focusable(true)
        .child(canvas(Shape::new().stroke_svg(path, 1.2, LineCap::Round, t.soft())).size(12.0, 12.0))
}

/// Where a place's name is typed. The caller says how large it is.
pub fn name_input(t: Theme, name: &TextEdit, font: TextStyle) -> El {
    text_input(name, font)
        .key("place-name")
        .label("Name")
        .placeholder("Name, such as Home", t.soft())
        .color(t.ink())
        .single_line()
        .max_len(NAME_MAX)
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .on_edit_opt(|s: &mut State| s.editing.as_mut().and_then(Editing::name_mut))
        .on_submit(|s: &mut State, _: &mut Tx| s.finish_editing())
}

/// The name of the place being added or renamed, and the button that's `done` with it.
fn name_field(s: &State, done: &'static str) -> El {
    let t = s.theme;
    let Some(name) = s.editing.as_ref().and_then(Editing::name) else { return el() };
    let field = name_input(t, name, BODY).px(9.0).py(6.0).radius(7.0).fill(t.tint(0.06)).on_input_key(|s: &mut State, e, _: &mut Tx| {
        let escape = e.key == Key::Escape;
        if escape {
            s.editing = None;
        }
        escape
    });
    let blank = tidy(&name.text).is_none();
    let save = action(t, "save-place", done, State::finish_editing).disabled(blank).opacity(if blank { 0.5 } else { 1.0 });
    row().key("naming").w_full().px(4.0).py(5.0).gap(6.0).items_center().child(field).child(save)
}

fn action(t: Theme, key: &'static str, name: &'static str, press: impl Fn(&mut State) + 'static) -> El {
    row()
        .key(key)
        .role("button")
        .label(name)
        .h(26.0)
        .px(10.0)
        .items_center()
        .radius(7.0)
        .fill(t.tint(0.07))
        .hover(t.tint(0.05))
        .press(t.tint(0.09))
        .focusable(true)
        .on_press(move |s: &mut State| press(s))
        .child(text(name).font(CONTROL).color(t.ink()))
}

/// Whether alerts would come, and what they depend on.
fn alert_note(s: &State) -> El {
    let t = s.theme;
    let mut note = col().w_full().padding(12.0).gap(8.0);
    // Saving the first place asks for permission, so until then there's nothing to put right.
    let off = s.alerts_off().filter(|(_, remedy)| *remedy != Some(Remedy::Allow) || !s.places.is_empty());
    if let Some((why, remedy)) = off {
        note = note.child(text(why).font(BODY).color(if s.notifications.permission.is_some() { t.amber() } else { t.soft() }).wrap().w_full());
        if let Some(remedy) = remedy {
            let name = match remedy {
                Remedy::Allow => "Allow notifications",
                Remedy::OpenSettings => platform::OPEN_SETTINGS,
            };
            note = note.child(row().child(action(t, "fix-alerts", name, move |s| s.fix_alerts(remedy))));
        }
    }
    let needs = format!(
        "Alerts cover every warning, and tornado and severe thunderstorm watches. Other watches and advisories aren\u{2019}t included. {}",
        platform::TO_HEAR
    );
    note.child(text(needs).font(SMALL).color(t.soft()).wrap().w_full())
}

/// Made-up places under a made-up warning, with another being named.
pub fn scene(s: &mut State) {
    let at = |metres, bearing| geo::destination(s.site.at, metres, bearing);
    let corners = [(20_000.0, 250.0), (75_000.0, 262.0), (80_000.0, 290.0), (25_000.0, 310.0)].map(|(m, b)| at(m, b));
    let warning = Warning {
        key: "KTLX.TO.W.0001".into(),
        kind: Kind::Tornado,
        event: "Tornado Warning".into(),
        areas: "Canadian, OK; Oklahoma, OK".into(),
        office: "NWS Norman OK".into(),
        starts: None,
        expires: jiff::Timestamp::from_second(jiff::Timestamp::now().as_second() + 24 * 60).unwrap_or_default(),
        open_ended: false,
        tags: vec!["Considerable threat".into(), "Tornado: observed".into()],
        motion: None,
        track: None,
        body: "A made-up warning.".into(),
        zones: Vec::new(),
        rings: vec![corners.to_vec()],
        area: Default::default(),
        parts: Vec::new(),
    };
    let places = [("Home", 48_000.0, 275.0), ("Lake house", 120_000.0, 140.0), ("Grandma and Grandpa\u{2019}s house", 95_000.0, 35.0)];
    s.places = places
        .map(|(name, metres, bearing)| Place {
            zones: ["OKC109", "OKZ025", "fire/OKZ025"].map(str::to_owned).to_vec(),
            ..Place::new(name, at(metres, bearing))
        })
        .to_vec();
    s.location.at = Some(at(60_000.0, 200.0));
    s.warnings.stage(vec![warning]);
    s.staged = true;
    (s.open, s.notifications.permission) = (Some(Open::Places), Some(notify::Permission::Allowed));
    s.name_place(at(60_000.0, 200.0));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geo::{Camera, Point};

    /// Places at points in the window.
    fn state(places: &[(&str, [f32; 2])]) -> State {
        let mut s = State::new();
        s.window = [1280.0, 820.0];
        s.size = s.window;
        s.camera = Camera::around(Point::from_lat_lon(39.0, -98.0), 200_000.0, s.size);
        s.places = places.iter().map(|(name, at)| Place::new(*name, s.camera.unproject(*at, s.size))).collect();
        s
    }

    #[test]
    fn a_click_on_a_pin_or_its_name_finds_the_place() {
        let s = state(&[("Home", [600.0, 400.0]), ("School", [900.0, 400.0]), ("Away", [5000.0, 400.0])]);
        assert_eq!(place_at(&s, [600.0, 390.0]), Some(0));
        assert_eq!(place_at(&s, [925.0, 388.0]), Some(1), "on the name");
        assert_eq!(place_at(&s, [600.0, 420.0]), None, "below the tip");
        assert_eq!(place_at(&s, [570.0, 390.0]), None);
    }

    #[test]
    fn crowded_pins_keep_their_places_and_drop_names_that_would_cover_others() {
        let s = state(&[("Shop", [575.0, 400.0]), ("Home", [600.0, 400.0]), ("School", [625.0, 400.0]), ("Work", [300.0, 30.0])]);
        let pins = layout(&s);
        assert_eq!(pins.iter().map(|p| p.label.is_some()).collect::<Vec<_>>(), [true, false, true, false], "Work's name is behind the top bar");
        assert_eq!(place_at(&s, [625.0, 390.0]), Some(2));
    }

    #[test]
    fn a_name_goes_before_its_pin_where_it_would_be_cut_off_after_it() {
        let mut s = state(&[("Home", [600.0, 400.0]), ("Lake house", [1240.0, 400.0]), ("School", [920.0, 500.0])]);
        let is_before = |s: &State| layout(s).iter().map(|p| p.label.unwrap()[2] <= p.body[0]).collect::<Vec<_>>();
        assert_eq!(is_before(&s), [false, true, false]);
        s.open = Some(Open::Places);
        assert!(is_before(&s)[2], "the panel would cover its name");
    }
}
