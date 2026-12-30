//! Doppler on a phone: the same map with controls for fingers. The views are tabs along the bottom under the timeline, four
//! buttons at the side open the rest, and what they open rises from the bottom.
//!
//! Only phones have it. `DOPPLER_PHONE=1` puts it in a picture made without a window, with the phone's own clock, camera and
//! gesture bar drawn over it. `1.5` in place of `1` makes the words that much larger, as the phone's own setting does.

mod colors;
mod finger;
mod panels;
mod parts;
mod scenes;
mod sheets;
mod tabs;
mod timeline;
mod warned;

pub use scenes::SCENES;
pub use sheets::close;
pub use tabs::buttons_top;

use std::cell::Cell;
use std::sync::LazyLock;

use parts::touch;

use super::*;

/// The least a finger can be asked to hit.
pub const TOUCH: f32 = 48.0;
/// Between controls and the edge of the screen.
const EDGE: f32 = 8.0;

/// How tall the line is that says whose maps they are.
const CREDIT_H: f32 = 18.0;

/// What the phone itself takes of the screen, and how large its owner likes words.
#[derive(Clone, Copy)]
struct Glass {
    /// Top, right, bottom and left, clear of the camera and the gesture bar.
    pads: [f32; 4],
    /// How much of the bottom the phone's keyboard has.
    keys: f32,
    words: f32,
    /// How wide the screen is.
    w: f32,
}

thread_local! {
    static GLASS: Cell<Glass> = const { Cell::new(Glass { pads: [0.0; 4], keys: 0.0, words: 1.0, w: f32::INFINITY }) };
}

fn glass_now() -> Glass {
    GLASS.get()
}

/// Whether this is a phone, or a picture of one.
pub fn is_on() -> bool {
    platform::IS_PHONE || is_pictured()
}

/// A picture made without a window can be of a phone. A window never is, however small it's made.
fn is_pictured() -> bool {
    #[cfg(test)]
    if PRETEND.get() {
        return true;
    }
    static PICTURED: LazyLock<bool> = LazyLock::new(|| std::env::var_os("DOPPLER_PHONE").is_some() && std::env::args().any(|arg| arg == "--snap"));
    *PICTURED
}

#[cfg(test)]
thread_local! {
    /// A test can have the phone's layout, as a picture can.
    pub static PRETEND: Cell<bool> = const { Cell::new(false) };
}

fn is_sideways(s: &State) -> bool {
    s.window[0] > s.window[1]
}

// ---- words

pub fn font(size: f32, weight: f32) -> TextStyle {
    TextStyle::new(size * glass_now().words, weight).features("\"tnum\"")
}

/// How much larger than usual words are in a bar.
fn bar_words() -> f32 {
    glass_now().words.min(1.25)
}

/// Words in a bar that has to keep its shape grow less than those in a list.
pub fn bar_font(size: f32, weight: f32) -> TextStyle {
    TextStyle::new(size * bar_words(), weight).features("\"tnum\"")
}

/// How much larger than on a computer the small print is that both share. A phone is read from further off for its size.
pub fn grown() -> f32 {
    1.12 * glass_now().words.clamp(1.0, 1.3)
}

/// How much larger than usual the phone's owner has words, as far as a layout can follow.
pub fn words() -> f32 {
    glass_now().words.clamp(1.0, 1.25)
}

/// How wide a card can be.
pub fn room() -> f32 {
    glass_now().w - 2.0 * MARGIN
}

/// How wide a layer's note can be before its words take another line.
pub fn note_w() -> f32 {
    room().min(344.0)
}

// ---- the whole screen

pub fn view(s: &State, cx: &mut Cx<State>) -> El {
    look_at_the_glass(s, cx);
    let root = backdrop(s);
    // The first frame comes before the screen's size is known, so there's nowhere to put anything yet.
    if s.window[0] == 0.0 {
        return root;
    }
    let root = root
        .child(parts::credits(s))
        .child(parts::notes(s))
        .children(finger::under_the_finger(s))
        .children(tabs::controls(s))
        .children(forecast::credit_card(s));
    root.children(sheets::open(s, cx).or_else(|| sun::card(s))).children(panels::asks(s)).children(is_pictured().then(|| scenes::the_phones_own(s)))
}

/// Keeps what the phone takes of the screen now, for everything that's laid out by it.
fn look_at_the_glass(s: &State, cx: &Cx<State>) {
    let safe = cx.safe_area();
    let drawn = if is_pictured() { scenes::Phone::like(s).pads(is_sideways(s)) } else { [0.0; 4] };
    GLASS.set(Glass {
        pads: std::array::from_fn(|i| safe[i].max(drawn[i])),
        keys: cx.keyboard_inset(),
        words: scenes::words().unwrap_or_else(|| cx.system_text_scale()),
        w: s.window[0],
    });
}

/// How far down the controls at the top reach.
pub fn top_h(s: &State) -> f32 {
    tabs::rooms(s)[0]
}

/// Where a half of a split map has its header: the left one's is clear of the tabs.
pub fn header_at(s: &State, side: Side) -> [f32; 2] {
    [side.pick(tabs::left(s), EDGE), top_h(s) + 4.0]
}

/// How much of the bottom the others take.
pub fn bottom_h(s: &State) -> f32 {
    tabs::rooms(s)[1]
}

/// What controls and the maps' credits hide of the map.
pub fn covered(s: &State) -> Vec<[f32; 4]> {
    let [top, bottom] = tabs::rooms(s);
    let [w, h] = s.window;
    let mut hidden = vec![[0.0, 0.0, w, top], [0.0, h - bottom - CREDIT_H, w, h]];
    hidden.extend(sheets::room(s));
    hidden.extend(parts::notes_room(s));
    hidden.push(tabs::beside(s));
    hidden
}

/// How far to move the map so that what was just chosen is in the part that the open sheet leaves clear.
pub fn clear_of_sheet(s: &State) -> [f32; 2] {
    if is_sideways(s) { [-sheets::SIDE_W / 2.0, 0.0] } else { [0.0, (top_h(s) - sheets::tallest(s)) / 2.0] }
}

/// Moves the map so that the middle of what a tool was just used on isn't under the sheet that opens for it.
pub fn show_clear(s: &mut State, middle: geo::Point) {
    let Some([left, top, ..]) = sheets::room(s).filter(|_| is_on()) else { return };
    let [x, y] = s.camera.project(middle, s.size);
    if if is_sideways(s) { x < left - EDGE } else { y < top - 2.0 * EDGE } {
        return;
    }
    let [right, down] = clear_of_sheet(s);
    let mut to = s.camera;
    to.center = middle;
    to.pan(right, down);
    s.fly(to);
}

/// Back puts away the last thing that was opened. What isn't a phone's own is left to Escape, and with nothing open the
/// phone goes back to its home screen.
pub fn go_back(s: &mut State) -> bool {
    if s.picker.is_some() {
        s.picker = None;
    } else if s.editing.is_some() {
        s.editing = None;
    } else if s.open.is_some() {
        s.open = None;
    } else if s.list_open && s.selected.is_some() {
        s.selected = None;
    } else if s.list_open {
        s.list_open = false;
    } else if finger::is_held(s) {
        s.pointer = None;
    } else {
        s.pointer = None;
        return false;
    }
    true
}

/// A press on something that opens a sheet. The same press again puts it away.
pub fn toggle(s: &mut State, what: Open) {
    (s.list_open, s.selected) = (false, None);
    s.toggle(what);
}

pub fn toggle_warnings(s: &mut State) {
    s.open = None;
    s.picker = None;
    s.list_open = !s.list_open;
}

#[cfg(test)]
mod tests {
    use rune::{Key, KeyEvent};

    use super::*;
    use crate::measuring::Measure;

    /// The phone's layout for as long as this is held.
    struct OnAPhone;

    impl OnAPhone {
        fn new() -> Self {
            PRETEND.set(true);
            Self
        }
    }

    impl Drop for OnAPhone {
        fn drop(&mut self) {
            PRETEND.set(false);
        }
    }

    fn upright() -> State {
        let mut s = State::new();
        s.on_resize([0.0, 0.0, 411.0, 918.0]);
        s
    }

    fn back(s: &mut State) -> bool {
        s.on_key(&KeyEvent { key: Key::Escape, mods: Default::default() }, &mut Tx::default())
    }

    #[test]
    fn a_computer_never_has_the_phones_layout() {
        assert!(!is_on());
        assert_eq!((press("Click", "Tap"), reach(10.0), super::super::grown()), ("Click", 10.0, 1.0));
    }

    #[test]
    fn back_puts_away_one_thing_at_a_time_and_then_leaves_the_app() {
        let _phone = OnAPhone::new();
        let mut s = upright();
        s.measure = Some(Measure::default());
        (s.list_open, s.selected) = (true, Some("a warning".into()));
        assert!(back(&mut s) && s.list_open && s.selected.is_none(), "from a warning to the list");
        assert!(back(&mut s) && !s.list_open && s.measure.is_some());
        s.open = Some(Open::Places);
        s.name_place(s.site.at);
        assert!(back(&mut s) && s.editing.is_none() && s.is_open(Open::Places), "from the name to the places");
        assert!(back(&mut s) && s.open.is_none() && s.measure.is_some());
        assert!(back(&mut s) && s.measure.is_none());
        s.pointer = Some([200.0, 300.0]);
        assert!(back(&mut s) && s.pointer.is_none());
        assert!(!back(&mut s), "the phone goes home");
    }

    /// The words as large as the phone is set to have them.
    fn with_words(s: &State, words: f32) {
        GLASS.set(Glass { words, w: s.window[0], ..glass_now() });
    }

    #[test]
    fn no_name_is_too_long_for_a_small_phone_with_large_words() {
        let _phone = OnAPhone::new();
        let mut s = State::new();
        for [w, h] in [[320.0, 640.0], [360.0, 780.0], [411.0, 918.0], [640.0, 320.0], [780.0, 360.0], [918.0, 411.0]] {
            s.on_resize([0.0, 0.0, w, h]);
            for words in [0.85, 1.0, 1.3, 1.5, 2.0] {
                with_words(&s, words);
                for product in crate::palette::Product::ALL {
                    s.product = product;
                    assert!(!tabs::controls(&s).is_empty(), "{product:?} at {w} with words {words} times as large");
                }
            }
        }
        with_words(&s, 1.0);
    }

    #[test]
    fn with_a_warning_at_a_saved_place_the_rest_is_still_told_sideways() {
        let _phone = OnAPhone::new();
        let mut s = State::new();
        s.warnings.stage(crate::alerts::examples());
        let at = s.warnings.list.iter().find(|w| w.kind == Kind::Tornado).and_then(Warning::center).unwrap();
        s.places = vec![Place::new("School", at)];
        s.on_resize([0.0, 0.0, 918.0, 411.0]);
        // The tabs, what's at the top, what's at the bottom, and what goes under the warning.
        assert!(warned::is_close_by(&s));
        assert_eq!(tabs::controls(&s).len(), 4);
        let one = s.warnings.list.iter().filter(|w| w.kind == Kind::Tornado).cloned().collect();
        s.warnings.stage(one);
        assert_eq!(tabs::controls(&s).len(), 3, "there's nothing more to say");
        s.warnings.storms.link = Link::Offline;
        assert_eq!(tabs::controls(&s).len(), 4, "but there is when it can't be trusted");
    }

    #[test]
    fn only_a_warning_at_or_near_a_place_goes_across_the_top() {
        let _phone = OnAPhone::new();
        let mut s = upright();
        s.warnings.stage(crate::alerts::examples());
        let tornado = s.warnings.list.iter().find(|w| w.kind == Kind::Tornado).and_then(Warning::center).unwrap();
        let mut across = |at: Option<geo::Point>| {
            s.places = at.map(|at| Place::new("Home", at)).into_iter().collect();
            (warned::is_close_by(&s), tabs::rooms(&s)[0])
        };
        let (near, tall) = across(Some(geo::destination(tornado, 60_000.0, 270.0)));
        let (far, short) = across(Some(geo::Point::from_lat_lon(47.6, -122.3)));
        assert!(near && !far && tall > short);
        assert!(!across(None).0, "and without a place there's no telling");
    }

    #[test]
    fn warnings_are_called_elsewhere_only_when_that_is_known() {
        let _phone = OnAPhone::new();
        let counted = |s: &State| warned::counted(s, &crate::panel::counts(s.listed().alerts), 180.0);
        let mut s = upright();
        let mut warnings = crate::alerts::examples();
        warnings.retain(|w| w.kind.is_urgent());
        s.warnings.stage(warnings);
        s.places.clear();
        assert_eq!(counted(&s).as_deref(), Some("3 warnings"));
        s.places = vec![Place::new("Home", geo::Point::from_lat_lon(47.6, -122.3))];
        assert_eq!(counted(&s).as_deref(), Some("3 elsewhere"));
        s.warnings.others.link = Link::Offline;
        assert_eq!(counted(&s).as_deref(), Some("3 warnings"), "some of the list is missing");
    }

    #[test]
    fn a_sheet_gives_way_to_the_map_while_a_place_is_picked_on_it() {
        let _phone = OnAPhone::new();
        let mut s = upright();
        s.toggle(Open::Places);
        assert!(sheets::room(&s).is_some());
        s.pick_place();
        assert!(sheets::room(&s).is_none() && panels::uses_tool(&s));
        s.click([200.0, 300.0], 1);
        assert!(sheets::room(&s).is_some() && s.editing.is_some(), "back to name it");
    }

    #[test]
    fn a_slice_is_brought_into_the_part_its_sheet_leaves_clear() {
        let _phone = OnAPhone::new();
        let mut s = upright();
        s.camera = geo::Camera::around(s.site.at, 100_000.0, s.size);
        let [a, b] = [[100.0, 700.0], [300.0, 720.0]].map(|at| s.camera.unproject(at, s.size));
        s.section = Some(crate::section::Section::between(a, b));
        s.show_ruled();
        s.camera = s.bound_for();
        let top = s.window[1] - sheets::tallest(&s);
        for end in [a, b] {
            let [_, y] = s.camera.project(end, s.size);
            assert!(top_h(&s) < y && y < top, "{y}");
        }
    }

    #[test]
    fn turning_the_phone_upright_ends_a_split_map() {
        let _phone = OnAPhone::new();
        let mut s = State::new();
        s.on_resize([0.0, 0.0, 918.0, 411.0]);
        s.toggle_compare();
        assert!(s.is_split());
        s.on_resize([0.0, 0.0, 411.0, 918.0]);
        assert!(!s.is_split());
    }
}
