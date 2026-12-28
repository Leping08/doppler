//! The bar of controls along the bottom: the past hour, what's on show, its scale, and what the radar sees under the pointer.
//! What else there is to choose comes in cards that rise from its buttons.

use super::*;

const GAP: f32 = 10.0;
const TIME_W: f32 = 200.0;
/// How wide the buttons are that every bar starts with, so that what's beside them lines up.
const START_W: f32 = playing::W + GAP + TIME_W;
/// The room beside them.
pub const REST_W: f32 = DOCK_W - 2.0 * DOCK_PAD - START_W - GAP;

pub fn view(s: &State) -> El {
    if s.forecast.on {
        return docked(s, forecast::dock(s));
    }
    if let Some(period) = s.rainfall.shown {
        return docked(s, rainfall::dock(s, period));
    }
    if s.is_satellite_view() {
        return docked(s, satellite::dock(s));
    }
    // A split map keeps each half's scale in its header.
    if s.is_split() {
        return docked(s, bar(s, "Radar", shown_time(s), row().w(START_W).child(compare::focus_button(s)).child(menus::shows(s)), compare::readout(s)));
    }
    let meaning = row().gap(26.0).items_center().child(legend(s, s.shown_product(), shown_value(s))).child(readout(s));
    docked(s, bar(s, "Radar", shown_time(s), menus::shows(s), meaning))
}

/// The past hour, and under it what's on show and what that means.
pub fn bar(s: &State, name: &'static str, time: Option<El>, shows: El, meaning: El) -> El {
    let hour = row()
        .key("timeline")
        .w_full()
        .h(28.0)
        .gap(GAP)
        .items_center()
        .child(playing::buttons(s))
        .child(row().w(TIME_W).gap(4.0).items_center().children(time).children(to_now(s)))
        .child(scrubber(s, REST_W));
    let below = row().w_full().h(34.0).gap(GAP).items_center().child(row().w(START_W).child(shows)).child(meaning.w(REST_W));
    col().key("dock").role("group").label(name).w(DOCK_W).h(dock_h(s)).px(DOCK_PAD).pt(6.0).gap(3.0).child(hour).child(below)
}

fn docked(s: &State, bar: El) -> El {
    row()
        .key("dock-place")
        .absolute(0.0, (s.window[1] - dock_h(s) - MARGIN - 2.0).max(0.0))
        .frame_motion(Anim::INSTANT)
        .w_full()
        .justify_center()
        .child(solid(glass(s.theme, bar).radius(14.0)).key("dock-surface").on_wheel(|_: &mut State, _, _| true))
}

/// What the echoes on show amount to under the pointer.
pub fn shown_value(s: &State) -> Option<f32> {
    if s.national { national_probe(s)?.0 } else { probe(s, s.product)?.value }
}

/// A control that's on or off, and says which.
pub fn switch(t: Theme, key: &'static str, name: &'static str, label: &'static str, on: bool, flip: fn(&mut State)) -> El {
    row()
        .key(key)
        .role("switch")
        .label(label)
        .checked(on)
        .h(24.0)
        .px(6.0)
        .gap(7.0)
        .items_center()
        .radius(7.0)
        .hover(t.tint(0.05))
        .focusable(true)
        .on_press(move |s: &mut State| flip(s))
        .child(text(name).font(CONTROL).color(t.ink()))
        .child(knob(t, on))
}

/// The past hour, with a mark for each frame. It fills in from the right as they load.
pub fn scrubber(s: &State, width: f32) -> El {
    const INSET: f32 = 7.0;
    let t = s.theme;
    let span = width - 2.0 * INSET;
    let place = |along: f32| INSET + along.clamp(0.0, 1.0) * span;
    let times = s.times();
    let count = times.len();
    let shown = s.shown_ms().map_or(1.0, |ms| s.along(ms));
    let mut track = el()
        .key("scrubber")
        .role("slider")
        .label("Time")
        .range_value(s.frame_index() as f64, 0.0, count.saturating_sub(1) as f64)
        .w(width)
        .h(28.0)
        .radius(8.0)
        .focusable(true)
        .on_step(|s: &mut State, by, _| s.step(by))
        .on_drag(|s: &mut State, d, tx| {
            tx.instant();
            s.scrub((d.x - INSET) / (d.w - 2.0 * INSET));
        });
    let note = match s.history() {
        // The clouds' own words are under it.
        History::Failed if s.is_satellite_view() => None,
        History::Failed => Some(("Past scans unavailable. Trying again.", t.amber())),
        History::Loading => Some(("Loading the past hour", t.soft())),
        History::Complete => None,
    };
    track = match note.filter(|_| count < 2) {
        Some((note, color)) => track.child(text(note).font(SMALL).color(color).absolute(INSET, 6.5).inert()),
        None => track.child(el().absolute(INSET, 12.5).w(span).h(3.0).radius(1.5).fill(t.tint(0.09)).inert()),
    };
    for ms in times {
        let x = place(s.along(ms));
        let mark = el().key(format!("mark-{ms}")).absolute(x - 1.0, 10.0).w(2.0).h(8.0).radius(1.0);
        track = track.child(mark.fill(t.tint(0.38)).frame_motion(Anim::INSTANT).inert());
    }
    if count > 0 {
        let knob = el().key("knob").absolute(place(shown) - 5.5, 8.5).size(11.0, 11.0).radius(5.5).fill(t.ink());
        track = track.child(knob.outline(2.0, 0.0, t.surface()).frame_motion(Anim::INSTANT).inert());
    }
    track
}

/// When the frame on show began, and how long ago.
fn shown_time(s: &State) -> Option<El> {
    let t = s.theme;
    let ms = s.shown_ms()?;
    let time = jiff::Timestamp::from_millisecond(ms).unwrap_or_default();
    let (color, note) = match (s.is_at_newest(), s.is_live()) {
        (true, true) => (t.live(), s.age().map_or_else(|| "Live".to_owned(), |age| format!("Live \u{b7} {}", ago(age)))),
        (true, false) => (t.amber(), s.age().map_or_else(|| "Latest".to_owned(), ago)),
        (false, _) => (t.amber(), ago((jiff::Timestamp::now().as_second() - time.as_second()).max(0))),
    };
    Some(time_button(s, ms, note, color))
}

/// The way back from the past, in sight while that's on show.
fn to_now(s: &State) -> Option<El> {
    let t = s.theme;
    let button = rows::button(t, "to-now", "Back to now").h(28.0).px(8.0).radius(8.0).fill(t.tint(0.08)).on_press(State::show_newest);
    (!s.is_at_newest()).then(|| button.help("Back to now").child(text("Now").font(CONTROL).color(t.ink())))
}

/// The time on show and a word on it, which opens how time goes by.
pub fn time_button(s: &State, ms: i64, note: String, color: Color) -> El {
    let clock = jiff::Timestamp::from_millisecond(ms).unwrap_or_default().to_zoned(jiff::tz::TimeZone::system()).strftime("%-I:%M %p").to_string();
    let spoken = format!("Showing {clock}, {note}. How fast time goes by");
    let words = row().gap(8.0).items_center().child(text(clock).font(CLOCK).color(s.theme.ink())).child(text(note).font(SMALL).color(color));
    menus::opener(s, "time", spoken, Open::Pace, words)
}

/// A product's scale, with a mark at the value under the pointer.
pub fn legend(s: &State, product: Product, value: Option<f32>) -> El {
    const STEPS: usize = 84;
    let t = s.theme;
    let (lo, hi) = product.range();
    let place = |value: f32| ((value - lo) / (hi - lo)).clamp(0.0, 1.0) * LEGEND_W;
    let mut bar = row().key("bar").absolute(0.0, 9.0).w(LEGEND_W).h(8.0).clip_rounded(4.0);
    for i in 0..STEPS {
        let [r, g, b, a] = product.color(lo + (i as f32 + 0.5) / STEPS as f32 * (hi - lo));
        bar = bar.child(el().w(LEGEND_W / STEPS as f32).h(8.0).fill(rgb([r, g, b]).alpha(a as f32 / 255.0)));
    }
    let mut scale = el().key("legend").inert().w(LEGEND_W).h(34.0).child(bar);
    for (at, tick) in product.ticks(s.units) {
        scale = scale
            .child(row().key(format!("tick-{tick}")).absolute(place(at) - 15.0, 20.0).w(30.0).justify_center().child(text(tick).font(TICK).color(t.soft())));
    }
    if let Some(value) = value {
        let marker = el().w(3.0).h(16.0).radius(1.5).fill(t.ink()).outline(1.5, 0.0, t.surface());
        scale = scale.child(marker.key("marker").absolute(place(value) - 1.5, 5.0).frame_motion(Anim::INSTANT));
    }
    scale
}

/// What the radar sees under the pointer.
pub struct Probe {
    pub value: Option<f32>,
    metres: f64,
    bearing: f64,
    /// The beam's height above sea level.
    up_m: f64,
}

pub fn probe(s: &State, product: Product) -> Option<Probe> {
    let at = s.camera.unproject(s.pointer?, s.size);
    let (metres, bearing) = geo::distance_bearing(s.site.at, at);
    let sweep = s.scan()?.sweeps[product.moment() as usize].as_ref().filter(|_| metres < RANGE_M)?;
    let [east, north] = s.motion_removed(product);
    let storm = (east as f64 * bearing.to_radians().sin() + north as f64 * bearing.to_radians().cos()) as f32;
    let value = sweep.sample(metres, bearing, s.unfold).map(|v| (v - storm) * product.per_unit());
    Some(Probe { value, metres, bearing, up_m: beam_m(s, at)? })
}

/// How high above sea level, in metres, the beam on show passes over a place, if it reaches there.
pub fn beam_m(s: &State, at: geo::Point) -> Option<f64> {
    let metres = geo::distance_bearing(s.site.at, at).0;
    // Either half's will do: they're scanned at the same tilt.
    let sweep = s.sweep().or(s.sweep_in(s.focus().across())).filter(|_| !s.national && !s.is_radar_hidden() && metres < RANGE_M)?;
    Some(sweep.beam_height_m(metres) + s.site.elevation_m as f64)
}

/// The national reflectivity under the pointer, and the nearest city.
pub fn national_probe(s: &State) -> Option<(Option<f32>, &'static str)> {
    let (mosaic, at) = (s.mosaic()?, s.camera.unproject(s.pointer?, s.size));
    crate::mosaic::covers(at).then(|| (mosaic.full.sample(at), nearest_city(at).name))
}

pub fn nearest_city(at: geo::Point) -> &'static geo::Place {
    const CITY: u32 = 40_000;
    let away = |p: &geo::Place| (p.at.x - at.x).hypot(p.at.y - at.y);
    PLACES.iter().take_while(|p| p.population >= CITY).min_by(|a, b| away(a).total_cmp(&away(b))).expect("some are embedded")
}

/// The value under the pointer and where that is, or what to know about the product.
fn readout(s: &State) -> El {
    let t = s.theme;
    let unsure = s.product == Product::StormRelative && is_motion_unknown(s);
    let (value, detail) = if s.national { national_words(s) } else { probe_words(s, unsure) };
    col()
        .key("readout")
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .gap(1.0)
        .child(text(value).font(VALUE).color(t.ink()))
        .child(text(detail).font(SMALL).color(if unsure { t.amber() } else { t.soft() }).w_full().truncate())
}

fn national_words(s: &State) -> (String, String) {
    match (national_probe(s), s.mosaic()) {
        (Some((value, city)), _) => (echo_words(s, value), format!("Near {city}")),
        (None, Some(_)) => ("dBZ".to_owned(), "All radars".to_owned()),
        (None, None) => waiting(),
    }
}

/// `unsure` says the motion to take off isn't known, which matters more than where the pointer is.
fn probe_words(s: &State, unsure: bool) -> (String, String) {
    match (probe(s, s.product), s.sweep()) {
        (Some(probe), _) if unsure => (echo_words(s, probe.value), about(s, s.product)),
        (Some(probe), _) => (echo_words(s, probe.value), whereabouts(s, &probe)),
        (None, Some(_)) => (s.product.unit(s.units).to_owned(), about(s, s.product)),
        (None, None) => waiting(),
    }
}

fn waiting() -> (String, String) {
    ("\u{2013}".to_owned(), "Waiting for radar".to_owned())
}

/// A value of the product on show, or that nothing came back.
pub fn echo_words(s: &State, value: Option<f32>) -> String {
    value.map_or_else(|| "No echo".to_owned(), |value| s.shown_product().format(value, s.units))
}

/// A product on show takes off the storm's motion, and there's none to take: it's plain velocity.
pub fn is_motion_unknown(s: &State) -> bool {
    !s.national && s.products().contains(&Product::StormRelative) && s.storm_motion().is_none()
}

/// How far a probe is from the radar, which way, and how high the beam is there.
pub fn whereabouts(s: &State, p: &Probe) -> String {
    format!("{} {} \u{b7} {}", s.units.rough_distance(p.metres), geo::compass(p.bearing), s.units.height(p.up_m))
}

/// What to know about a product on show while the pointer is elsewhere.
pub fn about(s: &State, product: Product) -> String {
    match product {
        Product::Reflectivity => "How heavy rain or snow is".to_owned(),
        Product::Velocity => if s.unfold || s.site.is_airport() { "Wind toward / away" } else { "As measured" }.to_owned(),
        Product::StormRelative => {
            let (name, [east, north]) = match s.storm_motion() {
                Some(Motion::Cell(v)) => (format!("Cell {}", s.cells.selected.as_deref().unwrap_or_default()), v),
                Some(Motion::Storm(v)) => ("Storm".to_owned(), v),
                Some(Motion::Nearest(v)) => ("Nearest".to_owned(), v),
                Some(Motion::Wind(v)) => ("Wind".to_owned(), v),
                None => return "Motion unknown".to_owned(),
            };
            let toward = geo::bearing(east as f64, north as f64);
            format!("{name} {} at {}", geo::compass(toward), s.units.wind(east.hypot(north) as f64))
        }
        Product::Correlation => "Low can mean debris".to_owned(),
        Product::SpectrumWidth => "Turbulence".to_owned(),
        Product::DifferentialReflectivity => "Drop shape".to_owned(),
    }
}
