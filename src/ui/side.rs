//! The four buttons at the side of the map, which a computer and a phone share, and what a computer opens from them: panels of one
//! width and one style, beside the buttons, and cards like them
//! over the bar at the bottom.

use super::icons::{CLOSE, HERE, LAYERS, MORE, icon, small};
use super::*;

pub const BUTTON: f32 = 54.0;
const COUNT: f32 = 4.0;
/// How far down the panels and the buttons begin.
pub const TOP: f32 = 52.0;

/// White is legible on it, on every map.
const BADGE: u32 = 0x1f66e0;

fn button(s: &State, key: &'static str, name: &'static str, spoken: &'static str, picture: El, open: bool, press: fn(&mut State)) -> El {
    let t = s.theme;
    let named = text(name).font(phone::bar_font(11.0, 600.0)).color(t.ink());
    let inside = col().items_center().child(picture).child(named);
    let button = rows::button(t, key, spoken).size(BUTTON, BUTTON).radius(16.0).on_press(press).child(inside);
    // A phone's sheet covers these, and there's nothing to point with.
    let button = if phone::is_on() { button } else { button.help(spoken).fill(t.tint(if open { 0.16 } else { 0.0 })) };
    glass(t, el().child(button)).radius(16.0)
}

/// A press on something that opens a panel, a card or a sheet. The same press again puts it away.
pub fn toggle(s: &mut State, what: Open) {
    s.forecast.older.listing = false;
    if phone::is_on() { phone::toggle(s, what) } else { s.toggle(what) }
}

/// 7 days, Layers, Go to and More, for the caller to put in a row or a column.
pub fn buttons(s: &State) -> Vec<El> {
    let ink = s.theme.ink();
    let count = menus::how_many_on(s);
    let number = || text(count.to_string()).font(TextStyle::new(11.0, 650.0)).color(Color::srgb(0xffffff));
    let badge = (count > 0).then(|| {
        row().absolute(40.0, -5.0).inert().h(18.0).min_w(18.0).px(5.0).items_center().justify_center().radius(9.0).fill(Color::srgb(BADGE)).child(number())
    });
    let week = button(s, "week", "7 days", "Next 7 days", week::sign(s.theme, 25.0), s.is_open(Open::Week), |s| {
        if phone::is_on() {
            (s.list_open, s.selected) = (false, None);
        }
        s.toggle_week();
    });
    let layers = button(s, "layers", "Layers", "What else is on the map", icon(LAYERS, ink), s.is_open(Open::Layers), |s| toggle(s, Open::Layers));
    let here = button(s, "go-to", "Go to", "Go to a place or a radar", icon(HERE, ink), s.is_open(Open::GoTo) || s.is_open(Open::Places), |s| {
        // The places are what it led to.
        if s.is_open(Open::Places) {
            (s.open, s.editing) = (None, None);
        } else {
            toggle(s, Open::GoTo);
        }
    });
    let more = button(s, "more", "More", "Tools and settings", icon(MORE, ink), s.is_open(Open::More), |s| toggle(s, Open::More));
    vec![week, el().child(layers).children(badge), here, more]
}

// ---- on a computer

/// Where the buttons start, which is as far right as anything beside them goes.
pub fn left(s: &State) -> f32 {
    s.window[0] - MARGIN - BUTTON
}

/// What the buttons hide of the window.
pub fn room(s: &State) -> [f32; 4] {
    [left(s) - BESIDE, TOP, s.window[0], TOP + COUNT * (BUTTON + BESIDE)]
}

pub fn column(s: &State) -> El {
    solid(col().gap(BESIDE).children(buttons(s))).key("side").absolute(left(s), TOP).frame_motion(Anim::INSTANT)
}

/// A surface with a heading, a way to close it, and a list that scrolls.
pub fn panel(s: &State, key: &'static str, name: impl Into<String>, more: Option<&'static str>, content: El, close: fn(&mut State)) -> El {
    let t = s.theme;
    let shut = rows::button(t, "close", "Close").size(28.0, 28.0).radius(8.0).on_press(close).child(small(CLOSE, 16.0, t.soft()));
    let name = text(name.into()).role("heading").font(TextStyle::new(15.0, 640.0)).color(t.ink()).shrink().min_w(0.0).truncate();
    let more = more.map(|more| text(more).font(BODY).color(t.soft()));
    let head = row().w_full().pl(16.0).pr(8.0).pt(8.0).pb(3.0).gap(8.0).items_center().child(name).children(more).child(spacer()).child(shut);
    let list = col().key("panel-list").w_full().shrink().min_h(0.0).px(8.0).pb(10.0).scroll(ScrollSpec::default()).child(content);
    solid(glass(t, col().child(head).child(list))).key(key).w(PANEL_W).clip_rounded(13.0)
}

/// Puts a panel beside the buttons, and beside the warnings rather than over them.
pub fn beside(s: &State, panel: El) -> El {
    el().key("panel-place").absolute((beside_list(s) - PANEL_W).max(MARGIN), TOP).frame_motion(Anim::INSTANT).child(panel.max_h(side_h(s)))
}

/// What's open of the panels.
pub fn open(s: &State) -> Option<El> {
    let close = |s: &mut State| s.open = None;
    let panel = match s.open? {
        Open::Layers => panel(s, "layers-panel", "Layers", None, menus::layers(s), close),
        Open::GoTo => panel(s, "go-to-panel", "Go to", None, menus::go_to(s), close),
        Open::More => panel(s, "more-panel", "More", Some("Tools and settings"), menus::more(s), close),
        Open::Places => places::panel(s),
        Open::Week => panel(s, "week-panel", week::title(s), Some("Next 7 days"), week::body(s, PANEL_W - 16.0), State::close_week),
        // Only a phone asks how much the clouds may take.
        Open::Hour | Open::Pace | Open::Fields | Open::Models => return None,
    };
    Some(beside(s, panel))
}

/// How wide the open card over the bar is, if one is.
fn card_w(s: &State) -> Option<f32> {
    if phone::is_on() {
        return None;
    }
    match s.open? {
        // Rainfall has no timeline, and its few choices are in its bar.
        Open::Pace | Open::Fields if s.rainfall.shown.is_some() => None,
        Open::Models if !s.forecast.on => None,
        Open::Fields | Open::Models if s.forecast.on => Some(menus::FIELDS_W),
        Open::Pace | Open::Fields => Some(PANEL_W),
        _ => None,
    }
}

/// Where something `w` wide in the corner over the bar starts, which is beside an open card. `None` if there isn't room for it there.
pub fn corner(s: &State, w: f32) -> Option<f32> {
    let Some(card) = card_w(s) else { return Some(MARGIN) };
    Some(dock_left(s) + card + BESIDE).filter(|left| left + w <= beside_list(s))
}

/// What's open of the cards over the bar. They all rise from its left end, where their buttons are.
pub fn card(s: &State) -> Option<El> {
    let (w, close) = (card_w(s)?, |s: &mut State| s.open = None);
    let card = match s.open? {
        Open::Pace => panel(s, "pace-card", "Time", None, menus::pace(s), close),
        Open::Models => panel(s, "models-card", "Forecast model", None, menus::models(s), close),
        _ if s.is_split() && !s.forecast.on => panel(s, "shows-card", format!("What the {} half shows", s.focus().word()), None, menus::choices(s), close),
        _ => panel(s, "shows-card", "What to show", None, menus::choices(s), close),
    };
    let foot = s.window[1] - dock_h(s) - MARGIN - 2.0 - BESIDE;
    // An older run is named over the map. There's room for that before one is chosen, or the list of them would move under the mouse.
    let top = clear_top(s) + if s.forecast.on { forecast::run_header_h(s).max(forecast::ONE_LINE_H) } else { 0.0 };
    let card = card.w(w).max_h(foot - top).on_wheel(|_: &mut State, _, _| true);
    Some(col().key("card-place").absolute(dock_left(s), top).h(foot - top).justify_end().frame_motion(Anim::INSTANT).child(card))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_in_the_corner_moves_beside_a_card_but_never_over_the_warnings() {
        let mut s = State::new();
        s.window = [LEAST_W, 560.0];
        assert_eq!(corner(&s, PANEL_W), Some(MARGIN));
        s.open = Some(Open::Fields);
        assert!(corner(&s, PANEL_W).unwrap() >= dock_left(&s) + PANEL_W);
        s.list_open = true;
        assert_eq!(corner(&s, PANEL_W), None);
    }
}
