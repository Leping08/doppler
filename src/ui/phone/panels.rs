//! What a tool on the map has to show: the slice of a storm, the air above a spot, the radars that see it, and the way to be done
//! with a tool. On the Mac these are panels beside the map; here they rise from the bottom like everything else.

use super::*;

/// Whether one of the tools has the map's taps.
pub fn uses_tool(s: &State) -> bool {
    s.measure.is_some() || s.metering().is_some() || s.sectioning().is_some() || s.soundings.on.is_some() || s.is_picking() || s.is_picking_week()
}

/// The slice, once its line has both ends, unless a finger is still drawing it.
fn is_sliced(s: &State) -> bool {
    s.sectioning().is_some_and(|section| section.line.from.is_some() && section.line.to.is_some() && section.line.grip.is_none())
}

fn is_sounded(s: &State) -> bool {
    s.soundings.on.as_ref().is_some_and(|on| on.at.is_some())
}

/// Whether one of these is open, or would be with nothing over it.
pub fn is_open(s: &State) -> bool {
    is_sliced(s) || is_sounded(s) || s.nearby_card().is_some()
}

/// What a tool has found, in a sheet.
pub fn open(s: &State) -> Option<El> {
    if is_sliced(s) {
        return section_sheet(s);
    }
    if is_sounded(s) {
        return Some(sheets::shut_by(s, "The air above a spot", None, sounding(s), State::close_sounding));
    }
    let nearby = s.nearby_card()?;
    let rows = nearby.radars.iter().map(|radar| {
        let (site, on) = (radar.site, std::ptr::eq(radar.site, s.site));
        let name = format!("{}{}", site.name, if site.is_airport() { ", airport radar" } else { "" });
        let about = format!("{} away, sees from about {} up", s.units.rough_distance(radar.metres), s.units.height(radar.beam_m));
        sheets::choice(s.theme, name, Some(about), on, true).on_press(move |s: &mut State| s.show_from(site))
    });
    Some(sheets::shut_by(s, "Radars that see this spot", None, sheets::group(s.theme).children(rows), State::close_nearby_card))
}

/// How wide what's in a sheet is.
pub fn inner(s: &State) -> f32 {
    if is_sideways(s) { sheets::SIDE_W } else { s.window[0] }.min(560.0) - 28.0
}

// ---- the slice

fn section_sheet(s: &State) -> Option<El> {
    let (t, w) = (s.theme, inner(s));
    let plot = [w - section::heights_w(), (s.window[1] * 0.23).clamp(130.0, 220.0).floor()];
    let slice = s.slice(plot.map(|side| side as usize))?;
    let toward = s.section_ends().map_or("", |(from, to)| geo::compass(geo::distance_bearing(from, to).1));
    let found = match s.sectioning().and_then(|section| section.hover) {
        Some(at) => section::pointed(s, &slice, at),
        None => format!("A to B is {} {toward}. Slide a finger over the picture to read it", s.units.distance(slice.length_m)),
    };
    let say = |words: String, color: Color| text(words).font(font(14.0, 480.0)).color(color).wrap().w_full();
    let mut body = col().w_full().px(2.0).gap(4.0);
    body = body.child(say(found, t.ink()).role("status").min_h(20.0)).child(section::picture(s, &slice, plot));
    for (note, color) in section::notes(s, &slice) {
        body = body.child(say(note, color));
    }
    // The bar that has this is under the sheet.
    let shows = (!is_sideways(s)).then(|| el().pt(4.0).child(row().child(parts::shows(s))));
    let name = format!("{} from the side", s.product.name());
    Some(sheets::shut_by(s, name, None, body.children(shows), |s| s.section = None))
}

// ---- the air above a spot

fn sounding(s: &State) -> El {
    let (t, w, now) = (s.theme, inner(s), jiff::Zoned::now());
    let mut body = col().w_full().px(2.0).gap(3.0);
    if !is_sideways(s) {
        body = body.child(timeline::timeline(s, w));
    }
    let near = s.soundings.on.as_ref().and_then(|on| on.at).map_or_else(String::new, forecast::whereabouts);
    body = body.child(text(near).font(font(15.0, 620.0)).color(t.ink()).wrap().w_full());
    for (words, _, color, key) in sounding::says(s, &now) {
        body = body.child(text(words).key(key).role("status").font(font(13.5, 480.0)).color(color).wrap().w_full());
    }
    let Some(shown) = s.soundings.on.as_ref().and_then(|on| on.shown.as_ref()) else { return body };
    let tall = (s.window[1] * 0.3).clamp(200.0, 300.0).floor();
    body.child(el().h(4.0)).children(sounding::parts(s, shown, [w, tall]))
}

// ---- done with a tool

/// What to tap next and, for as long as a tool has the map's taps, the way out of it.
pub fn asks(s: &State) -> Option<El> {
    let t = s.theme;
    let notice = s.notice();
    if !uses_tool(s) || is_open(s) {
        return notice.map(|notice| notice_pill(s, notice));
    }
    let done = touch("done", "Put the tool away")
        .px(16.0)
        .radius(TOUCH / 2.0)
        .fill(t.tint(0.1))
        .press(t.tint(0.1))
        .on_press(put_away)
        .child(text(if s.is_picking() || s.is_picking_week() { "Cancel" } else { "Done" }).font(bar_font(14.5, 620.0)).color(t.ink()));
    let words = text(notice.unwrap_or(tool_name(s))).font(bar_font(14.5, 520.0)).color(t.ink()).wrap().shrink().min_w(0.0);
    let bar = row().role("status").pl(16.0).gap(12.0).min_h(TOUCH).max_w((s.window[0] - 2.0 * EDGE).min(440.0)).items_center().child(words).child(done);
    let left = if is_sideways(s) { tabs::RAIL_W + glass_now().pads[3] } else { 0.0 };
    let place = row().key("asks").absolute(left, clear_top(s) + 2.0).w(s.window[0] - left).justify_center();
    Some(place.child(solid(glass(t, bar)).radius(TOUCH / 2.0)))
}

fn tool_name(s: &State) -> &'static str {
    if s.is_picking() {
        "Add a place"
    } else if s.is_picking_week() {
        "Next 7 days"
    } else if s.metering().is_some() {
        "Rotation"
    } else if s.measure.is_some() {
        "Measuring"
    } else if s.sectioning().is_some() {
        "Cross-section"
    } else {
        "Sounding"
    }
}

/// Is done with whichever tool has the map's taps.
fn put_away(s: &mut State) {
    let picking = s.is_picking();
    let open = s.open;
    s.close_week();
    s.end_tools();
    s.pointer = None;
    // Back to the places, where the picking began.
    s.open = open.filter(|_| picking);
}
