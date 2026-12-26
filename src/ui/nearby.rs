//! The radars that see the middle of the view, while the user steps through them.

use super::*;
use crate::nearby::{Nearby, Radar};

/// A ring on the ground the card is about.
pub fn spot(s: &State) -> El {
    const SIZE: f32 = 14.0;
    let layer = el().key("nearby-spot").inert();
    let Some(nearby) = s.nearby_card() else { return layer };
    let [x, y] = s.camera.project(nearby.ground, s.size);
    let ring = el().size(SIZE, SIZE).radius(SIZE / 2.0).border(2.0, s.theme.ink()).outline(1.5, 0.0, s.theme.surface().alpha(0.7));
    layer.absolute((x - SIZE / 2.0).round(), (y - SIZE / 2.0).round()).frame_motion(Anim::INSTANT).child(ring)
}

pub fn card(s: &State, nearby: &Nearby) -> El {
    const ROW_H: f32 = 30.0;
    const HEAD_H: f32 = 42.0;
    const PAD: f32 = 6.0;
    let t = s.theme;
    let height = HEAD_H + nearby.radars.len() as f32 * ROW_H + 2.0 * PAD;
    let head = col()
        .h(HEAD_H)
        .px(10.0)
        .justify_center()
        .child(text("Radars that see this spot").font(STRONG).color(t.ink()))
        .child(text("Distance, and the lowest beam above sea level").font(SMALL).color(t.soft()));
    let rows = nearby.radars.iter().fold(col().w_full().padding(PAD).child(head), |rows, r| rows.child(radar_row(s, r).h(ROW_H)));
    let panel = glass(t, rows.role("radiogroup").label("Radars that see this spot"))
        .on_drag(|_: &mut State, _, _| {})
        .on_pointer_move_local(|s: &mut State, _, _| {
            (s.pointer, s.hovered_site) = (None, None);
            s.hold_nearby_card();
        })
        .key("nearby-card")
        .w(PANEL_W)
        .clip_rounded(13.0);
    let top = above_dock(s, height + notes_h(s));
    // Beside a panel that's open, where it would cover some of that.
    let left = match (s.layers_open, s.places_open) {
        (true, _) => s.lead + LAYERS_W + 8.0,
        (_, true) => s.lead + PANEL_W + 8.0,
        _ => MARGIN,
    };
    el().key("nearby-place").absolute(left, top).frame_motion(Anim::INSTANT).child(panel)
}

fn radar_row(s: &State, radar: &Radar) -> El {
    let (t, site, on) = (s.theme, radar.site, std::ptr::eq(radar.site, s.site));
    let detail = format!("{} \u{b7} about {}", s.units.rough_distance(radar.metres), s.units.height(radar.beam_m));
    row()
        .key(format!("nearby-{}", site.id))
        .role("radio")
        .label(format!("{} {}{}, {detail}", site.name, site.id, if site.is_airport() { ", airport radar" } else { "" }))
        .checked(on)
        .w_full()
        .px(10.0)
        .gap(8.0)
        .items_center()
        .radius(8.0)
        .fill(t.tint(if on { 0.08 } else { 0.0 }))
        .hover(t.tint(0.05))
        .focusable(true)
        .on_press(move |s: &mut State| s.show_from(site))
        .child(dot(6.0, if on { t.accent() } else { t.tint(0.0) }))
        .child(text(site.name).font(STRONG).color(t.ink()).shrink().truncate())
        .child(text(site.id).font(SMALL).color(t.soft()))
        .child(spacer())
        .child(text(detail).font(SMALL).color(t.soft()))
}
