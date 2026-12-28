//! A sounding's mark on the map, and its panel: where it's from, the diagram, what it means in plain words, and
//! the winds by height.

use jiff::Zoned;

use super::*;
use crate::forecast::MODELS;
use crate::forecast::field::Field;
use crate::recovery::now_ms;
use crate::sounding::example::{self, Example};
use crate::sounding::profile::{Freezing, Lift, Profile, speed_from};
use crate::sounding::skewt::{Chart, Isotherm, PRESSURES};
use crate::sounding::source::{Older, Other};
use crate::sounding::{Shown, Status};

const PAD: f32 = 12.0;
/// Room for the heights left of the diagram, and the barbs right of it.
const HEIGHTS_W: f32 = 50.0;
const BARBS_W: f32 = 46.0;
const LEGEND_H: f32 = 20.0;
const WINDS_H: f32 = 124.0;
const WIDEST: f32 = 348.0;
/// The panel moves to the other side rather than be squeezed any lower than this.
const LEAST_H: f32 = 290.0;
/// The least energy to be spoken of, in J/kg.
const SOME: f64 = 100.0;

fn heights_w() -> f32 {
    HEIGHTS_W * grown()
}

/// The spot it's for, on the map.
pub fn mark(s: &State) -> El {
    const SIZE: f32 = 12.0;
    let layer = el().key("sounding-mark").absolute(0.0, 0.0).w_full().h_full().inert();
    let Some(at) = s.soundings.on.as_ref().and_then(|on| on.at) else { return layer };
    let [x, y] = s.camera.project(at, s.size);
    let spot = dot(SIZE, s.theme.accent()).border(2.5, Color::srgb(0xffffff)).outline(1.5, 0.0, Color::srgb(0x0b0e14).alpha(0.7));
    layer.child(spot.key("sounding-spot").absolute(x - SIZE / 2.0, y - SIZE / 2.0).frame_motion(Anim::INSTANT))
}

// ---- where the panel goes

/// Its left, top, width and the most it may be tall. It's at the left, unless it would hide the spot in the left half of a split
/// map or be squeezed by the layers' notes, and the right side is free.
fn place(s: &State) -> Option<[f32; 4]> {
    s.soundings.on.as_ref()?.at?;
    let w = (s.window[0] * 0.37).min(WIDEST).floor();
    let top = clear_top(s);
    let lowest = s.window[1] - dock_h(s) - 2.0 * MARGIN - 2.0;
    let above_notes = lowest - notes_h(s) - top;
    let hides_spot = s.is_split() && s.sounding_side() == Side::Left;
    let squeezed = above_notes < LEAST_H.min(lowest - top);
    if (hides_spot || squeezed) && !s.list_open && !s.has_side_panel() {
        // It gives up some of its width to stay out of the middle.
        let right = side::left(s) - BESIDE;
        let w = w.min((right - s.window[0] * 0.58).floor() - 1.0);
        return Some([right - w, top, w, lowest - top]);
    }
    Some([MARGIN, top, w, above_notes.max(LEAST_H.min(lowest - top))])
}

/// Its left edge while it's at the right, for what goes beside it.
pub fn left(s: &State) -> Option<f32> {
    place(s).map(|[x, ..]| x).filter(|x| *x > MARGIN)
}

/// The left and right edges of the map that's clear of every panel.
pub fn between(s: &State) -> [f32; 2] {
    let left = place(s).filter(|[x, ..]| *x <= MARGIN).map_or(MARGIN, |[x, _, w, _]| x + w + BESIDE);
    [left, beside_panels(s)]
}

pub fn panel(s: &State) -> Option<El> {
    let [x, y, w, most] = place(s)?;
    let surface = solid(glass(s.theme, content(s, [w, most]))).key("sounding-panel").on_wheel(|_: &mut State, _, tx: &mut Tx| {
        // Wherever over the panel it turns, and never on to the map.
        tx.forward_wheel_to("sounding-body");
        true
    });
    Some(el().key("sounding-place").absolute(x, y).frame_motion(Anim::INSTANT).child(surface))
}

/// All of it, for whatever room there is. What doesn't fit scrolls under the lines that say where it's from.
fn content(s: &State, [w, most]: [f32; 2]) -> El {
    let now = Zoned::now();
    let inner = w - 2.0 * PAD;
    let shown = s.soundings.shown();
    let mut head = col().key("sounding-head").w(w).px(PAD).pt(PAD - 2.0).pb(4.0).gap(2.0).child(title(s, inner));
    let mut tall = PAD + 26.0;
    for (words, font, color, key) in says(s, &now) {
        // A hair over what the words take, so that the diagram never comes out too tall.
        let lines = (words.chars().count() as f32 * font.size * 0.52 / inner).ceil();
        tall += lines * font.size * 1.4 + 2.0;
        head = head.child(text(words).key(key).role("status").font(font).color(color).wrap().w_full());
    }
    let Some(shown) = shown else { return head.pb(PAD) };
    let lines = lines(s.units, &shown.column.profile, shown.lift.as_ref()).len();
    // The diagram has what the rest leaves, within reason.
    let rest = LEGEND_H + 4.0 + lines as f32 * 34.0 + WINDS_H;
    let diagram_h = (most - tall - rest - PAD).clamp(164.0, 330.0).min((most - tall - LEGEND_H - 34.0).max(150.0)).floor();
    let body = col().key("sounding-body").w(w).shrink().min_h(0.0).px(PAD).pb(PAD).scroll(ScrollSpec::default()).children(parts(s, shown, [inner, diagram_h]));
    col().w(w).max_h(most).child(head).child(body)
}

/// Where it's from and what's amiss, each with how it's written.
pub fn says(s: &State, now: &Zoned) -> Vec<(String, TextStyle, Color, &'static str)> {
    let t = s.theme;
    let mut says = Vec::new();
    if let Some(shown) = s.soundings.shown() {
        says.push((
            format!("{} forecast for {}", shown.choice.want.maker.name(), forecast::when(shown.choice.want.valid_ms(), now)),
            STRONG,
            t.ink(),
            "sounding-from",
        ));
        says.push((cell(s, shown, now), SMALL, t.soft(), "sounding-cell"));
        says.extend(reasons(s, shown, now).into_iter().zip(["sounding-why", "sounding-run"]).map(|(words, key)| (words, SMALL, t.soft(), key)));
    }
    says.extend(standing(s, now).map(|(words, bad)| (words, SMALL, if bad { t.amber() } else { t.ink() }, "sounding-standing")));
    says
}

/// The diagram at this size, what it means, and the winds.
pub fn parts(s: &State, shown: &Shown, [w, h]: [f32; 2]) -> Vec<El> {
    let (t, profile) = (s.theme, &shown.column.profile);
    let mut parts = vec![diagram(s, shown, [w, h]), legend(s, shown, [w, h])];
    parts.extend(lines(s.units, profile, shown.lift.as_ref()).into_iter().map(|line| line_row(t, line)));
    parts.push(winds(s, profile, w));
    parts.push(
        text(press("Click elsewhere on the map to move it", "Tap elsewhere on the map to move it"))
            .key("sounding-hint")
            .font(sized(TICK))
            .color(t.soft())
            .pt(6.0),
    );
    parts
}

fn title(s: &State, inner: f32) -> El {
    let t = s.theme;
    let cross = Shape::new().stroke(vec![[1.5, 1.5], [8.5, 8.5]], 1.4, t.soft()).stroke(vec![[8.5, 1.5], [1.5, 8.5]], 1.4, t.soft());
    let close = row()
        .key("sounding-close")
        .role("button")
        .label("Close the sounding")
        .help("Close")
        .size(22.0, 22.0)
        .items_center()
        .justify_center()
        .radius(6.5)
        .hover(t.tint(0.07))
        .focusable(true)
        .on_press(State::close_sounding)
        .child(canvas(cross).size(10.0, 10.0));
    let near = s.soundings.on.as_ref().and_then(|on| on.at).map_or_else(String::new, forecast::whereabouts);
    row()
        .w(inner)
        .h(22.0)
        .gap(8.0)
        .items_center()
        .child(text("Sounding").font(sized(TITLE)).color(t.ink()))
        .child(row().shrink().min_w(0.0).child(text(near).font(sized(BODY)).color(t.soft()).truncate()))
        .child(spacer())
        .child(close)
}

// ---- where it's from

/// The run, how large its cells are, and how far off the nearest one's middle is.
fn cell(s: &State, shown: &Shown, now: &Zoned) -> String {
    let want = &shown.choice.want;
    let (run, km) = (forecast::run_words(want.run.ms, now), forecast::km(want.maker.cell_km()));
    format!("{run} \u{b7} {km} cells, nearest {} away", s.units.distance(shown.column.away_m))
}

/// Why it isn't from the model on the map, and why not from its run.
fn reasons(s: &State, shown: &Shown, now: &Zoned) -> Vec<String> {
    let (choice, side) = (&shown.choice, s.sounding_side());
    let model = MODELS[s.forecast.model_in(side)];
    let (map, maker, is_many) = (model.name(), choice.want.maker.name(), model.members().is_some());
    let mut reasons = Vec::new();
    match choice.other {
        // Every forecast in it has air of its own, and an average of them is no air there could be.
        _ if is_many => reasons.push(format!("This is one forecast, the {maker}, and not the many that {map} puts together on the map")),
        Other::No => {}
        Other::Parent if map == "HRRR" => {
            reasons.push("The HRRR on the map is read at only a few heights, so this is from the RAP, the coarser model it starts from".to_owned())
        }
        Other::Parent => reasons.push(format!("The {map} on the map is read at only a few heights, so this is from the coarser RAP")),
        Other::FewHeights => reasons.push(format!("The {map} on the map has too few heights for this, so it\u{2019}s from the {maker}")),
        Other::OffRap => reasons.push(format!("This spot is outside the RAP\u{2019}s area, so it\u{2019}s from the {maker}")),
        Other::PastRap => reasons.push(format!("The RAP doesn\u{2019}t go this far ahead, so it\u{2019}s from the {maker}")),
        Other::NoRap => reasons.push(format!("The RAP doesn\u{2019}t have this hour yet, so it\u{2019}s from the {maker}")),
    }
    let map_run = s.forecast.step(now_ms()).and_then(|step| s.forecast.run_meant(side, &step)).map(|run| forecast::run_words(run.ms, now));
    let run = map_run.map_or_else(|| "same run".to_owned(), |run| format!("{run} on the map"));
    match choice.older {
        Older::No => {}
        // An older run's files are more likely gone than still to come.
        Older::NotOut => {
            reasons.push(format!("The {maker} doesn\u{2019}t have this hour from the {run}{}", if s.forecast.chosen_run().is_some() { "" } else { " yet" }))
        }
        Older::TooShort => reasons.push(format!("In the {maker}, the {run} stops short of this hour")),
    }
    reasons
}

/// What's amiss or on its way, if anything, and whether that's bad news.
fn standing(s: &State, now: &Zoned) -> Option<(String, bool)> {
    let map_ms = s.forecast_ms();
    let shown = s.soundings.on.as_ref()?.shown.as_ref().map(|shown| shown.choice.want);
    let shown_ms = shown.map(|want| want.valid_ms());
    let wanted = map_ms.map_or_else(|| "this hour".to_owned(), |ms| forecast::when(ms, now));
    // What's on show isn't for the time or the run on the map, which must never go unsaid.
    let still = match shown {
        Some(want) if Some(want.valid_ms()) == map_ms => format!(". This is still the {}", forecast::run_words(want.run.ms, now)),
        Some(want) => format!(". This is still {}", forecast::when(want.valid_ms(), now)),
        None => String::new(),
    };
    Some(match s.sounding_status() {
        Status::Unplaced => return None,
        Status::Current => {
            let (map_ms, shown_ms) = (map_ms?, shown_ms?);
            if map_ms == shown_ms {
                return None;
            }
            (format!("The nearest hour it has to {wanted}"), false)
        }
        Status::Playing if shown_ms.is_some() => (format!("The map is playing{still}. Pause to load the hour on the map"), true),
        Status::Playing => ("Pause the map to load the air above this spot".to_owned(), false),
        Status::Loading if shown_ms.is_some() => (format!("Loading {wanted}{still}"), true),
        Status::Loading => (format!("Loading the air above this spot for {wanted}"), false),
        Status::NotOut => (format!("{wanted} isn\u{2019}t out yet{still}"), true),
        Status::Damaged => (format!("NOAA\u{2019}s file for {wanted} couldn\u{2019}t be read{still}"), true),
        Status::Nothing => {
            (press("The model has nothing for this spot. Click somewhere else", "The model has nothing for this spot. Tap somewhere else").to_owned(), true)
        }
        Status::Offline => (format!("{}{still}", forecast::trouble(s).trim_end_matches('.')), true),
        Status::ShutOut => (format!("NOAA\u{2019}s server is busy and turned this away. Trying again in five minutes{still}"), true),
        Status::NoHour => ("Waiting for the forecast".to_owned(), false),
    })
}

// ---- the diagram

/// Heights to mark, in metres above the ground, round in the user's units.
fn heights(units: Units) -> [f64; 5] {
    match units.height {
        Height::Feet => [3_000.0, 10_000.0, 20_000.0, 30_000.0, 40_000.0].map(|feet: f64| feet * 0.3048),
        Height::Metres => [1_000.0, 3_000.0, 6_000.0, 9_000.0, 12_000.0],
    }
}

/// The room for the lines themselves in a diagram of this size, and where things go in it.
fn chart(shown: &Shown, [w, h]: [f32; 2]) -> ([f32; 2], Chart) {
    let plot = [w - heights_w() - BARBS_W, h - 16.0 * grown()];
    (plot, Chart::fit(&shown.column.profile, shown.lift.as_ref(), plot))
}

/// The rising air has its line on a diagram of this size.
fn shows_rising(shown: &Shown, size: [f32; 2]) -> bool {
    shown.lift.as_ref().is_some_and(|lift| chart(shown, size).1.rising(lift).is_some())
}

fn diagram(s: &State, shown: &Shown, [w, h]: [f32; 2]) -> El {
    let (plot, chart) = chart(shown, [w, h]);
    let isotherms = chart.isotherms();
    el().w(w)
        .h(h)
        .child(picture(s, shown, &chart, &isotherms, plot))
        .children(height_labels(s, &shown.column.profile, &chart))
        .children(temperature_labels(s, &isotherms, plot))
        .child(barbs(s, &shown.column.profile, &chart, plot[1]).absolute(heights_w() + plot[0], 0.0))
}

/// The lines, which read themselves out where the pointer is, and the pressures that a forecaster goes by.
fn picture(s: &State, shown: &Shown, chart: &Chart, isotherms: &[Isotherm], plot: [f32; 2]) -> El {
    let t = s.theme;
    let shape = curves(s, shown, chart, grid(t, chart, isotherms, plot), plot);
    let mut picture = el()
        .key("sounding-diagram")
        .role("img")
        .label("Skew-T diagram: temperature and dew point by height")
        .absolute(heights_w(), 0.0)
        .size(plot[0], plot[1])
        .clip_rounded(4.0)
        .fill(t.tint(0.025))
        .cursor(Cursor::Crosshair)
        .on_pointer_move_local(|s: &mut State, e, tx: &mut Tx| {
            tx.instant();
            s.forget_pointer();
            if let Some(on) = &mut s.soundings.on {
                on.hover = Some((e.y / e.h).clamp(0.0, 1.0));
            }
        })
        .on_hover_change(|s: &mut State, inside, _: &mut Tx| {
            if let Some(on) = s.soundings.on.as_mut().filter(|_| !inside) {
                on.hover = None;
            }
        })
        .child(canvas(shape).absolute(0.0, 0.0).size(plot[0], plot[1]).inert());
    if phone::is_on() {
        picture = picture.on_drag(|s: &mut State, d, tx| {
            tx.instant();
            if let Some(on) = &mut s.soundings.on {
                on.hover = Some((d.y / d.h).clamp(0.0, 1.0));
            }
        });
    }
    // The top one is the edge.
    for hpa in PRESSURES.into_iter().filter(|hpa| *hpa > 100.0 && *hpa < shown.column.profile.ground().hpa) {
        let label = tick(format!("{hpa:.0}"), t.soft().alpha(0.75));
        picture = picture.child(row().absolute(plot[0] - 38.0, chart.y(hpa) - 13.0 * grown()).w(35.0).justify_end().child(label).inert());
    }
    picture
}

/// The faint lines that every diagram has.
fn grid(t: Theme, chart: &Chart, isotherms: &[Isotherm], plot: [f32; 2]) -> Shape {
    let mut shape = Shape::new();
    for hpa in PRESSURES {
        shape = shape.line([0.0, chart.y(hpa)], [plot[0], chart.y(hpa)], 1.0, LineCap::Butt, t.tint(0.13));
    }
    for line in chart.dry_lines() {
        shape = shape.stroke(line, 0.8, t.warm().alpha(0.17));
    }
    for line in chart.moist_lines() {
        shape = shape.stroke(line, 0.8, t.accent().alpha(0.22));
    }
    for line in chart.mixing_lines() {
        shape = shape.stroke(line, 0.8, t.damp().alpha(0.2));
    }
    for (temp, [low, high]) in isotherms {
        let (width, color) = if *temp == 0 { (1.5, t.accent().alpha(0.85)) } else { (0.8, t.tint(0.13)) };
        shape = shape.line(*low, *high, width, LineCap::Butt, color);
    }
    shape
}

/// The air itself, drawn over the grid: its energy, its lines, the ground below it, and where the pointer is.
fn curves(s: &State, shown: &Shown, chart: &Chart, mut shape: Shape, plot: [f32; 2]) -> Shape {
    let (t, profile, lift) = (s.theme, &shown.column.profile, shown.lift.as_ref());
    if let Some(lift) = lift {
        let [up, down] = chart.pushes(profile, lift);
        for (areas, color) in [(up, t.amber().alpha(0.3)), (down, t.accent().alpha(0.45))] {
            for [inner, outer] in areas {
                shape = shade(shape, &inner, &outer, color);
            }
        }
    }
    for line in chart.dew_point(profile) {
        shape = shape.stroke(line, 2.4, t.damp());
    }
    shape = shape.stroke(chart.temperature(profile), 2.4, t.warm());
    if let Some(rising) = lift.and_then(|lift| chart.rising(lift)) {
        shape = dashes(shape, &rising, t.ink());
    }
    let ground_y = chart.y(profile.ground().hpa);
    shape = shape.rect([0.0, ground_y, plot[0], plot[1] - ground_y], t.tint(0.12)).line([0.0, ground_y], [plot[0], ground_y], 1.2, LineCap::Butt, t.soft());
    if let Some(down) = s.soundings.on.as_ref().and_then(|on| on.hover) {
        shape = shape.line([0.0, down * plot[1]], [plot[0], down * plot[1]], 1.0, LineCap::Butt, t.ink().alpha(0.7));
    }
    shape
}

/// Fills between two lines, one thin slice at a time, since the whole may bend in on itself.
fn shade(mut shape: Shape, inner: &[[f32; 2]], outer: &[[f32; 2]], color: Color) -> Shape {
    for (a, b) in inner.windows(2).zip(outer.windows(2)) {
        shape = shape.fill_crisp(vec![a[0], a[1], b[1], b[0]], color);
    }
    shape
}

fn tick(words: String, color: Color) -> El {
    text(words).font(sized(TICK)).color(color)
}

/// The heights left of the diagram, and the ground.
fn height_labels(s: &State, profile: &Profile, chart: &Chart) -> Vec<El> {
    let label = |y: f32, words: String| {
        let box_h = 14.0 * grown();
        row().absolute(0.0, y - 7.0 * grown()).w(heights_w() - 6.0).h(box_h).items_center().justify_end().child(tick(words, s.theme.soft()))
    };
    let marked = heights(s.units);
    let mut labels = Vec::with_capacity(marked.len() + 1);
    for up_m in marked {
        let Some(hpa) = profile.hpa_at(up_m).filter(|hpa| *hpa > 104.0) else { continue };
        labels.push(label(chart.y(hpa), s.units.height(up_m)));
    }
    // Low ground leaves the first height too close for both.
    let ground_y = chart.y(profile.ground().hpa);
    if profile.hpa_at(marked[0]).is_none_or(|hpa| ground_y - chart.y(hpa) > 12.0 * grown()) {
        labels.push(label(ground_y, "Ground".to_owned()));
    }
    labels
}

/// Every other temperature that has a line, under the diagram where the line comes down.
fn temperature_labels(s: &State, isotherms: &[Isotherm], plot: [f32; 2]) -> Vec<El> {
    let t = s.theme;
    let seen = isotherms.iter().filter(|(temp, [low, _])| temp % 20 == 0 && (8.0..plot[0] - 8.0).contains(&low[0]));
    let label = |(temp, [low, _]): &Isotherm| {
        let words = tick(s.units.temperature(*temp as f64), if *temp == 0 { t.accent() } else { t.soft() });
        row().absolute(heights_w() + low[0] - 22.0, plot[1] + 2.0).w(44.0).justify_center().child(words)
    };
    seen.map(label).collect()
}

/// A line drawn in dashes.
fn dashes(mut shape: Shape, line: &[[f32; 2]], color: Color) -> Shape {
    const DASH: f32 = 5.0;
    const GAP: f32 = 3.5;
    let mut along = 0.0;
    for pair in line.windows(2) {
        let [a, b] = [pair[0], pair[1]];
        let long = (b[0] - a[0]).hypot(b[1] - a[1]);
        let at = |far: f32| [a[0] + (b[0] - a[0]) * far / long, a[1] + (b[1] - a[1]) * far / long];
        let mut from = 0.0;
        while long > 0.0 && from < long {
            let phase = (along + from) % (DASH + GAP);
            let step = if phase < DASH { DASH - phase } else { DASH + GAP - phase }.max(0.01);
            let to = (from + step).min(long);
            if phase < DASH {
                shape = shape.line(at(from), at(to), 1.7, LineCap::Butt, color);
            }
            from = to;
        }
        along += long;
    }
    shape
}

/// The winds beside the diagram, each at its height, where there's room.
fn barbs(s: &State, profile: &Profile, chart: &Chart, h: f32) -> El {
    const APART: f32 = 18.0;
    const SMALLER: f32 = 0.72;
    let color = s.theme.ink();
    let mut shape = Shape::new();
    let mut last = f32::MAX;
    for level in profile.levels().iter().filter(|level| level.hpa >= 100.0) {
        let (y, Some([speed, from])) = (chart.y(level.hpa), level.wind_from()) else { continue };
        if last - y < APART || y < 12.0 {
            continue;
        }
        last = y;
        let place = |[x, down]: [f32; 2]| [BARBS_W / 2.0 + 2.0 + x * SMALLER, y + down * SMALLER];
        let knots = speed / crate::stations::KNOT;
        shape = shape.fill([[-1.6, -1.6], [1.6, -1.6], [1.6, 1.6], [-1.6, 1.6]].map(&place).to_vec(), color);
        if knots < 2.5 {
            continue;
        }
        let barb = stations::barb(from, knots);
        for [a, b] in barb.lines {
            shape = shape.line(place(a), place(b), 1.1, LineCap::Butt, color);
        }
        for flag in barb.flags {
            shape = shape.fill(flag.map(place).to_vec(), color);
        }
    }
    el().key("sounding-barbs")
        .w(BARBS_W)
        .h(h)
        .help("The wind at each height. A staff points to where it blows from: a long stroke is 10 knots, a short one 5, a flag 50")
        .child(canvas(shape).size(BARBS_W, h).inert())
}

/// What the lines are, or while the pointer is over them, what they say there.
fn legend(s: &State, shown: &Shown, [inner, diagram_h]: [f32; 2]) -> El {
    let t = s.theme;
    let line = row().key("sounding-legend").w(inner).h(LEGEND_H * grown()).gap(12.0).items_center();
    if let Some(down) = s.soundings.on.as_ref().and_then(|on| on.hover) {
        return line.child(text(pointed(s.units, &shown.column.profile, Chart::hpa(down))).role("status").font(sized(SMALL)).color(t.ink()).truncate());
    }
    let key = |name: &'static str, color: Color, dashed: bool| {
        let stroke = Shape::new();
        let stroke = if dashed { dashes(stroke, &[[0.0, 3.0], [14.0, 3.0]], color) } else { stroke.line([0.0, 3.0], [14.0, 3.0], 2.4, LineCap::Butt, color) };
        row().gap(5.0).items_center().child(canvas(stroke).size(14.0, 6.0)).child(text(name).font(sized(SMALL)).color(t.soft()))
    };
    let rising = shows_rising(shown, [inner, diagram_h]).then(|| key("Rising air", t.ink(), true).key("sounding-rising").help("How air lifted from near the ground would cool. It rises by itself where it's warmer than the air around it, shaded in orange, and has to be pushed where it's colder, shaded in blue"));
    line.child(key("Temperature", t.warm(), false)).child(key("Dew point", t.damp(), false)).children(rising)
}

fn pointed(units: Units, profile: &Profile, hpa: f64) -> String {
    let ground = profile.ground();
    if hpa > ground.hpa {
        return "Below the ground".to_owned();
    }
    let here = profile.at(hpa);
    let up_m = here.height_m - ground.height_m;
    let mut words = format!("{} \u{b7} {}", units.height(up_m), units.temperature(here.temp_c));
    if let Some(dew_c) = here.dew_c {
        words += &format!(" \u{b7} dew point {}", units.temperature(dew_c));
    }
    if let Some(wind) = profile.wind_at(up_m) {
        words += &format!(" \u{b7} {}", blowing(units, wind));
    }
    words
}

/// "SW 45 mph", or "Calm".
fn blowing(units: Units, wind: [f64; 2]) -> String {
    let [speed, from] = speed_from(wind);
    if speed < 0.5 { "Calm".to_owned() } else { format!("{} {}", geo::compass(from), units.wind(speed)) }
}

// ---- in plain words

struct Line {
    name: &'static str,
    value: String,
    /// The forecaster's terms, in small print.
    detail: String,
}

fn line_row(t: Theme, line: Line) -> El {
    let top = row()
        .w_full()
        .gap(8.0)
        .items_center()
        .child(text(line.name).font(sized(SMALL)).color(t.soft()))
        .child(spacer())
        .child(text(line.value).font(sized(STRONG)).color(t.ink()));
    col().key(line.name).w_full().py(2.0).gap(1.0).child(top).child(text(line.detail).font(sized(TICK)).color(t.soft()).wrap().w_full())
}

fn lines(units: Units, profile: &Profile, lift: Option<&Lift>) -> Vec<Line> {
    let mut lines = vec![freezing(units, profile)];
    match lift.filter(|lift| lift.energy >= SOME && lift.free.is_some()) {
        Some(lift) => lines.extend([energy(units, lift), cap(units, lift)]),
        None => {
            let detail = lift.map_or_else(|| "No moisture to speak of".to_owned(), |lift| format!("Most-unstable CAPE {:.0} J/kg", lift.energy));
            lines.push(Line { name: "Storm energy", value: "None to speak of".to_owned(), detail });
        }
    }
    lines.extend(turning(units, profile));
    let dew = profile.ground().dew_c.map_or_else(String::new, |dew_c| format!(" \u{b7} dew point at the ground {}", units.temperature(dew_c)));
    lines.push(Line { name: "Moisture", value: format!("{} if it all fell", units.rain(profile.water_mm())), detail: format!("Precipitable water{dew}") });
    lines
}

fn freezing(units: Units, profile: &Profile) -> Line {
    let (name, ground_c) = ("Freezing", profile.ground().temp_c);
    let line = |value: String, detail: String| Line { name, value, detail };
    match profile.freezing() {
        Freezing::Never => line("From the ground up".to_owned(), "Freezing level at the ground".to_owned()),
        Freezing::Throughout => line("Nowhere".to_owned(), "No freezing level".to_owned()),
        Freezing::Above(up_m) => {
            let sea = units.height(up_m + profile.ground().height_m);
            line(format!("Above {}", units.height(up_m)), format!("Freezing level \u{b7} {sea} above the sea"))
        }
        Freezing::WarmLayer { from_m, to_m, warmest_c, .. } => {
            let below = if ground_c <= 0.0 { "freezing air at the ground" } else { "a freezing layer" };
            let detail = format!(
                "Warm nose of {} from {} to {}, over {below}. Snow melts in it and may freeze again",
                units.temperature(warmest_c),
                units.height(from_m),
                units.height(to_m)
            );
            line("Warm layer aloft".to_owned(), detail)
        }
    }
}

fn energy(units: Units, lift: &Lift) -> Line {
    // The Storm Prediction Center's own words for it.
    let value = match lift.energy {
        ..1000.0 => "Weak",
        1000.0..2500.0 => "Moderate",
        2500.0..4000.0 => "Strong",
        _ => "Extreme",
    };
    let from = if lift.from.up_m < 1.0 { "the ground".to_owned() } else { format!("{} up", units.height(lift.from.up_m)) };
    // No sums are good to more than tens.
    let joules = units::thousands((lift.energy / 10.0).round() as i64 * 10);
    Line { name: "Storm energy", value: value.to_owned(), detail: format!("Most-unstable CAPE {joules} J/kg, for air from {from}") }
}

fn cap(units: Units, lift: &Lift) -> Line {
    let value = match lift.cap {
        ..10.0 => "Next to nothing",
        10.0..50.0 => "A weak cap",
        50.0..100.0 => "A cap",
        _ => "A strong cap",
    };
    let free = lift.free.map_or_else(String::new, |[free, _]| format!(" \u{b7} rises freely from {}", units.height(free.up_m)));
    Line {
        name: "What holds it back",
        value: value.to_owned(),
        detail: format!("CIN {:.0} J/kg \u{b7} cloud base {}{free}", lift.cap, units.height(lift.cloud.up_m)),
    }
}

/// How the wind changes from the ground to 6 km up, and which way it turns in the lowest 3.
fn turning(units: Units, profile: &Profile) -> Option<Line> {
    /// Winds lighter than this have no direction to speak of, in m/s.
    const LIGHT: f64 = 2.5;
    let shear = profile.shear()?;
    let [low, high] = [profile.wind_at(0.0)?, profile.wind_at(6000.0)?].map(|wind| speed_from(wind)[0]);
    let winds: Vec<[f64; 2]> = (0..=6).filter_map(|half| profile.wind_at(half as f64 * 500.0)).map(speed_from).filter(|wind| wind[0] >= LIGHT).collect();
    let turned: f64 = winds.windows(2).map(|pair| (pair[1][1] - pair[0][1] + 180.0).rem_euclid(360.0) - 180.0).sum();
    let turns = match turned {
        25.0.. => Some(("Turns clockwise", "veers")),
        ..=-25.0 => Some(("Turns counterclockwise", "backs")),
        _ => None,
    };
    let grows = match high - low {
        15.0.. => "much stronger",
        5.0.. => "stronger",
        -5.0.. => "no stronger",
        _ => "weaker",
    };
    let value = match turns {
        Some((turns, _)) => format!("{turns}, {grows} aloft"),
        None => format!("{}{} aloft", grows[..1].to_uppercase(), &grows[1..]),
    };
    let term = turns.map_or_else(String::new, |(_, term)| format!(" \u{b7} {term} in the lowest 3 km"));
    Some(Line { name: "Wind", value, detail: format!("0\u{2013}6 km bulk shear {}{term}", units.wind(shear[0].hypot(shear[1]))) })
}

// ---- the winds

/// How the wind is at a height above the ground, in metres: toward east and north in m/s.
type Mark = (f64, [f64; 2]);

/// A hodograph, with the winds at round heights written beside it in the colours of their dots.
fn winds(s: &State, profile: &Profile, inner: f32) -> El {
    let (t, units) = (s.theme, s.units);
    let marks: Vec<Mark> = std::iter::once(0.0).chain(heights(units).into_iter().take(4)).filter_map(|up_m| Some((up_m, profile.wind_at(up_m)?))).collect();
    if marks.is_empty() {
        return el();
    }
    let mut list = col().grow(1.0).gap(1.0);
    for (i, (up_m, wind)) in marks.iter().enumerate().rev() {
        let name = if *up_m == 0.0 { "At the ground".to_owned() } else { units.height(*up_m) };
        list = list.child(
            row()
                .w_full()
                .h(17.0 * grown())
                .gap(7.0)
                .items_center()
                .child(dot(6.0, mark_color(t, i, marks.len())))
                .child(text(name).font(sized(SMALL)).color(t.soft()))
                .child(spacer())
                .child(text(blowing(units, *wind)).font(sized(SMALL)).color(t.ink())),
        );
    }
    let both = row().w_full().gap(14.0).items_center().child(hodograph(s, profile, &marks)).child(list);
    col().key("sounding-winds").w(inner).pt(6.0).gap(5.0).child(rule(t)).child(both)
}

/// From the ground's pale dot to the strongest at the top.
fn mark_color(t: Theme, i: usize, count: usize) -> Color {
    t.accent().mix(t.ink(), 1.0 - (i as f32 + 1.0) / count as f32)
}

/// The wind from the ground up as a line, by where it blows toward and how fast, with a dot for each mark.
fn hodograph(s: &State, profile: &Profile, marks: &[Mark]) -> El {
    const SIZE: f32 = 92.0;
    let (t, units) = (s.theme, s.units);
    let most = marks.last().map_or(0.0, |(up_m, _)| *up_m);
    let path: Vec<[f64; 2]> = (0..=60).filter_map(|i| profile.wind_at(most * i as f64 / 60.0)).collect();
    let fastest = path.iter().map(|wind| wind[0].hypot(wind[1])).fold(10.0, f64::max);
    // Rings at round speeds in the user's units.
    let ring = [10.0, 20.0, 25.0, 50.0, 100.0].into_iter().find(|step| units.wind_number(fastest) / step <= 4.0).unwrap_or(100.0);
    let scale = (SIZE / 2.0 - 4.0) as f64 / fastest;
    let place = |wind: [f64; 2]| [SIZE / 2.0 + (wind[0] * scale) as f32, SIZE / 2.0 - (wind[1] * scale) as f32];
    let mut shape = Shape::new();
    for n in 1..=4 {
        let radius = n as f64 * ring / units.wind_number(1.0);
        if radius > fastest {
            break;
        }
        let circle: Vec<[f32; 2]> =
            (0..=48).map(|i| (i as f64 / 48.0 * std::f64::consts::TAU).sin_cos()).map(|(sin, cos)| place([sin * radius, cos * radius])).collect();
        shape = shape.stroke(circle, 0.8, t.tint(0.16));
    }
    let half = SIZE / 2.0;
    shape = shape.line([0.0, half], [SIZE, half], 0.8, LineCap::Butt, t.tint(0.16)).line([half, 0.0], [half, SIZE], 0.8, LineCap::Butt, t.tint(0.16));
    shape = shape.stroke(path.iter().map(|wind| place(*wind)).collect::<Vec<_>>(), 2.0, t.soft());
    let mut graph = el().size(SIZE, SIZE).role("img").label("Hodograph").help(format!(
        "Hodograph: each dot is as far from the middle as the wind is strong, on the side it blows toward. Rings are {ring:.0} {} apart",
        units.wind.name()
    ));
    graph = graph.child(canvas(shape).absolute(0.0, 0.0).size(SIZE, SIZE).inert());
    for (i, (_, wind)) in marks.iter().enumerate() {
        let [x, y] = place(*wind);
        graph = graph.child(dot(6.0, mark_color(t, i, marks.len())).outline(1.2, 0.0, t.surface()).absolute(x - 3.0, y - 3.0).inert());
    }
    graph
}

// ---- scenes

/// Where each made-up profile might be found.
fn home_of(example: Example) -> geo::Point {
    match example {
        Example::Stormy => geo::Point::from_lat_lon(35.3, -97.5),
        Example::Capped => geo::Point::from_lat_lon(37.8, -99.9),
        Example::Icy => geo::Point::from_lat_lon(36.4, -94.2),
    }
}

/// Over the coarser model the HRRR starts from, as it would be.
pub fn scene(s: &mut State, example: Example) {
    forecast::scene(s, Field::Radar);
    let at = home_of(example);
    s.camera = geo::Camera::around(geo::destination(at, 150_000.0, 150.0), 900_000.0, s.size);
    let Some((run, ms)) = s.forecast.step(now_ms()).and_then(|step| Some((step.source(s.sounding_side())?.run, step.ms))) else { return };
    let hour = ((ms - run.ms) / crate::forecast::HOUR_MS) as u16;
    s.show_example_sounding(at, example::choice(run, hour), example.column(at));
    s.pointer = None;
}

/// The timeline has moved on, and the next hour hasn't come.
pub fn scene_standing(s: &mut State, status: Status) {
    scene(s, Example::Stormy);
    // Past the quarter hours in between.
    s.step_forecast(4);
    let at = s.soundings.on.as_ref().and_then(|on| on.at);
    s.stage_sounding(at, status);
}

pub fn scene_live(s: &mut State, model: &str, hours: i64) {
    forecast::scene_live(s, model, Field::Radar, hours);
    s.toggle_sounding();
    s.sound(home_of(Example::Stormy));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::forecast::{HOUR_MS, Run};
    use crate::sounding::source::{Choice, Maker};

    const HIGH_PLAINS: &str = "2026-12-26T09:20[America/Denver]";

    fn staged(change: impl FnOnce(&mut Choice)) -> (State, Zoned) {
        let mut s = State::new();
        scene(&mut s, Example::Stormy);
        let mut shown = s.soundings.on.take().unwrap().shown.unwrap();
        change(&mut shown.choice);
        s.show_example_sounding(home_of(Example::Stormy), shown.choice, shown.column);
        (s, HIGH_PLAINS.parse().unwrap())
    }

    fn why(change: impl FnOnce(&mut Choice)) -> Vec<String> {
        let (s, now) = staged(change);
        reasons(&s, s.soundings.shown().unwrap(), &now)
    }

    #[test]
    fn it_always_says_which_model_run_and_hour_it_is_from() {
        let (s, now) = staged(|choice| choice.want.run = Run::new("2026-12-26T12:00:00Z".parse::<jiff::Timestamp>().unwrap().as_millisecond()));
        let shown = s.soundings.shown().unwrap();
        assert_eq!(cell(&s, shown, &now), "5 AM run \u{b7} 13 km cells, nearest 3.2 mi away");
    }

    #[test]
    fn over_an_average_it_says_it_is_one_forecast() {
        for (i, model) in MODELS.iter().enumerate().filter(|(_, model)| model.members().is_some()) {
            let (mut s, now) = staged(|choice| (choice.want.maker, choice.other) = (Maker::Gfs, Other::FewHeights));
            s.choose_model(i);
            let said = reasons(&s, s.soundings.shown().unwrap(), &now);
            assert_eq!(said[0], format!("This is one forecast, the GFS, and not the many that {} puts together on the map", model.name()));
        }
    }

    #[test]
    fn it_says_why_it_is_not_from_the_model_on_the_map() {
        assert_eq!(why(|_| {}), ["The HRRR on the map is read at only a few heights, so this is from the RAP, the coarser model it starts from"]);
        assert!(why(|choice| choice.other = Other::No).is_empty());
        let gfs = |other: Other| {
            let mut words = why(|choice| (choice.want.maker, choice.other) = (Maker::Gfs, other));
            assert_eq!(words.len(), 1);
            words.remove(0)
        };
        assert_eq!(gfs(Other::OffRap), "This spot is outside the RAP\u{2019}s area, so it\u{2019}s from the GFS");
        assert_eq!(gfs(Other::PastRap), "The RAP doesn\u{2019}t go this far ahead, so it\u{2019}s from the GFS");
        assert_eq!(gfs(Other::NoRap), "The RAP doesn\u{2019}t have this hour yet, so it\u{2019}s from the GFS");
        assert_eq!(gfs(Other::FewHeights), "The HRRR on the map has too few heights for this, so it\u{2019}s from the GFS");
    }

    #[test]
    fn an_older_run_never_stands_in_unsaid() {
        for (older, words) in [
            (Older::NotOut, ["The RAP doesn\u{2019}t have this hour from the ", " run on the map yet"]),
            (Older::TooShort, ["In the RAP, the ", " run on the map stops short of this hour"]),
        ] {
            let said = why(|choice| choice.older = older);
            assert!(said.len() == 2 && said[1].starts_with(words[0]) && said[1].ends_with(words[1]), "{said:?}");
        }
    }

    #[test]
    fn whatever_is_amiss_is_said_and_never_looks_like_the_hour_on_the_map() {
        let (mut s, now) = staged(|_| {});
        assert_eq!(standing(&s, &now), None, "nothing is");
        let old = forecast::when(s.forecast_ms().unwrap(), &now);
        s.step_forecast(4);
        let new = forecast::when(s.forecast_ms().unwrap(), &now);
        let at = s.soundings.on.as_ref().unwrap().at;
        let mut said = |status: Status| {
            s.stage_sounding(at, status);
            standing(&s, &now).unwrap()
        };
        let still = format!(". This is still {old}");
        assert_eq!(said(Status::Loading), (format!("Loading {new}{still}"), true));
        assert_eq!(said(Status::NotOut), (format!("{new} isn\u{2019}t out yet{still}"), true));
        assert_eq!(said(Status::Damaged), (format!("NOAA\u{2019}s file for {new} couldn\u{2019}t be read{still}"), true));
        assert_eq!(said(Status::ShutOut), (format!("NOAA\u{2019}s server is busy and turned this away. Trying again in five minutes{still}"), true));
        assert_eq!(said(Status::Playing), (format!("The map is playing{still}. Pause to load the hour on the map"), true));
        assert_eq!(said(Status::Offline), (format!("Can\u{2019}t connect. Trying again{still}"), true));
        assert_eq!(said(Status::Current), (format!("The nearest hour it has to {new}"), false));
    }

    #[test]
    fn with_nothing_to_show_yet_it_says_why() {
        let (mut s, now) = staged(|_| {});
        let at = s.soundings.on.take().unwrap().at;
        let hour = forecast::when(s.forecast_ms().unwrap(), &now);
        let mut said = |status: Status| {
            s.stage_sounding(at, status);
            standing(&s, &now).unwrap().0
        };
        assert_eq!(said(Status::Loading), format!("Loading the air above this spot for {hour}"));
        assert_eq!(said(Status::Offline), "Can\u{2019}t connect. Trying again");
        assert_eq!(said(Status::NotOut), format!("{hour} isn\u{2019}t out yet"));
        assert_eq!(said(Status::Nothing), "The model has nothing for this spot. Click somewhere else");
        assert_eq!(said(Status::Playing), "Pause the map to load the air above this spot");
    }

    #[test]
    fn it_reads_the_air_in_plain_words() {
        let read = |example: Example, units: Units| -> Vec<(String, String)> {
            let profile = example.profile();
            lines(units, &profile, profile.most_unstable().as_ref()).into_iter().map(|line| (format!("{}: {}", line.name, line.value), line.detail)).collect()
        };
        let stormy = read(Example::Stormy, Units::default());
        let said: Vec<&str> = stormy.iter().map(|line| line.0.as_str()).collect();
        assert_eq!(
            said,
            [
                "Freezing: Above 11,900 ft",
                "Storm energy: Extreme",
                "What holds it back: A weak cap",
                "Wind: Turns clockwise, much stronger aloft",
                "Moisture: 1.1 in if it all fell"
            ]
        );
        assert!(stormy[1].1.starts_with("Most-unstable CAPE 4,") && stormy[2].1.starts_with("CIN 39 J/kg"), "{stormy:?}");
        let capped = read(Example::Capped, scenes::METRIC);
        assert_eq!((capped[1].0.as_str(), capped[2].0.as_str()), ("Storm energy: Strong", "What holds it back: A strong cap"));
        let icy = read(Example::Icy, scenes::METRIC);
        assert_eq!((icy[0].0.as_str(), icy[1].0.as_str()), ("Freezing: Warm layer aloft", "Storm energy: None to speak of"));
        assert!(icy[0].1.contains("over freezing air at the ground"), "{icy:?}");
        assert!(icy.iter().all(|line| !line.0.starts_with("What holds it back")), "there's nothing to hold");
    }

    #[test]
    fn the_pointer_reads_the_diagram_and_never_below_the_ground() {
        let profile = Example::Stormy.profile();
        assert_eq!(pointed(Units::default(), &profile, 1000.0), "Below the ground");
        assert_eq!(pointed(scenes::METRIC, &profile, 500.0).split(" \u{b7} ").skip(1).collect::<Vec<_>>(), ["-13°", "dew point -29°", "SW 111 km/h"]);
    }

    #[test]
    fn a_scenes_sounding_is_for_the_hour_on_the_map() {
        let (s, _) = staged(|_| {});
        let valid_ms = s.soundings.shown().unwrap().choice.want.valid_ms();
        assert_eq!((Some(valid_ms), valid_ms % HOUR_MS), (s.forecast_ms(), 0));
    }
}
