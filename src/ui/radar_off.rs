//! What stands in for the radar's controls while it's switched off: the button that says so, and a bar about the clouds.

use super::*;
use crate::satellite::Status;

/// How tall the bar is with neither the radar nor the clouds on.
pub const BARE_H: f32 = 42.0;

/// In place of the radar's name. It's always in view over the live map, so that no rain there never reads as no rain.
pub fn button(s: &State) -> El {
    let t = s.theme;
    let ring = el().size(8.0, 8.0).radius(4.0).border(1.5, t.amber());
    let words = text("Radar off").font(TITLE).color(t.ink()).shrink().min_w(48.0).truncate();
    let button = row()
        .key("radar-off")
        .role("button")
        .label("The radar is off. Turn it on")
        .h(34.0)
        .px(13.0)
        .gap(9.0)
        .items_center()
        .hover(t.tint(0.05))
        .press(t.tint(0.09))
        .focusable(true)
        .on_press(State::show_radar);
    let mut button = button.child(ring).child(words);
    if !is_narrow(s) {
        button = button.child(el().w(1.0).h(13.0).fill(t.tint(0.12))).child(text("Turn on").font(STRONG).color(t.accent()));
    }
    // Like the radar's name, it gives way in a narrow window, so that the warnings never have to.
    glass(t, button).radius(17.0).shrink().min_w(0.0)
}

pub fn dock(s: &State) -> El {
    if s.layers.satellite { clouds(s) } else { bare(s) }
}

fn bare(s: &State) -> El {
    let t = s.theme;
    let words = text("Radar and clouds are off, so rain won\u{2019}t show").font(BODY).color(t.soft());
    let turn_on = |key: &'static str, name: &'static str| {
        row().key(key).role("button").label(name).h(26.0).px(11.0).items_center().radius(8.0).fill(t.tint(0.07)).hover(t.tint(0.05)).press(t.tint(0.09)).focusable(true).child(text(name).font(CONTROL).color(t.ink()))
    };
    row()
        .key("dock")
        .h(BARE_H)
        .pl(15.0)
        .pr(DOCK_PAD)
        .gap(8.0)
        .items_center()
        .child(words)
        .child(el().w(4.0))
        .child(turn_on("dock-radar", "Turn on radar").on_press(State::show_radar))
        .child(turn_on("dock-clouds", "Show clouds").on_press(|s: &mut State| s.show_clouds(s.layers.clouds)))
}

/// The clouds' hour, then which picture they are, what its colours mean and what to know about it.
fn clouds(s: &State) -> El {
    const GAP: f32 = 10.0;
    const TIME_W: f32 = 164.0;
    let track = DOCK_W - 2.0 * DOCK_PAD - playing::W - TIME_W - 2.0 * GAP;
    let hour = row().key("timeline").w_full().h(28.0).gap(GAP).items_center().child(playing::buttons(s)).child(dock::scrubber(s, track)).child(taken(s).w(TIME_W));
    let kinds = Clouds::ALL.into_iter().fold(segments(s.theme, "cloud-pictures", "Cloud picture"), |group, kind| group.child(satellite::choice(s, kind).px(8.0)));
    let (words, trouble) = satellite::about(s);
    let words = text(words).font(SMALL).color(if trouble { s.theme.amber() } else { s.theme.soft() }).wrap().grow(1.0).shrink().min_w(0.0).role("status");
    let about = row().w_full().h(34.0).gap(14.0).items_center().child(kinds).children(satellite::scale(s)).child(words);
    col().key("dock").role("group").label("Satellite clouds").w(DOCK_W).h(dock_h(s)).px(DOCK_PAD).pt(6.0).gap(3.0).child(hour).child(about)
}

/// When the picture on show was taken, and how long ago. Press it to return to the newest.
fn taken(s: &State) -> El {
    let Some(Status::Shown { ms, .. }) = s.satellite_status() else { return el() };
    /// The satellites' slowest pictures can be a little past 20 minutes old when the next comes.
    const OLD_SECONDS: i64 = 30 * 60;
    let age = (crate::recovery::now_ms() - ms).max(0) / 1000;
    let color = if s.at_newest() && age < OLD_SECONDS { s.theme.soft() } else { s.theme.amber() };
    dock::time_button(s, ms, ago(age), color, "picture")
}

/// Made-up clouds by themselves.
pub fn scene(s: &mut State, kind: Clouds) {
    crate::satellite::example_of(s, kind, false);
    s.layers.radar = false;
}
