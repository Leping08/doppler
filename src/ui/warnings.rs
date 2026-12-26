//! The warnings and watches in force: the button that counts them, and the list.

use super::*;
use crate::panel;

pub fn button(s: &State) -> El {
    let t = s.theme;
    let mut button = row()
        .key("warnings")
        .role("button")
        .h(34.0)
        .px(13.0)
        .gap(9.0)
        .items_center()
        .hover(t.tint(0.05))
        .press(t.tint(0.09))
        .focusable(true)
        .on_press(|s: &mut State| s.list_open = !s.list_open);
    let doubtful = s.warnings.link == Link::Offline || s.warnings.link == Link::Connecting && s.warnings.heard_ms.is_some() || s.warnings.incomplete;
    let (counts, words) = panel::button(&s.warnings, s.forecast.on);
    for (kind, count) in counts {
        button = button.child(row().gap(5.0).items_center().child(mark(kind)).child(text(count.to_string()).font(STRONG).color(t.ink())));
    }
    if !words.is_empty() {
        button = button.child(text(words).font(BODY).color(if doubtful { t.amber() } else { t.soft() }));
    }
    glass(t, button.label(panel::button_spoken(&s.warnings, s.forecast.on))).radius(17.0)
}

/// A dot for a warning, and a ring for a watch.
fn mark(kind: Kind) -> El {
    let color = rgb(kind.color());
    if kind.is_watch() { el().size(8.0, 8.0).radius(4.0).border(2.0, color) } else { dot(7.0, color) }
}

pub fn panel(s: &State) -> El {
    let t = s.theme;
    let mut list = col().key("list").w_full().shrink().min_h(0.0).padding(6.0).gap(1.0).scroll(ScrollSpec::default());
    // Never let a lost connection read as an all-clear.
    let since = s.warnings.heard_ms.map(|ms| match s.warnings.list.is_empty() {
        true => format!(" Last checked at {}. There may be new alerts since.", clock(ms)),
        false => format!(" These are from {} and may be out of date.", clock(ms)),
    });
    let note = match (s.warnings.link, since) {
        (Link::Connecting, None) => Some(("Loading warnings and watches".to_owned(), t.soft())),
        (Link::Connecting, Some(since)) => Some((format!("Checking for new alerts.{since}"), t.amber())),
        (Link::Offline, since) => {
            Some((format!("Can\u{2019}t reach the National Weather Service. Trying again.{}", since.unwrap_or_default()), t.amber()))
        }
        (Link::Live, _) if s.warnings.incomplete => {
            Some(("Doppler couldn\u{2019}t read some of the alerts in force, so this list is incomplete. Check weather.gov.".to_owned(), t.amber()))
        }
        (Link::Live, _) => panel::none_note(&s.warnings.list).map(|note| (note.to_owned(), t.soft())),
    };
    let say = |note: String, color: Color| text(note).font(BODY).color(color).wrap().w_full().padding(11.0);
    if let Some((note, color)) = note {
        list = list.child(say(note, color));
    }
    if s.forecast.on {
        list = list.child(say("This list is for now. The forecast doesn\u{2019}t include warnings.".to_owned(), t.ink()));
    }
    let watched = s.watched();
    let parts = panel::sections(&s.warnings.list, &watched);
    let is_open = |w: &Warning| Some(&w.key) == s.selected.as_ref();
    let unchecked = panel::unchecked_note(&s.warnings.list, &watched);
    let personal = !parts.yours.is_empty() || unchecked.is_some();
    if personal {
        list = list.child(heading(t, "Your places"));
    }
    for (warning, places) in &parts.yours {
        list = list.child(warning_row(s, warning, Some(places.as_str()), is_open(warning)));
    }
    if let Some(note) = unchecked {
        list = list.child(say(note, t.amber()));
    }
    if personal && !parts.warnings.is_empty() {
        list = list.child(heading(t, "Other warnings"));
    }
    for warning in &parts.warnings {
        list = list.child(warning_row(s, warning, None, is_open(warning)));
    }
    if !parts.watches.is_empty() {
        let open = s.elsewhere_open || parts.watches.iter().any(|w| is_open(w));
        list = list.child(watches_toggle(t, panel::watches_heading(&parts.watches, &watched), open));
        for warning in parts.watches.iter().filter(|_| open) {
            list = list.child(warning_row(s, warning, None, is_open(warning)));
        }
    }
    let panel = solid(glass(t, col().child(list))).key("warning-panel").w(PANEL_W).max_h(s.window[1] - 52.0 - dock_h(s) - 2.0 * MARGIN).clip_rounded(13.0);
    el().key("warning-place").absolute((s.window[0] - PANEL_W - MARGIN).max(0.0), 52.0).frame_motion(Anim::INSTANT).child(panel)
}

/// When the storm comes near each of the user's places.
fn arrivals(s: &State, w: &Warning) -> Option<El> {
    let (now, zone) = (jiff::Timestamp::now(), jiff::tz::TimeZone::system());
    let lines: Vec<String> = s.watched().iter().filter_map(|place| arrival_text(w, place, now, &zone, s.units)).collect();
    let line = |line: String| text(line).font(STRONG).color(s.theme.ink()).wrap().w_full();
    (!lines.is_empty()).then(|| col().w_full().pt(8.0).gap(4.0).children(lines.into_iter().map(line)))
}

/// Shows or hides the watches that aren't at the user's places: on a stormy day there are dozens.
fn watches_toggle(t: Theme, name: String, open: bool) -> El {
    row()
        .key("watches")
        .role("button")
        .label(format!("{} {name}", if open { "Hide" } else { "Show" }))
        .w_full()
        .h(34.0)
        .px(10.0)
        .items_center()
        .radius(9.0)
        .hover(t.tint(0.05))
        .focusable(true)
        .on_press(move |s: &mut State| s.show_elsewhere(!open))
        .child(text(name).font(STRONG).color(t.soft()))
        .child(spacer())
        .child(if open { chevron_up(t) } else { chevron(t) })
}

/// `places` names those of the user's that it covers.
fn warning_row(s: &State, w: &Warning, places: Option<&str>, open: bool) -> El {
    let t = s.theme;
    let key = w.key.clone();
    let color = rgb(w.kind.color());
    let head = row()
        .w_full()
        .gap(8.0)
        .items_center()
        .child(text(w.title()).font(STRONG).color(t.ink()).grow(1.0).truncate())
        .child(text(remaining(w)).font(SMALL).color(t.soft()));
    let mut body = col().grow(1.0).shrink().min_w(0.0).gap(3.0).child(head);
    if let Some(places) = places {
        body = body.child(text(places.to_owned()).font(NAMES).color(t.ink()).w_full().truncate());
    }
    let areas = text(w.areas.clone()).font(SMALL).color(t.soft()).w_full();
    body = body.child(if open { areas.wrap() } else { areas.truncate() });
    if open {
        if !w.tags.is_empty() {
            let mut tags = row().pt(6.0).gap(5.0).flex_wrap();
            for tag in &w.tags {
                tags = tags.child(text(tag.clone()).font(SMALL).color(if t == Theme::Light { t.ink() } else { color }).px(7.0).py(2.5).radius(6.0).fill(color.alpha(if t == Theme::Light { 0.24 } else { 0.13 })));
            }
            body = body.child(tags);
        }
        if let Some(arrivals) = arrivals(s, w) {
            body = body.child(arrivals);
        }
        body = body
            .child(text(w.body.clone()).font(TextStyle::new(12.0, 420.0).lh(18.0)).color(t.prose()).wrap().w_full().pt(7.0))
            .child(text(w.office.clone()).font(SMALL).color(t.soft()).pt(6.0));
    }
    row()
        .key(format!("warning-{}", w.key))
        .role("button")
        .label(format!("{}{}, {}, {}", w.title(), places.map_or_else(String::new, |p| format!(" at {p}")), w.areas, remaining(w)))
        .w_full()
        .px(10.0)
        .py(9.0)
        .gap(10.0)
        .radius(9.0)
        .fill(t.tint(if open { 0.06 } else { 0.0 }))
        .hover(t.tint(0.05))
        .focusable(true)
        .on_press(move |s: &mut State| if s.selected.as_ref() == Some(&key) { s.selected = None } else { s.select(&key) })
        .child(el().w(3.0).radius(1.5).fill(color))
        .child(body)
}

pub fn remaining(w: &Warning) -> String {
    let minutes = (w.expires.as_second() - jiff::Timestamp::now().as_second()).div_euclid(60);
    match minutes {
        ..0 => "Expired".to_owned(),
        0 => "Expiring".to_owned(),
        1..60 => format!("{minutes} min left"),
        _ => format!("Until {}", units::clock(w.expires, &jiff::Zoned::now())),
    }
}
