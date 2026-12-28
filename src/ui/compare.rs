//! The map split in two: each half named over its own scale, the pointer in one marked in the other,
//! and both values under it in the dock.

use super::*;

pub const HEADER_W: f32 = LEGEND_W + 20.0;
/// Where a half's header is in it, as left, top, right and bottom.
pub const HEADER: [f32; 4] = [MARGIN, 54.0, MARGIN + HEADER_W, 134.0];

/// Where a half's header is in it.
pub fn header_at(s: &State, side: Side) -> [f32; 2] {
    if phone::is_on() { phone::header_at(s, side) } else { [HEADER[0], HEADER[1]] }
}

/// The map, whole or in two halves.
pub fn maps(s: &State) -> El {
    let layer = el().key("maps").absolute(0.0, 0.0).w_full().h_full();
    if !s.is_split() {
        // A run that has nothing for the time must never look like a dry forecast.
        let empty = forecast::is_shaded(s).then(|| forecast::shade(s, Side::Left));
        return layer.child(ground(s, Side::Left).children(empty));
    }
    let [w, _] = s.map_size();
    let half = |side: Side| {
        // The left half is the whole map's element, so splitting it doesn't start another.
        ground(s, side)
            .key(side.pick("ground", "ground-right"))
            .role("group")
            .label(name(s, side))
            .absolute(side.pick(0.0, w), 0.0)
            .w(w)
            .clip_rounded(0.0)
            .frame_motion(Anim::INSTANT)
            .transition(Transition::none())
            .children(s.forecast.on.then(|| forecast::shade(s, side)))
            .child(crosshair(s, side))
            .child(if s.forecast.on { forecast::header(s, side) } else { header(s, side) })
    };
    let line = el().w_full().h_full().fill(s.theme.tint(0.3));
    let divider = el().key("divider").absolute(w - 1.0, 0.0).w(2.0).h_full().fill(s.theme.surface()).inert().child(line);
    layer.children(Side::BOTH.map(half)).child(divider.frame_motion(Anim::INSTANT).transition(Transition::none()))
}

/// What a half is called aloud.
pub fn name(s: &State, side: Side) -> String {
    if s.forecast.on {
        return forecast::name(s, side);
    }
    format!("{} half, {}", side.pick("Left", "Right"), s.product_in(side).name())
}

/// A half's product, its scale, and whether its echoes are missing or late. The half in focus is
/// ringed, and a press moves the focus.
fn header(s: &State, side: Side) -> El {
    let (t, product, focused) = (s.theme, s.product_in(side), s.focus() == side);
    let value = if s.national { None } else { dock::probe(s, product).and_then(|p| p.value) };
    let mut words = col()
        .key("header")
        .role("radio")
        .checked(focused)
        .help("Choose this half\u{2019}s product in the bar below")
        .w(HEADER_W)
        .px(10.0)
        .pt(7.0)
        .pb(1.0)
        .hover(t.tint(0.05))
        .focusable(true)
        .on_press(move |s: &mut State| s.focus_on(side))
        .child(text(product.name()).font(STRONG).color(if focused { t.ink() } else { t.soft() }))
        .child(dock::legend(s, product, value));
    let late = lateness(s, side);
    let spoken = format!("{}{}", name(s, side), late.as_ref().map_or_else(String::new, |late| format!(". {late}")));
    if let Some(late) = late {
        words = words.child(text(late).font(SMALL).color(t.amber()).pb(6.0));
    }
    let surface = glass(t, words.label(spoken)).key("header-surface").radius(11.0);
    let surface = if focused { surface.border(1.5, t.accent()) } else { surface };
    let [left, top] = header_at(s, side);
    surface.absolute(left, top).on_pointer_move_local(|s: &mut State, _, _| s.forget_pointer())
}

/// Why a half shows no echoes, or older ones than the scan on show. The radar measures some
/// products a little after others.
pub fn lateness(s: &State, side: Side) -> Option<String> {
    if s.national {
        return None;
    }
    let Some(scan) = s.scan() else { return Some("Waiting for radar".to_owned()) };
    match s.sweep_in(side) {
        None if s.is_at_newest() => Some("Not in this scan yet".to_owned()),
        None => Some("Not in this scan".to_owned()),
        Some(sweep) if sweep.newest_ms < scan.start_ms => Some(format!("Still from {}", clock(sweep.newest_ms))),
        Some(_) => None,
    }
}

/// Marks in one half where the pointer is in the other.
fn crosshair(s: &State, side: Side) -> El {
    const REACH: f32 = 12.0;
    const GAP: f32 = 4.0;
    let (t, layer) = (s.theme, el().key("crosshair").inert());
    let Some([x, y]) = s.mirrored(side) else { return layer };
    let (near, far) = (REACH - GAP, REACH + GAP);
    let arms = format!("M{REACH} 1V{near}M{REACH} {far}V{end}M1 {REACH}H{near}M{far} {REACH}H{end}", end = 2.0 * REACH - 1.0);
    let cross = Shape::new().stroke_svg(&arms, 3.6, LineCap::Round, t.surface().alpha(0.8)).stroke_svg(&arms, 1.6, LineCap::Round, t.ink());
    let cross = canvas(cross).size(2.0 * REACH, 2.0 * REACH);
    layer.absolute(x - REACH, y - REACH).frame_motion(Anim::INSTANT).transition(Transition::none()).child(cross)
}

/// Which half the products beside it belong to. A press goes to the other.
pub fn focus_button(s: &State) -> El {
    let (t, side) = (s.theme, s.focus());
    let pane = |x: f32, on: bool| ([x, 1.5, 6.5, 11.0], if on { t.accent() } else { t.tint(0.2) });
    let mut icon = Shape::new();
    for (rect, color) in [pane(0.5, side == Side::Left), pane(9.0, side == Side::Right)] {
        icon = icon.rounded_rect(rect, 1.5, color);
    }
    row()
        .key("focus")
        .role("button")
        .label(format!("Products are for the {} half. Switch to the {} half", side.word(), side.across().word()))
        .help("Switch halves")
        .size(30.0, 28.0)
        .mr(4.0)
        .items_center()
        .justify_center()
        .radius(8.0)
        .hover(t.tint(0.06))
        .press(t.tint(0.1))
        .focusable(true)
        .on_press(move |s: &mut State| s.focus_on(side.across()))
        .child(canvas(icon).size(16.0, 14.0))
}

/// The value in each half under the pointer, left first, and where that is.
pub fn readout(s: &State) -> El {
    let t = s.theme;
    let probes = Side::BOTH.map(|side| dock::probe(s, s.product_in(side)).filter(|_| !s.national));
    let value = |side: Side| {
        let product = s.product_in(side);
        match (&probes[side as usize], s.sweep_in(side)) {
            (Some(p), _) => p.value.map_or_else(|| "No echo".to_owned(), |v| product.format(v, s.units)),
            (None, None) => "No data".to_owned(),
            (None, Some(_)) => product.unit(s.units).to_owned(),
        }
    };
    let both = Side::BOTH.map(value).join(" \u{b7} ");
    let unsure = dock::is_motion_unknown(s);
    let detail = match probes.iter().flatten().next() {
        Some(_) if unsure => dock::about(s, Product::StormRelative),
        Some(p) => dock::whereabouts(s, p),
        None if s.scan().is_none() => "Waiting for radar".to_owned(),
        // The motion taken off is worth knowing whichever half it's in.
        None if s.products().contains(&Product::StormRelative) => dock::about(s, Product::StormRelative),
        None => dock::about(s, s.product),
    };
    col()
        .key("readout")
        .w(190.0)
        .gap(1.0)
        .child(text(both).font(VALUE).color(t.ink()))
        .child(text(detail).font(SMALL).color(if unsure { t.amber() } else { t.soft() }).w_full().truncate())
}

// ---- states for headless snapshots

/// The made-up storm in both halves, with the pointer over it on the left.
pub fn scene(s: &mut State) {
    scenes::example_rotation(s);
    (s.product, s.rotation) = (Product::Reflectivity, None);
    s.toggle_compare();
    s.enter(Side::Left);
    s.pointer = Some([300.0, 420.0]);
}

/// Velocity that hasn't come yet, with the focus on it.
pub fn scene_late(s: &mut State) {
    let mut scan = rotation::example(rotation::Spot { ground_m: 62_000.0, bearing: 228.0 }, jiff::Timestamp::now().as_millisecond());
    scan.sweeps[Moment::Velocity as usize] = None;
    s.show_example(scan, geo::Camera::around(s.site.at, 120_000.0, [1280.0, 820.0]));
    s.toggle_compare();
    s.focus_on(Side::Right);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_half_says_when_its_product_is_missing_or_from_the_scan_before() {
        const NOW: i64 = 1_700_000_000_000;
        let mut s = State::new();
        s.toggle_compare();
        assert_eq!(lateness(&s, Side::Left).unwrap(), "Waiting for radar");

        let mut scan = rotation::example(rotation::Spot { ground_m: 62_000.0, bearing: 228.0 }, NOW);
        let velocity = scan.sweeps[Moment::Velocity as usize].take();
        s.show_example(scan.clone(), s.camera);
        assert_eq!(lateness(&s, Side::Left), None);
        assert_eq!(lateness(&s, Side::Right).unwrap(), "Not in this scan yet");
        s.focus_on(Side::Right);
        assert!(s.scan().is_some() && s.sweep().is_none(), "the time on show doesn't depend on the focus");

        scan.sweeps[Moment::Velocity as usize] = velocity;
        scan.start_ms = NOW + 60_000;
        scan.id.0 -= 1;
        s.show_example(scan, s.camera);
        s.playback.at = Some(NOW + 60_000);
        assert_eq!(lateness(&s, Side::Right).unwrap(), format!("Still from {}", clock(NOW)));
    }
}
