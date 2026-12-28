//! The radar search: the field, the radars it finds, and the way to another that covers the same spot.

use super::*;
use crate::picker::Picker;

pub fn panel(s: &State, picker: &Picker, cx: &Cx<State>) -> El {
    let t = s.theme;
    let field = search(t, picker, TextStyle::new(14.5, 450.0), "Find a radar by city or ID").w_full().px(14.0).py(12.0);
    let mut rows = col().w_full().padding(6.0).gap(1.0);
    let found = s.matches();
    if found.is_empty() {
        rows = rows.child(text("No radar by that name").font(BODY).color(t.soft()).px(10.0).py(9.0));
    }
    for (i, site) in found.into_iter().enumerate() {
        rows = rows.child(site_row(s, site, i == picker.index));
    }
    let another = s.can(Command::NextRadar);
    let next = row()
        .key("next-radar")
        .role("button")
        .label("See this spot from another radar")
        .w_full()
        .h(38.0)
        .px(16.0)
        .items_center()
        .hover(t.tint(0.05))
        .focusable(true)
        .on_press(|s: &mut State, tx: &mut Tx| {
            s.picker = None;
            s.run(Command::NextRadar, tx);
        })
        .child(text("See this spot from another radar").font(STRONG).color(t.ink()));
    let panel = glass(t, col().w(PANEL_W).child(field).child(rule(t)).child(rows).children(another.then(|| rule(t))).children(another.then_some(next)))
        .key("picker")
        .clip_rounded(13.0);
    // Under the radar's button, or without one, in place of the panel it opens from.
    let left = if top_bar::names_radar(s) { top_bar::site_at(cx) } else { beside_list(s) - PANEL_W };
    el().key("picker-layer")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .on_press(|s: &mut State| s.picker = None)
        .child(panel.absolute(left, 52.0).on_press(|_: &mut State| {}))
}

/// Where the search is typed. The caller says how large it is.
pub fn search(t: Theme, picker: &Picker, font: TextStyle, hint: &'static str) -> El {
    text_input(&picker.query, font)
        .key("search")
        .label("Find a radar")
        .placeholder(hint, t.soft())
        .color(t.ink())
        .on_edit(|s: &mut State| &mut s.picker.get_or_insert_default().query)
        .on_key(|s: &mut State, e, _: &mut Tx| s.on_picker_key(e))
}

fn site_row(s: &State, site: &'static Site, highlighted: bool) -> El {
    let t = s.theme;
    let away = s.units.rough_distance(geo::distance_bearing(s.camera.center, site.at).0);
    row()
        .key(format!("site-{}", site.id))
        .role("option")
        .label(format!("{} {}{}", site.id, site.name, if site.is_airport() { ", airport radar" } else { "" }))
        .w_full()
        .h(34.0)
        .px(10.0)
        .gap(8.0)
        .items_center()
        .radius(8.0)
        .fill(t.tint(if highlighted { 0.08 } else { 0.0 }))
        .hover(t.tint(0.05))
        .on_press(move |s: &mut State| s.open_site(site))
        .child(text(site.name).font(STRONG).color(t.ink()))
        .child(text(if site.is_airport() { format!("{} \u{b7} Airport", site.id) } else { site.id.to_owned() }).font(SMALL).color(t.soft()))
        .child(spacer())
        .child(text(away).font(SMALL).color(t.soft()))
}
