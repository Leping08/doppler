//! Warnings on a phone: the button that counts them, the list, and one opened. Tornado, severe thunderstorm and flash flood
//! warnings are solid blocks of their colour wherever they appear, and nothing else is.

use super::parts::{BACK, icon, touch, two_lines};
use super::*;
use crate::panel;

const DARK_WORDS: u32 = 0x0c1016;

fn short(kind: Kind) -> &'static str {
    match kind {
        Kind::Tornado => "Tornado",
        Kind::Severe => "Severe",
        Kind::FlashFlood => "Flood",
        Kind::TornadoWatch => "Tornado watch",
        Kind::SevereWatch => "Severe watch",
        Kind::Pressing(_) | Kind::Slow(_) => "Other",
    }
}

/// The list has something wrong with it, besides having yet to come.
fn is_doubtful(s: &State) -> bool {
    !s.warnings.is_whole() && !s.warnings.is_loading()
}

/// That in a word, beside warnings that need the room.
fn trouble(s: &State) -> Option<&'static str> {
    match s.warnings.link() {
        _ if s.warnings.is_loading() => Some("Loading"),
        Link::Connecting => Some("Updating"),
        Link::Offline => Some("Not updating"),
        Link::Live => s.warnings.is_incomplete().then_some("Incomplete"),
    }
}

fn is_urgent(kind: Option<Kind>) -> bool {
    kind.is_some_and(Kind::is_urgent)
}

/// Whether any warning is one that stands out.
pub fn stands_out(s: &State) -> bool {
    s.warnings.list.iter().any(|w| w.kind.is_urgent())
}

/// "3 Tornado", "1 watch", "12 other".
fn named(kind: Option<Kind>, count: usize) -> String {
    match kind {
        Some(kind) if kind.is_urgent() => format!("{count} {}", short(kind)),
        Some(kind) if kind.is_watch() => format!("{count} {}{}", short(kind), if count == 1 { "" } else { "es" }),
        _ => format!("{count} other"),
    }
}

/// About how wide words are.
fn wide(words: &str, size: f32) -> f32 {
    words.chars().count() as f32 * size * 0.58
}

/// The button for the list, in as many words as there's room for. While a warning at one of the user's places has the line under
/// it, this counts the others.
pub fn button(s: &State, room: f32) -> Option<El> {
    let t = s.theme;
    let (listed, doubtful) = (s.listed(), is_doubtful(s));
    let (counts, words) = panel::button(&listed, s.forecast.on)?;
    let button = || touch("warnings", panel::button_spoken(&listed, s.forecast.on)).px(14.0).gap(7.0).press(t.tint(0.09)).on_press(toggle_warnings);
    let plain = |words: String, color: Color| text(words).font(bar_font(14.0, 560.0)).color(color).truncate();
    let button = if doubtful || counts.is_empty() {
        let words = if words.is_empty() { "Warnings".to_owned() } else { words };
        button().child(plain(words, if doubtful { t.amber() } else { t.ink() }))
    } else if let Some((kind, elsewhere)) = urgent_elsewhere(s).filter(|_| is_at_a_place(s)) {
        button().child(block(t, kind, format!("{elsewhere} more elsewhere"), 14.0))
    } else {
        let total: usize = counts.iter().map(|(_, n)| n).sum();
        let all = counts.iter().map(|(kind, n)| named(*kind, *n)).collect::<Vec<_>>().join(", ");
        let watches: usize = counts.iter().filter(|(kind, _)| kind.is_some_and(Kind::is_watch)).map(|(_, n)| n).sum();
        let words = match () {
            _ if is_at_a_place(s) && total < 2 => return None,
            _ if is_at_a_place(s) => format!("{} more", total - 1),
            _ if total == 1 && watches == 0 => "1 warning".to_owned(),
            _ if watches == 0 => format!("{total} warnings"),
            _ if wide(&all, bar_font(14.0, 560.0).size) + 28.0 < room => all,
            _ if watches == total => format!("{total} watches"),
            _ => format!("{total} warnings and watches"),
        };
        button().child(plain(words, t.ink()))
    };
    Some(glass(t, button).radius(TOUCH / 2.0).shrink().min_w(0.0))
}

/// The most serious of the warnings that stand out and are at none of the user's places, and how many of them there are.
fn urgent_elsewhere(s: &State) -> Option<(Kind, usize)> {
    let watched = s.watched();
    let urgent = panel::sections(s.warnings.list.iter(), &watched).urgent;
    Some((urgent.iter().map(|w| w.kind).min()?, urgent.len()))
}

/// Words in a solid block of a warning's colour.
fn block(t: Theme, kind: Kind, words: String, size: f32) -> El {
    let words = text(words).font(TextStyle::new(size, 680.0).features("\"tnum\"")).color(Color::srgb(DARK_WORDS)).truncate();
    row().h(28.0).px(9.0).items_center().justify_center().radius(8.0).fill(rgb(t.warning(kind))).child(words)
}

/// Every kind that stands out by name, in a block of its own colour, and the rest together. A line across the screen.
pub fn blocks(s: &State, width: f32) -> El {
    const LEAST: f32 = 12.0;
    const GAPS: f32 = 14.0;
    let t = s.theme;
    let (listed, trouble) = (s.listed(), trouble(s));
    let all = panel::counts(listed.alerts.iter().copied());
    let urgent: Vec<(Kind, usize)> = all.iter().filter_map(|(kind, n)| Some((kind.filter(|kind| kind.is_urgent())?, *n))).collect();
    let rest: usize = all.iter().filter(|(kind, _)| !is_urgent(*kind)).map(|(_, n)| n).sum();
    let mut line = touch("warnings", panel::button_spoken(&listed, s.forecast.on)).w(width).padding(4.0).gap(4.0).on_press(toggle_warnings);
    let names: Vec<String> = urgent.iter().map(|(kind, n)| named(Some(*kind), *n)).collect();
    let letters = |names: &[String]| names.iter().map(|name| wide(name, 1.0)).sum::<f32>();
    let least = letters(&names) * LEAST + names.len() as f32 * GAPS;
    // What's wrong with the list always has its place. How many others there are is in words where they fit.
    let last = trouble.map_or_else(|| if rest == 0 { String::new() } else { format!("{rest} other") }, str::to_owned);
    let small = TextStyle::new(13.5 * glass_now().words.min(1.12), 560.0);
    let last = if last.is_empty() || trouble.is_some() || least + wide(&last, small.size) + 20.0 < width { last } else { format!("+{rest}") };
    let left = width - 8.0 - if last.is_empty() { 0.0 } else { wide(&last, small.size) + 20.0 };
    let size = ((left - names.len() as f32 * GAPS) / letters(&names).max(1.0)).min(15.0 * glass_now().words);
    for ((kind, _), name) in urgent.iter().zip(names) {
        // Too narrow for the names, the colours and numbers are left.
        let words = if size < LEAST - 1.5 { name.split(' ').next().unwrap_or_default().to_owned() } else { name };
        line = line.child(block(t, *kind, words, size.max(LEAST)).grow(1.0).px(4.0).h(40.0).radius(10.0));
    }
    if !last.is_empty() {
        line = line.child(row().min_h(40.0).px(8.0).items_center().child(text(last).font(small).color(if is_doubtful(s) { t.amber() } else { t.ink() })));
    }
    glass(t, line).radius(14.0)
}

/// Warnings that stand out and are elsewhere, counted at the top of the list, since those at the user's places come first in it
/// however mild they are. A press goes to them.
fn elsewhere(s: &State) -> Option<El> {
    let t = s.theme;
    let watched = s.watched();
    let parts = panel::sections(s.warnings.list.iter(), &watched);
    if parts.yours.is_empty() || parts.urgent.is_empty() {
        return None;
    }
    let mut line = row().w_full().gap(6.0).items_center().flex_wrap();
    for (kind, n) in panel::counts(parts.urgent.iter().copied()) {
        line = line.children(kind.map(|kind| block(t, kind, named(Some(kind), n), font(14.0, 0.0).size).h(28.0 * glass_now().words.min(1.4))));
    }
    let words = col().grow(1.0).shrink().min_w(0.0).gap(5.0).child(text("Elsewhere").font(font(13.5, 600.0)).color(t.soft())).child(line);
    let row = touch("to-elsewhere", "Go to the tornado, severe thunderstorm and flash flood warnings elsewhere")
        .w_full()
        .justify_start()
        .px(12.0)
        .py(9.0)
        .gap(8.0)
        .radius(12.0)
        .border(1.5, t.tint(0.16))
        .press(t.tint(0.09));
    Some(row.on_press(|_: &mut State, tx: &mut Tx| tx.scroll_into_view(ELSEWHERE)).child(words).child(icon(parts::DOWN, t.soft())))
}

const ELSEWHERE: &str = "Elsewhere";

// ---- the list

/// Tornado, severe thunderstorm and flash flood warnings at the user's places and then elsewhere, then the rest.
pub fn list(s: &State) -> El {
    let (t, listed) = (s.theme, s.listed());
    let mut list = col().w_full().gap(6.0);
    let say = |note: String, color: Color| text(note).font(font(14.0, 480.0)).color(color).wrap().w_full().px(6.0).py(6.0);
    if let Some((note, doubtful)) = panel::trust_note(&listed, &jiff::Zoned::now()) {
        list = list.child(say(note, if doubtful { t.amber() } else { t.ink() }));
    }
    if s.forecast.on {
        list = list.child(say("This list is as of now. The forecast doesn\u{2019}t include warnings.".to_owned(), t.ink()));
    }
    let watched = s.watched();
    let parts = panel::sections(listed.alerts.iter().copied(), &watched);
    let personal = !parts.yours.is_empty() || listed.unchecked.is_some();
    list = list.children(elsewhere(s));
    if personal {
        list = list.child(sheets::title(t, "At your places"));
    }
    for yours in &parts.yours {
        list = list.child(one(s, yours.warning, Some(yours)));
    }
    if let Some(note) = &listed.unchecked {
        list = list.child(say(note.clone(), t.amber()));
    }
    if personal && !parts.urgent.is_empty() {
        list = list.child(sheets::title(t, ELSEWHERE));
    }
    for warning in &parts.urgent {
        list = list.child(one(s, warning, None));
    }
    if !parts.watches.is_empty() {
        let open = s.elsewhere_open;
        list = list.child(
            fold(t, "watches", rgb(t.warning(parts.watches[0].kind)), panel::watches_heading(&parts.watches, &watched), open)
                .on_press(move |s: &mut State| s.show_elsewhere(!open)),
        );
        for warning in parts.watches.iter().filter(|_| open) {
            list = list.child(one(s, warning, None));
        }
    }
    for (name, groups) in [("Other warnings on land", &parts.land), ("Other warnings at sea", &parts.sea)].into_iter().filter(|(_, groups)| !groups.is_empty())
    {
        list = list.child(sheets::title(t, name));
        for group in groups {
            let open = !group.is_long() || s.open_groups.iter().any(|e| e == group.event);
            if group.is_long() {
                let event = group.event.to_owned();
                list = list.child(
                    fold(t, group.event, rgb(t.warning(group.warnings[0].kind)), panel::group_heading(group), open)
                        .on_press(move |s: &mut State| s.show_group(&event, !open)),
                );
            }
            for warning in group.warnings.iter().filter(|_| open) {
                list = list.child(one(s, warning, None));
            }
        }
    }
    list.children(panel::left_out_note(&listed, !watched.is_empty()).map(|note| say(note, t.soft())))
}

fn fold(t: Theme, key: &str, color: Color, name: String, open: bool) -> El {
    touch(key, format!("{} {name}", if open { "Hide" } else { "Show" }))
        .w_full()
        .justify_start()
        .px(12.0)
        .gap(12.0)
        .radius(12.0)
        .fill(t.tint(0.04))
        .press(t.tint(0.09))
        .child(el().w(5.0).h(24.0).radius(2.5).fill(color))
        .child(text(name).font(font(15.0, 540.0)).color(t.ink()))
        .child(spacer())
        .child(icon(if open { parts::UP } else { parts::DOWN }, t.soft()))
}

/// A warning in the list: a block of colour if it stands out, and otherwise a plain row with a stripe.
fn one(s: &State, w: &Warning, yours: Option<&panel::Yours>) -> El {
    let (t, now) = (s.theme, jiff::Zoned::now());
    let (key, color) = (w.key.clone(), rgb(t.warning(w.kind)));
    let part = yours.map_or(w, |y| y.part);
    let left = panel::remaining(part, &now);
    let solid = w.kind.is_urgent();
    let (ink, soft) = if solid { (Color::srgb(DARK_WORDS), Color::srgb(DARK_WORDS).alpha(0.82)) } else { (t.ink(), t.soft()) };
    let head = row()
        .w_full()
        .gap(8.0)
        .items_center()
        .child(text(w.title()).font(font(16.0, 680.0)).color(ink).grow(1.0).shrink().min_w(0.0).wrap())
        .child(text(left.clone()).font(font(13.5, 580.0)).color(soft));
    let mut body = col().grow(1.0).shrink().min_w(0.0).gap(1.0).child(head);
    if let Some(yours) = yours {
        body = body.child(text(yours.places.clone()).font(font(14.0, 640.0)).color(ink).w_full().truncate());
    }
    body = body.child(text(part.areas.clone()).font(font(13.5, 500.0)).color(soft).w_full().truncate());
    let row = touch(
        format!("warning-{}", w.key),
        format!("{}{}, {}, {left}", w.title(), yours.map_or_else(String::new, |y| format!(" at {}", y.places)), part.areas),
    )
    .w_full()
    .min_h(58.0)
    .px(12.0)
    .py(8.0)
    .gap(12.0)
    .radius(12.0)
    .fill(if solid { color } else { t.tint(0.04) })
    .press(t.tint(0.1))
    .on_press(move |s: &mut State| s.select(&key));
    let stripe = (!solid).then(|| el().w(5.0).h(34.0).radius(2.5).fill(color));
    row.children(stripe).child(body)
}

/// One warning in full, with the way back to the list.
pub fn opened(s: &State, w: &Warning) -> El {
    let (t, now) = (s.theme, jiff::Zoned::now());
    let watched = s.watched();
    let parts = panel::sections(s.warnings.list.iter(), &watched);
    let yours = parts.yours.iter().find(|y| y.warning.key == w.key);
    let part = yours.map_or(w, |y| y.part);
    let color = rgb(t.warning(w.kind));
    let (fill, ink) = if w.kind.is_urgent() { (color, Color::srgb(DARK_WORDS)) } else { (color.alpha(0.2), t.ink()) };
    let head = col()
        .w_full()
        .child(text(w.title()).font(font(18.0, 720.0)).color(ink).wrap().w_full())
        .child(text(panel::remaining(part, &now)).font(font(13.5, 580.0)).color(ink.alpha(0.88)));
    let mut body = col().w_full().gap(8.0).child(row().w_full().px(14.0).py(10.0).radius(12.0).fill(fill).child(head));
    let words = |words: String, size: f32, weight: f32, color: Color| text(words).font(font(size, weight)).color(color).wrap().w_full().px(4.0);
    if let Some(yours) = yours {
        body = body.child(words(format!("Covers {}", yours.places), 15.0, 640.0, t.ink()));
    }
    if !w.tags.is_empty() {
        let tag = |tag: &String| text(tag.clone()).font(font(14.0, 580.0)).color(t.ink()).px(10.0).py(5.0).radius(8.0).fill(color.alpha(0.26));
        body = body.child(row().px(4.0).gap(6.0).flex_wrap().children(w.tags.iter().map(tag)));
    }
    for line in warnings::arrival_lines(s, w) {
        body = body.child(words(line, 14.5, 600.0, t.ink()));
    }
    let mut each: Vec<&Warning> = w.parts().iter().collect();
    each.sort_by_key(|p| *p != part);
    for part in each {
        body = body.child(words(part.areas.clone(), 14.5, 600.0, t.ink())).child(words(part.body.clone(), 15.0, 440.0, t.prose()));
    }
    body = body.children(warnings::map_note(s, w).map(|note| words(note.to_owned(), 13.5, 480.0, t.soft())));
    body.child(words(w.office.clone(), 13.5, 480.0, t.soft()))
}

/// How many are in the list, for its heading and for the way back to it.
pub fn how_many(s: &State) -> String {
    let count: usize = panel::counts(s.listed().alerts).iter().map(|c| c.1).sum();
    match count {
        0 => "Warnings".to_owned(),
        1 => "1 warning or watch".to_owned(),
        _ => format!("{count} warnings and watches"),
    }
}

pub fn back(t: Theme) -> El {
    touch("back-to-list", "Back to the list of warnings")
        .radius(TOUCH / 2.0)
        .press(t.tint(0.1))
        .on_press(|s: &mut State| s.selected = None)
        .child(icon(BACK, t.ink()))
}

/// Whether a warning that stands out covers a saved place.
pub fn is_at_a_place(s: &State) -> bool {
    let watched = s.watched();
    s.warnings.list.iter().any(|w| w.kind.is_urgent() && watched.iter().any(|place| w.covers(place)))
}

/// That a warning which stands out covers a saved place, across the top of the map until it's over.
pub fn at_a_place(s: &State, width: f32) -> Option<El> {
    let (t, watched) = (s.theme, s.watched());
    let parts = panel::sections(s.warnings.list.iter(), &watched);
    let yours = parts.yours.iter().find(|y| y.warning.kind.is_urgent())?;
    let (key, dark) = (yours.warning.key.clone(), Color::srgb(DARK_WORDS));
    let words = two_lines(
        text(yours.warning.title()).font(bar_font(14.5, 700.0)).color(dark),
        format!("{} \u{b7} {}", yours.places, panel::remaining(yours.part, &jiff::Zoned::now())),
        dark.alpha(0.85),
    );
    let bar = touch("at-a-place", format!("{} at {}. Read it", yours.warning.title(), yours.places))
        .w(width)
        .justify_start()
        .pl(14.0)
        .pr(6.0)
        .py(4.0)
        .gap(6.0)
        .on_press(move |s: &mut State| s.select(&key));
    let bar = bar.child(words.grow(1.0)).child(icon(parts::ONWARD, dark));
    Some(glass(t, bar).fill(rgb(t.warning(yours.warning.kind))).radius(14.0))
}
