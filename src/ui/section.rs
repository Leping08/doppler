//! The cross-section: its line on the map, and the panel that shows the slice.

use super::*;
use crate::section::{Echo, SHORTEST_M, Section, Slice};
use crate::sweep::{Scan, Sweep, same_tilt};

const MOST_W: f32 = 640.0;
/// Its width where a wider one would hide the middle of the line.
const NARROW_W: f32 = 440.0;
const PAD: f32 = 12.0;
/// Room for the heights left of the picture, before it grows.
const HEIGHTS_W: f32 = 58.0;
const TITLE_H: f32 = 22.0;
const DISTANCES_H: f32 = 22.0;
const NOTE_H: f32 = 16.0;
const BADGE: f32 = 18.0;
/// Points along the line, from A to B, that it's drawn and kept clear by.
const STEPS: usize = 48;

/// Room for the heights left of the picture.
pub fn heights_w() -> f32 {
    HEIGHTS_W * grown()
}

fn blue(t: Theme) -> Color {
    rgb(t.paint().measure.map(|c| (c * 255.0) as u8))
}

/// An end's letter, the same on the map and the panel.
fn badge(t: Theme, letter: &'static str) -> El {
    let ink = if t == Theme::Light { 0xffffff } else { 0x0b0e14 };
    row()
        .size(BADGE, BADGE)
        .radius(BADGE / 2.0)
        .items_center()
        .justify_center()
        .fill(blue(t))
        .outline(2.0, 0.0, t.surface())
        .child(text(letter).font(TextStyle::new(11.5, 700.0)).color(Color::srgb(ink)))
}

/// The line on the map, as points of it.
fn points(s: &State) -> Vec<[f32; 2]> {
    let Some((from, to)) = s.section_ends() else { return Vec::new() };
    let (metres, bearing) = geo::distance_bearing(from, to);
    let along = |i: usize| geo::destination(from, metres * i as f64 / STEPS as f64, bearing);
    (0..=STEPS).map(|i| s.camera.project(along(i), s.size)).collect()
}

/// The same line in the window's own coordinates: the half in focus's, while the map is split.
fn in_window(s: &State) -> Vec<[f32; 2]> {
    let across = if s.is_split() { s.focus().pick(0.0, s.size[0]) } else { 0.0 };
    points(s).into_iter().map(|[x, y]| [x + across, y]).collect()
}

/// The part of a segment inside a rectangle. Close in, the rest runs on for miles.
pub fn clip([a, b]: [[f32; 2]; 2], rect: [f32; 4]) -> Option<[[f32; 2]; 2]> {
    let d = [b[0] - a[0], b[1] - a[1]];
    let (mut start, mut end) = (0.0f32, 1.0f32);
    for i in 0..2 {
        let (lo, hi) = (rect[i] - a[i], rect[i + 2] - a[i]);
        if d[i] == 0.0 {
            if lo > 0.0 || hi < 0.0 {
                return None;
            }
            continue;
        }
        let (t0, t1) = (lo / d[i], hi / d[i]);
        (start, end) = (start.max(t0.min(t1)), end.min(t0.max(t1)));
    }
    let at = |t: f32| [a[0] + d[0] * t, a[1] + d[1] * t];
    (start < end).then(|| [at(start), at(end)])
}

/// The slice's line across the map, with its ends lettered and the spot being pointed at marked.
pub fn line(s: &State) -> El {
    let t = s.theme;
    let mut layer = over_map("section-line");
    let Some(section) = s.sectioning() else { return layer };
    let place = |[x, y]: [f32; 2], size: f32, mark: El| mark.absolute(x - size / 2.0, y - size / 2.0).frame_motion(Anim::INSTANT);
    let points = points(s);
    if points.is_empty() {
        let from = section.line.from.map(|from| s.camera.project(from, s.size));
        return layer.children(from.map(|at| place(at, BADGE, badge(t, "A").key("section-a"))));
    }
    let view = [-8.0, -8.0, s.size[0] + 8.0, s.size[1] + 8.0];
    let pieces: Vec<[[f32; 2]; 2]> = points.windows(2).filter_map(|w| clip([w[0], w[1]], view)).collect();
    let mut shape = Shape::new();
    for (width, color) in [(5.0, t.surface()), (2.4, blue(t))] {
        for [a, b] in &pieces {
            shape = shape.line(*a, *b, width, LineCap::Round, color);
        }
    }
    layer = layer.child(canvas(shape).key("section-stroke").absolute(0.0, 0.0).w_full().h_full().frame_motion(Anim::INSTANT));
    if let (Some([along, _]), Some((from, to))) = (section.hover, s.section_ends()) {
        let (metres, bearing) = geo::distance_bearing(from, to);
        let at = s.camera.project(geo::destination(from, metres * along as f64, bearing), s.size);
        layer = layer.child(place(at, 11.0, dot(11.0, t.ink()).outline(2.5, 0.0, t.surface()).key("section-spot")));
    }
    layer.child(place(points[0], BADGE, badge(t, "A").key("section-a"))).child(place(points[STEPS], BADGE, badge(t, "B").key("section-b")))
}

/// Round distances short of `reach_m`, at most `most` of them, in whatever unit `write` uses.
fn ticks(reach_m: f64, most: f64, write: impl Fn(f64) -> String) -> Vec<f64> {
    const FAR_M: f64 = 1e8;
    let number: String = write(FAR_M).chars().filter(|c| c.is_ascii_digit() || *c == '.').collect();
    let per_metre = number.parse().unwrap_or(FAR_M) / FAR_M;
    let least = reach_m * per_metre / most;
    let power = 10f64.powf(least.log10().floor());
    let step = [1.0, 2.0, 5.0].map(|n| n * power).into_iter().find(|&step| step >= least).unwrap_or(10.0 * power);
    (1..).map(|i| i as f64 * step / per_metre).take_while(|&m| m < reach_m).collect()
}

/// Where in `clear` a panel goes: which of its places, and that one's left, top and width. It stays
/// at `now` until it would cover some of the line, and then goes where it covers least, the middle
/// above all. It narrows only when that uncovers more of the middle. At the bottom it may go as far right as `low_right`.
fn settle(clear: [f32; 4], low_right: f32, h: f32, line: &[[f32; 2]], now: usize) -> (usize, [f32; 3]) {
    const MIDDLE: u32 = 100;
    let [left, top, right, bottom] = clear;
    let widest = (right - left).clamp(300.0, MOST_W).floor();
    let mut places: Vec<[f32; 3]> = Vec::new();
    for w in [widest, NARROW_W.min(widest)] {
        let across = |right: f32| [(left + right - w) / 2.0, left, right - w].map(|x| x.max(left));
        places.extend(across(low_right).into_iter().zip(across(right)).flat_map(|(low, high)| [[low, (bottom - h).max(top), w], [high, top, w]]));
    }
    let quarter = line.len() / 4;
    let covered = |i: usize| {
        let [x, y, w] = places[i];
        let inside = line.iter().enumerate().filter(|(_, p)| (x..x + w).contains(&p[0]) && (y..y + h).contains(&p[1]));
        inside.map(|(i, _)| if (quarter..line.len() - quarter).contains(&i) { MIDDLE } else { 1 }).sum::<u32>()
    };
    let wide = places.len() / 2;
    let least = |range: std::ops::Range<usize>| {
        range.clone().contains(&now).then_some(now).into_iter().chain(range).min_by_key(|&i| covered(i)).expect("there are places")
    };
    let (full, narrow) = (least(0..wide), least(wide..places.len()));
    let best = if covered(full) / MIDDLE > covered(narrow) / MIDDLE { narrow } else { full };
    (best, places[best])
}

/// What the bars, the panels at the sides and the layers' notes leave clear for a panel `h` tall, and how far right it may go at
/// the bottom.
fn left_clear(s: &State, h: f32) -> ([f32; 4], f32) {
    let left = sun::right(s).map_or_else(|| side::corner(s, NARROW_W).unwrap_or(MARGIN), |card| card + MARGIN);
    let right = if beside_panels(s) - left > 420.0 { beside_panels(s) } else { beside_list(s) };
    let bottom = s.window[1] - dock_h(s) - 2.0 * MARGIN;
    // Layers' notes keep their corner unless there's room beside them.
    let foot = |right: f32| if right - left < MOST_W + 2.0 * NOTES_W { bottom - notes_h(s) } else { bottom };
    // With nothing open beside the buttons, there may be room under them.
    let edge = s.window[0] - MARGIN;
    let is_under = !phone::is_on() && panels_from(s).is_none() && foot(edge) - h > side::room(s)[3];
    let low_right = if is_under { edge } else { right };
    ([left, clear_top(s), right, foot(low_right)], low_right)
}

/// The slice, once the line has both its ends.
pub fn panel(s: &State) -> Option<El> {
    let t = s.theme;
    let section = s.sectioning()?;
    let (from, to) = section.line.from.zip(section.line.to)?;
    // The hand moves a little in a click: that isn't yet a line.
    if section.line.grip.is_some() && geo::distance_bearing(from, to).0 < SHORTEST_M {
        return None;
    }
    let tall = (s.window[1] * 0.25).clamp(124.0, 220.0).floor();
    // Placed with room for the usual notes, so that one coming or going doesn't move it.
    let around = 2.0 * PAD + TITLE_H + 6.0 + DISTANCES_H + 4.0;
    let usual = around + tall + 3.0 * NOTE_H;
    let (clear, low_right) = left_clear(s, usual);
    let (place, [x, y, w]) = settle(clear, low_right, usual, &in_window(s), section.place.get());
    section.place.set(place);
    let plot = [w - 2.0 * PAD - HEIGHTS_W, tall];
    let slice = s.slice(plot.map(|side| side as usize))?;
    let notes = notes(s, &slice);
    let h = around + tall + notes.len() as f32 * NOTE_H;
    // Against the dock or the top bar, whichever it's beside.
    let y = if y > clear[1] { clear[3] - h } else { y };

    let mut words = col().w_full().pt(4.0);
    for (note, color) in notes {
        words = words.child(text(note).font(sized(SMALL)).color(color).h(NOTE_H).w_full().truncate());
    }
    let body = col().w(w).h(h).padding(PAD).child(title(s, &slice, w)).child(picture(s, &slice, plot)).child(words);
    let surface = solid(glass(t, body)).key("section-panel").on_wheel(|_: &mut State, _, _| true);
    Some(el().key("section-place").absolute(x.round(), y.round()).frame_motion(Anim::INSTANT).child(surface))
}

/// The product, and what's under the pointer, or else how far and which way B is.
fn title(s: &State, slice: &Slice, w: f32) -> El {
    let t = s.theme;
    let toward = s.section_ends().map_or("", |(from, to)| geo::compass(geo::distance_bearing(from, to).1));
    let (detail, font, color) = match s.sectioning().and_then(|c| c.hover) {
        Some(at) => (pointed(s, slice, at), CLOCK, t.ink()),
        None => (format!("A to B is {} {toward}", s.units.distance(slice.length_m)), SMALL, t.soft()),
    };
    row()
        .w_full()
        .h(TITLE_H)
        .gap(10.0)
        .items_center()
        .child(text(if w > NARROW_W { s.product.name() } else { s.product.short_name() }).font(sized(TITLE)).color(t.ink()))
        .child(spacer())
        .child(text(detail).role("status").font(font).color(color))
        .child(close_button(t))
}

fn close_button(t: Theme) -> El {
    let cross = Shape::new().stroke(vec![[1.5, 1.5], [8.5, 8.5]], 1.4, t.soft()).stroke(vec![[8.5, 1.5], [1.5, 8.5]], 1.4, t.soft());
    row()
        .key("section-close")
        .role("button")
        .label("Close the cross-section")
        .size(22.0, 22.0)
        .items_center()
        .justify_center()
        .radius(6.5)
        .hover(t.tint(0.07))
        .focusable(true)
        .on_press(|s: &mut State| s.section = None)
        .child(canvas(cross).size(10.0, 10.0))
}

/// The value, height and distance at a point on the picture.
pub fn pointed(s: &State, slice: &Slice, [along, down]: [f32; 2]) -> String {
    let up_m = slice.top_m * (1.0 - down as f64);
    let value = match slice.at(along as f64, up_m) {
        None => "Not scanned".to_owned(),
        Some(found) => match found.echo {
            Echo::Nothing => "No echo".to_owned(),
            Echo::RangeFolded => "Range folded".to_owned(),
            Echo::Value(v) => format!("{}{}", if found.between { "About " } else { "" }, s.product.format(v * s.product.per_unit(), s.units)),
        },
    };
    format!("{value} \u{b7} {} up \u{b7} {} from A", s.units.height(up_m), s.units.distance(slice.length_m * along as f64))
}

/// The slice with its heights to the left and distances below.
pub fn picture(s: &State, slice: &Slice, [w, h]: [f32; 2]) -> El {
    let t = s.theme;
    let mut area = el().w_full().h(h + DISTANCES_H * grown() + 6.0);
    let label = |words: String| text(words).font(sized(TICK)).color(t.soft());
    let mut rules = Shape::new();
    for up_m in std::iter::once(0.0).chain(ticks(slice.top_m, 5.0, |m| s.units.height(m))) {
        let y = h * (1.0 - (up_m / slice.top_m) as f32);
        if up_m > 0.0 {
            rules = rules.line([0.0, y], [w, y], 1.0, LineCap::Butt, t.tint(0.13));
        }
        let name = if up_m > 0.0 { s.units.height(up_m) } else { "Sea level".to_owned() };
        let place = row().absolute(0.0, y + 6.0 - 7.0 * grown()).w(heights_w() - 6.0).h(14.0 * grown());
        area = area.child(place.items_center().justify_end().child(label(name)));
    }
    for metres in ticks(slice.length_m, 6.0, |m| s.units.distance(m)) {
        let x = w * (metres / slice.length_m) as f32;
        rules = rules.line([x, h - 5.0], [x, h], 1.0, LineCap::Butt, t.tint(0.5));
        // The letters have the ends.
        if (36.0..w - 36.0).contains(&x) {
            let place = row().absolute(heights_w() + x - 35.0, h + 10.0).w(70.0);
            area = area.child(place.justify_center().child(label(s.units.distance(metres))));
        }
    }
    if let Some([x, y]) = s.sectioning().and_then(|section| section.hover).map(|[x, y]| [x * w, y * h]) {
        let color = t.ink().alpha(0.7);
        rules = rules.line([x, 0.0], [x, h], 1.0, LineCap::Butt, color).line([0.0, y], [w, y], 1.0, LineCap::Butt, color);
    }
    let image = image(s, [w, h]).child(canvas(rules).absolute(0.0, 0.0).size(w, h).inert());
    let end = |x: f32, letter| badge(t, letter).absolute(heights_w() + x, h + 9.0);
    area.child(image).child(end(0.0, "A")).child(end(w - BADGE, "B"))
}

/// The picture itself, which is read by pointing at it or sliding a finger over it.
fn image(s: &State, [w, h]: [f32; 2]) -> El {
    let mut image = el()
        .key("section-picture")
        .role("img")
        .label(format!("{} from A to B, by height above sea level", s.product.name()))
        .absolute(heights_w(), 6.0)
        .size(w, h)
        .radius(4.0)
        .fill(s.theme.surface())
        .cursor(Cursor::Crosshair)
        .on_pointer_move_local(|s: &mut State, e, tx: &mut Tx| {
            tx.instant();
            (s.pointer, s.hovered_site) = (None, None);
            point_at(s, [e.x / e.w, e.y / e.h]);
        })
        .on_hover_change(|s: &mut State, inside, _: &mut Tx| {
            if let Some(section) = s.section.as_mut().filter(|_| !inside) {
                section.hover = None;
            }
        });
    if phone::is_on() {
        image = image.on_drag(|s: &mut State, d, tx| {
            tx.instant();
            point_at(s, [d.x / d.w, d.y / d.h]);
        });
    }
    match s.sectioning() {
        Some(section) => image.pixels(&section.picture),
        None => image,
    }
}

fn point_at(s: &mut State, spot: [f32; 2]) {
    if let Some(section) = &mut s.section {
        section.hover = Some(spot.map(|share| share.clamp(0.0, 1.0)));
    }
}

/// What the slice was made from, and what it lacks.
pub fn notes(s: &State, slice: &Slice) -> Vec<(String, Color)> {
    let t = s.theme;
    let Some([first, last]) = slice.scanned else {
        let why = if s.sweep().is_none() { "Waiting for radar" } else { "The radar has no scan of this line" };
        return vec![(why.to_owned(), t.amber())];
    };
    let (from, to) = (clock(first), clock(last));
    let when = if from == to { from } else { format!("{from} to {to}") };
    let old = !s.is_at_newest() || !s.is_live();
    let mut notes = vec![(format!("Scanned {when} \u{b7} {}", tilts_said(s, slice)), if old { t.amber() } else { t.soft() })];
    if !s.is_at_newest() {
        notes.push((format!("Only the {:.1}\u{b0} tilt keeps its past scans. Go back to live for the rest", s.radar.tilt), t.amber()));
    }
    if slice.left_out {
        notes.push(("Some tilts are left out: their scans are too old to go with these".to_owned(), t.amber()));
    }
    if s.product == Product::StormRelative && s.storm_motion().is_none() {
        notes.push(("Storm motion unknown, so none is taken off".to_owned(), t.amber()));
    }
    if slice.length_m < SHORTEST_M {
        notes.push(("This line is too short to show much. Drag an end to lengthen it".to_owned(), t.soft()));
    } else if !slice.echoes {
        notes.push(("No echoes where the radar scanned. Striped areas weren\u{2019}t scanned".to_owned(), t.soft()));
    } else {
        notes.push(("Heights are above sea level. Striped areas weren\u{2019}t scanned".to_owned(), t.soft()));
    }
    notes
}

/// How many tilts the slice is of, and whether there are more to come.
fn tilts_said(s: &State, slice: &Slice) -> String {
    // A pattern's tilts arrive one by one, and a tilt's products not all at once.
    let bearings = s.section_ends().map(|(a, b)| [a, b].map(|end| geo::distance_bearing(s.site.at, end).1));
    let reached = |sweep: &Sweep| bearings.into_iter().flatten().any(|b| sweep.row_ms(sweep.row_at(b)) > 0);
    let has_come = |scan: &Scan| scan.sweeps[s.product.moment() as usize].as_ref().is_some_and(|sweep| reached(sweep));
    let come = s.radar.tilts.iter().filter(|t| s.radar.scans.iter().any(|scan| same_tilt(scan.tilt, **t) && has_come(scan))).count();
    match s.radar.tilts.len() {
        all if s.is_at_newest() && all > come => format!("{come} of {all} tilts so far"),
        // Steep beams pass over what's far off.
        all if s.is_at_newest() && all > slice.tilts && !slice.left_out => format!("{} of {all} tilts reach this line", slice.tilts),
        _ => format!("{} tilt{}", slice.tilts, if slice.tilts == 1 { "" } else { "s" }),
    }
}

/// A made-up storm east of the radar, with a slice through it.
pub fn scene(s: &mut State) {
    const EAST_M: f64 = 52_000.0;
    let at = geo::destination(s.site.at, EAST_M, 90.0);
    let scans = crate::section::example(EAST_M, jiff::Timestamp::now().as_millisecond());
    s.radar.tilts = scans.iter().map(|scan| scan.tilt).collect();
    let camera = geo::Camera::around(at, 60_000.0, [1280.0, 820.0]);
    for scan in scans {
        s.show_example(scan, camera);
    }
    let [a, b] = [272.0, 88.0].map(|bearing| geo::destination(at, 36_000.0, bearing));
    let mut section = Section::between(a, b);
    section.hover = Some([0.62, 0.45]);
    s.section = Some(section);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ticks_are_round_in_the_unit_written() {
        let units = crate::units::Units::default();
        let written = |reach_m, most| ticks(reach_m, most, |m| units.distance(m)).into_iter().map(|m| units.distance(m)).collect::<Vec<_>>();
        assert_eq!(written(100_000.0, 6.0), ["20 mi", "40 mi", "60 mi"]);
        assert_eq!(written(5_000.0, 6.0), ["1.0 mi", "2.0 mi", "3.0 mi"]);
        let heights: Vec<String> = ticks(15_000.0, 5.0, |m| units.height(m)).into_iter().map(|m| units.height(m)).collect();
        assert_eq!(heights, ["10,000 ft", "20,000 ft", "30,000 ft", "40,000 ft"]);
        let km = |m: f64| format!("{:.1} km", m / 1000.0);
        assert_eq!(ticks(9_000.0, 5.0, km).into_iter().map(km).collect::<Vec<_>>(), ["2.0 km", "4.0 km", "6.0 km", "8.0 km"]);
    }

    #[test]
    fn the_panel_keeps_off_the_middle_of_the_line_and_stays_put_while_it_can() {
        // The smallest window, beside the warnings.
        let (clear, h) = ([14.0, 56.0, 572.0, 456.0], 250.0);
        let across = |x: f32, y: f32| (0..=STEPS).map(|i| [x + i as f32 * 8.0, y]).collect::<Vec<_>>();
        let covers = |[x, y, w]: [f32; 3], p: [f32; 2]| (x..x + w).contains(&p[0]) && (y..y + h).contains(&p[1]);
        for y in [100.0, 180.0, 330.0, 420.0] {
            let (_, at) = settle(clear, clear[2], h, &across(60.0, y), 0);
            assert!(!covers(at, [252.0, y]) && at[2] == 558.0, "a line at {y}");
            assert!(at[0] >= clear[0] && at[1] >= clear[1] && at[1] + h <= clear[3]);
        }
        // Halfway down there is no room above or below, but there is to one side.
        let (_, at) = settle(clear, clear[2], h, &across(270.0, 260.0), 0);
        assert!(!covers(at, [462.0, 260.0]) && at[2] == NARROW_W);
        let (top, _) = settle(clear, clear[2], h, &across(60.0, 420.0), 0);
        assert_eq!(settle(clear, clear[2], h, &across(60.0, 330.0), top).0, top);
        assert_eq!(settle(clear, clear[2], h, &across(60.0, 120.0), top).0, 0);
        // Only what goes at the bottom reaches past the rest.
        let (_, low) = settle(clear, clear[2] + 62.0, h, &across(60.0, 120.0), 4);
        let (_, high) = settle(clear, clear[2] + 62.0, h, &across(60.0, 420.0), 5);
        assert_eq!([low[0] + low[2], high[0] + high[2]], [clear[2] + 62.0, clear[2]]);
    }

    #[test]
    fn a_line_is_clipped_to_the_view() {
        let view = [0.0, 0.0, 100.0, 50.0];
        assert_eq!(clip([[-1e6, 25.0], [1e6, 25.0]], view), Some([[0.0, 25.0], [100.0, 25.0]]));
        assert_eq!(clip([[10.0, 10.0], [10.0, 40.0]], view), Some([[10.0, 10.0], [10.0, 40.0]]));
        assert_eq!(clip([[-10.0, 60.0], [110.0, 60.0]], view), None);
        assert_eq!(clip([[-10.0, 45.0], [20.0, 75.0]], view), None);
    }

    #[test]
    fn a_finished_volume_is_never_said_to_be_arriving() {
        use crate::palette::Moment;
        use crate::sweep::Format;
        let mut s = State::new();
        scene(&mut s);
        // The steepest tilts of a real volume stop well short of the lowest: 19.5 degrees reaches 62 km.
        for scan in s.radar.scans.iter_mut().filter(|scan| scan.tilt > 10.0) {
            let short = Format { gates: 240, ..scan.sweeps[Moment::Reflectivity as usize].as_ref().unwrap().format };
            let ms = scan.start_ms;
            let mut sweep = Sweep::made_up(Moment::Reflectivity, short, |_| ms, |_, _| Some(30.0));
            sweep.elevation_deg = scan.tilt;
            scan.sweeps[Moment::Reflectivity as usize] = Some(std::sync::Arc::new(sweep));
        }
        assert_eq!(s.radar.scans.len(), s.radar.tilts.len(), "every tilt is in");
        let [a, b] = [80.0, 100.0].map(|bearing| geo::destination(s.site.at, 90_000.0, bearing));
        s.section = Some(Section::between(a, b));
        let slice = s.slice([570, 200]).unwrap();
        let words: Vec<String> = notes(&s, &slice).into_iter().map(|(words, _)| words).collect();
        assert!(!words.iter().any(|w| w.contains("so far")), "{words:?}");
    }

    #[test]
    fn a_tilt_still_to_bring_this_product_is_not_said_to_miss_the_line() {
        use crate::palette::Moment;
        let mut s = State::new();
        scene(&mut s);
        s.product = Product::Velocity;
        s.radar.scans.last_mut().unwrap().sweeps[Moment::Velocity as usize] = None;
        let all = s.radar.tilts.len();
        let words = &notes(&s, &s.slice([570, 200]).unwrap())[0].0;
        assert!(words.ends_with(&format!("{} of {all} tilts so far", all - 1)), "{words}");
    }
}
