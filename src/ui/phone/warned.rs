//! Warnings on a phone: the button that counts them, the list, and one opened. Tornado, severe thunderstorm and flash flood
//! warnings are solid blocks of their colour in the list, and across the top of the map while one is at or near a place of the
//! user's. Those elsewhere are only counted there, in plain words, so that they don't look like the user's own.

use super::super::icons::{BACK, DOWN, ONWARD, UP, icon};
use super::parts::{touch, two_lines};
use super::*;
use crate::panel;

const DARK_WORDS: u32 = 0x0c1016;
const NEAR: &str = "Near your places";
const ELSEWHERE: &str = "Elsewhere";

/// A kind's name where there's little room for it.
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

/// The button for the list, in as many words as there's room for. While a warning at or near one of the user's places is across
/// the top, this counts the others.
pub fn button(s: &State, room: f32) -> Option<El> {
    let t = s.theme;
    let (listed, doubtful) = (s.listed(), is_doubtful(s));
    let (counts, words) = panel::button(&listed, s.forecast.on)?;
    let button = touch("warnings", panel::button_spoken(&listed, s.forecast.on)).px(14.0).gap(7.0).press(t.tint(0.09)).on_press(toggle_warnings);
    let plain = |words: String, color: Color| text(words).font(bar_font(14.0, 560.0)).color(color).truncate();
    let inside = if doubtful || counts.is_empty() {
        let words = if words.is_empty() { "Warnings".to_owned() } else { words };
        plain(words, if doubtful { t.amber() } else { t.ink() })
    } else if let Some((kind, others)) = others_nearby(s) {
        block(t, kind, format!("{others} more nearby"), 14.0)
    } else {
        plain(counted(s, &counts, room)?, t.ink())
    };
    Some(glass(t, button.child(inside)).radius(TOUCH / 2.0).shrink().min_w(0.0))
}

/// How many there are, by name if that fits. `None` when the one across the top is all there is.
pub fn counted(s: &State, counts: &[(Option<Kind>, usize)], room: f32) -> Option<String> {
    let total: usize = counts.iter().map(|(_, n)| n).sum();
    if is_close_by(s) {
        return (total > 1).then(|| format!("{} more", total - 1));
    }
    if is_all_elsewhere(s) {
        return Some(format!("{total} elsewhere"));
    }
    let watches: usize = counts.iter().filter(|(kind, _)| kind.is_some_and(Kind::is_watch)).map(|(_, n)| n).sum();
    if watches == 0 {
        return Some(if total == 1 { "1 warning".to_owned() } else { format!("{total} warnings") });
    }
    let all = counts.iter().map(|(kind, n)| named(*kind, *n)).collect::<Vec<_>>().join(", ");
    Some(if wide(&all, bar_font(14.0, 560.0).size) + 28.0 < room {
        all
    } else if watches == total {
        format!("{total} watches")
    } else {
        format!("{total} warnings and watches")
    })
}

/// The most serious of the warnings that stand out at or near the user's places, besides the one across the top, and how many of
/// them there are.
fn others_nearby(s: &State) -> Option<(Kind, usize)> {
    let watched = s.watched();
    let others: Vec<Kind> = close_by(s, &watched).iter().skip(1).map(|close| close.warning.kind).collect();
    Some((others.iter().copied().min()?, others.len()))
}

/// Whether it's known that nothing listed is at any of the user's places. Without places, or with some of the list missing, it isn't.
fn is_all_elsewhere(s: &State) -> bool {
    let (listed, watched) = (s.listed(), s.watched());
    let covers_one = |w: &&Warning| watched.iter().any(|place| w.covers(place));
    !watched.is_empty() && s.warnings.is_whole() && listed.unchecked.is_none() && !listed.alerts.iter().any(covers_one)
}

/// Words in a solid block of a warning's colour.
fn block(t: Theme, kind: Kind, words: String, size: f32) -> El {
    let words = text(words).font(TextStyle::new(size, 680.0).features("\"tnum\"")).color(Color::srgb(DARK_WORDS)).truncate();
    row().h(28.0).px(9.0).items_center().justify_center().radius(8.0).fill(rgb(t.warning(kind))).child(words)
}

/// Warnings that stand out and are elsewhere, counted at the top of the list, since those at the user's places come first in it
/// however mild they are. A press goes to them.
fn to_elsewhere(s: &State, far: &[&Warning]) -> El {
    let t = s.theme;
    let mut line = row().w_full().gap(6.0).items_center().flex_wrap();
    for (kind, n) in panel::counts(far.iter().copied()) {
        line = line.children(kind.map(|kind| block(t, kind, named(Some(kind), n), font(14.0, 0.0).size).h(28.0 * glass_now().words.min(1.4))));
    }
    let words = col().grow(1.0).shrink().min_w(0.0).gap(5.0).child(text(ELSEWHERE).font(font(13.5, 600.0)).color(t.soft())).child(line);
    let row = touch("to-elsewhere", "Go to the tornado, severe thunderstorm and flash flood warnings elsewhere")
        .w_full()
        .justify_start()
        .px(12.0)
        .py(9.0)
        .gap(8.0)
        .radius(12.0)
        .border(1.5, t.tint(0.16))
        .press(t.tint(0.09));
    row.on_press(|_: &mut State, tx: &mut Tx| tx.scroll_into_view(ELSEWHERE)).child(words).child(icon(DOWN, t.soft()))
}

// ---- the list

/// Every alert at the user's places, tornado, severe thunderstorm and flash flood warnings near them and then elsewhere, and the rest.
pub fn list(s: &State) -> El {
    let (t, listed, watched) = (s.theme, s.listed(), s.watched());
    let parts = panel::sections(listed.alerts.iter().copied(), &watched);
    let near = panel::nearby(&parts.urgent, &watched);
    let far: Vec<&Warning> = parts.urgent.iter().copied().filter(|w| near.iter().all(|near| near.warning.key != w.key)).collect();
    let trust = panel::trust_note(&listed, &jiff::Zoned::now()).map(|(words, doubtful)| note(words, if doubtful { t.amber() } else { t.ink() }));
    let ahead = s.forecast.on.then(|| note("This list is as of now. The forecast doesn\u{2019}t include warnings.".to_owned(), t.ink()));
    let left_out = panel::left_out_note(&listed, !watched.is_empty()).map(|words| note(words, t.soft()));
    let personal = !parts.yours.is_empty() || listed.unchecked.is_some();
    col()
        .w_full()
        .gap(6.0)
        .children(trust)
        .children(ahead)
        .children((!far.is_empty() && !(parts.yours.is_empty() && near.is_empty())).then(|| to_elsewhere(s, &far)))
        .children(personal.then(|| rows::title(t, "At your places")))
        .children(parts.yours.iter().map(|yours| warning_row(s, yours.warning, yours.part, Some(yours.places.clone()))))
        .children(listed.unchecked.clone().map(|words| note(words, t.amber())))
        .children((!near.is_empty()).then(|| rows::title(t, NEAR)))
        .children(near.iter().map(|near| warning_row(s, near.warning, near.warning, Some(near.whence(s.units)))))
        .children((!watched.is_empty() && !far.is_empty()).then(|| rows::title(t, ELSEWHERE)))
        .children(far.iter().map(|warning| warning_row(s, warning, warning, None)))
        .children(watches(s, &parts.watches, &watched))
        .children(other_warnings(s, "Other warnings on land", &parts.land))
        .children(other_warnings(s, "Other warnings at sea", &parts.sea))
        .children(left_out)
}

fn note(words: String, color: Color) -> El {
    text(words).font(font(14.0, 480.0)).color(color).wrap().w_full().px(6.0).py(6.0)
}

/// The watches away from the user's places, under a line that shows or hides them.
fn watches(s: &State, watches: &[&Warning], watched: &[Place]) -> Vec<El> {
    let Some(first) = watches.first() else { return Vec::new() };
    let (open, color) = (s.elsewhere_open, rgb(s.theme.warning(first.kind)));
    let name = panel::watches_heading(watches, watched);
    let fold = fold(s.theme, "watches", color, name, open).on_press(move |s: &mut State| s.show_elsewhere(!open));
    let shown = watches.iter().filter(|_| open).map(|warning| warning_row(s, warning, warning, None));
    std::iter::once(fold).chain(shown).collect()
}

/// Every group of the other warnings on land or at sea, under its heading.
fn other_warnings(s: &State, name: &'static str, groups: &[panel::Group]) -> Vec<El> {
    if groups.is_empty() {
        return Vec::new();
    }
    let groups = groups.iter().flat_map(|group| group_rows(s, group));
    std::iter::once(rows::title(s.theme, name)).chain(groups).collect()
}

/// The warnings of one name, which a long group keeps under a line that shows or hides them.
fn group_rows(s: &State, group: &panel::Group) -> Vec<El> {
    let open = !group.is_long() || s.open_groups.iter().any(|event| event == group.event);
    let fold = group.is_long().then(|| {
        let (event, color) = (group.event.to_owned(), rgb(s.theme.warning(group.warnings[0].kind)));
        fold(s.theme, group.event, color, panel::group_heading(group), open).on_press(move |s: &mut State| s.show_group(&event, !open))
    });
    let shown = group.warnings.iter().filter(|_| open).map(|warning| warning_row(s, warning, warning, None));
    fold.into_iter().chain(shown).collect()
}

/// A line that shows or hides a long group, whose press the caller gives.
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
        .child(icon(if open { UP } else { DOWN }, t.soft()))
}

/// A warning in the list: a block of colour if it stands out, and otherwise a plain row with a stripe. `part` is the part of it to
/// tell of, and `whence` the user's places it covers or how far it is from them.
fn warning_row(s: &State, w: &Warning, part: &Warning, whence: Option<String>) -> El {
    let (t, now) = (s.theme, jiff::Zoned::now());
    let (key, color) = (w.key.clone(), rgb(t.warning(w.kind)));
    let left = panel::remaining(part, &now);
    let spoken = [Some(w.title()), whence.clone(), Some(part.areas.clone()), Some(left.clone())].into_iter().flatten().collect::<Vec<_>>().join(", ");
    let solid = w.kind.is_urgent();
    let (ink, soft) = if solid { (Color::srgb(DARK_WORDS), Color::srgb(DARK_WORDS).alpha(0.82)) } else { (t.ink(), t.soft()) };
    let head = row()
        .w_full()
        .gap(8.0)
        .items_center()
        .child(text(w.title()).font(font(16.0, 680.0)).color(ink).grow(1.0).shrink().min_w(0.0).wrap())
        .child(text(left.clone()).font(font(13.5, 580.0)).color(soft));
    let mut body = col().grow(1.0).shrink().min_w(0.0).gap(1.0).child(head);
    body = body.children(whence.map(|whence| text(whence).font(font(14.0, 640.0)).color(ink).w_full().truncate()));
    body = body.child(text(part.areas.clone()).font(font(13.5, 500.0)).color(soft).w_full().truncate());
    let row = touch(format!("warning-{}", w.key), spoken)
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
    let part = yours.map_or(w, |yours| yours.part);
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
    for near in panel::nearby(&parts.urgent, &watched).iter().filter(|near| near.warning.key == w.key) {
        body = body.child(words(near.whence(s.units), 15.0, 640.0, t.ink()));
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

/// The way back from one warning to the list.
pub fn back(t: Theme) -> El {
    touch("back-to-list", "Back to the list of warnings")
        .radius(TOUCH / 2.0)
        .press(t.tint(0.1))
        .on_press(|s: &mut State| s.selected = None)
        .child(icon(BACK, t.ink()))
}

// ---- across the top of the map

/// A warning that stands out, at one of the user's places or near one.
struct Close<'a> {
    warning: &'a Warning,
    /// The part of it that's there, which has its own times.
    part: &'a Warning,
    /// The places it covers, or how far it is from the nearest.
    whence: String,
}

/// Those at the user's places, and then those near them.
fn close_by<'a>(s: &'a State, watched: &'a [Place]) -> Vec<Close<'a>> {
    let parts = panel::sections(s.warnings.list.iter(), watched);
    let near = panel::nearby(&parts.urgent, watched);
    let at_places = parts.yours.into_iter().filter(|yours| yours.warning.kind.is_urgent());
    let at_places = at_places.map(|yours| Close { warning: yours.warning, part: yours.part, whence: yours.places });
    at_places.chain(near.iter().map(|near| Close { warning: near.warning, part: near.warning, whence: near.whence(s.units) })).collect()
}

/// Whether a warning that stands out is at one of the user's places or near one.
pub fn is_close_by(s: &State) -> bool {
    !close_by(s, &s.watched()).is_empty()
}

/// The most pressing warning at the user's places, or else near them, across the top of the map until it's over.
pub fn across(s: &State, width: f32) -> Option<El> {
    let (t, watched, dark) = (s.theme, s.watched(), Color::srgb(DARK_WORDS));
    let Close { warning, part, whence } = close_by(s, &watched).into_iter().next()?;
    let (key, title) = (warning.key.clone(), warning.title());
    let words = two_lines(
        text(title.clone()).font(bar_font(14.5, 700.0)).color(dark),
        format!("{whence} \u{b7} {}", panel::remaining(part, &jiff::Zoned::now())),
        dark.alpha(0.85),
    );
    let bar = touch("close-by", format!("{title}, {whence}. Read it"))
        .w(width)
        .justify_start()
        .pl(14.0)
        .pr(6.0)
        .py(4.0)
        .gap(6.0)
        .on_press(move |s: &mut State| s.select(&key));
    let bar = bar.child(words.grow(1.0)).child(icon(ONWARD, dark));
    Some(glass(t, bar).fill(rgb(t.warning(warning.kind))).radius(14.0))
}
