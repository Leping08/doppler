//! The bar of controls along the bottom: the past hour and the tilt, the products, their scale, and what the radar sees
//! under the pointer.

use super::*;

pub fn view(s: &State) -> El {
    let t = s.theme;
    if s.forecast.on {
        return docked(s, forecast::dock(s));
    }
    if let Some(period) = s.rainfall.shown {
        return docked(s, rainfall::dock(s, period));
    }
    if s.is_satellite_view() {
        return docked(s, satellite::dock(s));
    }
    let smooth = switch(t, "smooth", "Smooth", "Smooth radar bins", s.smooth, |s| s.smooth = !s.smooth);
    let controls = row().w_full().h(34.0).items_center().children(dock_middle(s)).child(smooth);
    docked(s, col().key("dock").w(DOCK_W).h(dock_h(s)).px(DOCK_PAD).pt(6.0).gap(3.0).child(timeline(s)).child(controls))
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

/// The products, and what they show. A split map keeps each half's scale in its header.
fn dock_middle(s: &State) -> Vec<El> {
    if s.is_split() {
        return vec![compare::focus_button(s), products(s), spacer(), compare::readout(s)];
    }
    vec![products(s), spacer(), legend(s, s.shown_product(), shown_value(s)), spacer(), readout(s)]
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

/// What plays the past hour, the hour itself, the time on show, and one radar's tilt.
fn timeline(s: &State) -> El {
    const TILT_W: f32 = 92.0;
    const UNFOLD_W: f32 = 88.0;
    const GAP: f32 = 10.0;
    // A narrow window has the scan's age here.
    let time_w = if is_narrow(s) { 164.0 } else { 144.0 };
    let folds = s.can(Command::Dealias) && Side::BOTH.iter().any(|&side| s.product_in(side).moment() == Moment::Velocity);
    let extras = [(folds, UNFOLD_W), (!s.national, TILT_W)].into_iter().filter(|e| e.0).map(|e| e.1 + GAP).sum::<f32>();
    let track = DOCK_W - 2.0 * DOCK_PAD - playing::W - time_w - 2.0 * GAP - extras;
    let mut bar =
        row().key("timeline").w_full().h(28.0).gap(GAP).items_center().child(playing::buttons(s)).child(scrubber(s, track)).child(shown_time(s).w(time_w));
    if folds {
        bar = bar.child(switch(s.theme, "unfold", "Dealias", "Correct velocities past the radar's limit", s.unfold, |s| s.unfold = !s.unfold).w(UNFOLD_W));
    }
    if s.national { bar } else { bar.child(tilt_stepper(s).w(TILT_W)) }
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

/// When the frame on show began. Press it to return to the newest.
fn shown_time(s: &State) -> El {
    let t = s.theme;
    let Some(ms) = s.shown_ms() else { return el() };
    let time = jiff::Timestamp::from_millisecond(ms).unwrap_or_default();
    let (color, note) = match (s.is_at_newest(), s.is_live()) {
        (true, true) => (t.live(), s.age().filter(|_| is_narrow(s)).map_or_else(|| "Live".to_owned(), |age| format!("Live \u{b7} {}", ago(age)))),
        (true, false) => (t.amber(), s.age().map_or_else(|| "Latest".to_owned(), ago)),
        (false, _) => (t.amber(), ago((jiff::Timestamp::now().as_second() - time.as_second()).max(0))),
    };
    time_button(s, ms, note, color, "scan")
}

/// The time on show and a word on it, which goes back to the newest of `what` is on show.
pub fn time_button(s: &State, ms: i64, note: String, color: Color, what: &str) -> El {
    let t = s.theme;
    let clock = jiff::Timestamp::from_millisecond(ms).unwrap_or_default().to_zoned(jiff::tz::TimeZone::system()).strftime("%-I:%M %p").to_string();
    row()
        .key("time")
        .role("button")
        .label(format!("Showing {clock}, {note}. Return to the newest {what}"))
        .h(28.0)
        .px(8.0)
        .gap(8.0)
        .items_center()
        .radius(8.0)
        .hover(t.tint(if s.is_at_newest() { 0.0 } else { 0.05 }))
        .focusable(true)
        .on_press(State::show_newest)
        .child(text(clock).font(CLOCK).color(t.ink()))
        .child(text(note).font(SMALL).color(color))
}

fn tilt_stepper(s: &State) -> El {
    let t = s.theme;
    let index = s.tilt_index();
    let (up, down) = (index.is_some_and(|i| i + 1 < s.radar.tilts.len()), index.is_some_and(|i| i > 0));
    let arrow = |key: &'static str, label: &'static str, on: bool, points: Vec<[f32; 2]>, by: i32| {
        let color = if on { t.ink() } else { t.soft().alpha(0.35) };
        row()
            .key(key)
            .role("button")
            .label(label)
            .disabled(!on)
            .size(24.0, 20.0)
            .items_center()
            .justify_center()
            .radius(6.5)
            .hover(t.tint(if on { 0.07 } else { 0.0 }))
            .focusable(true)
            .on_press(move |s: &mut State| s.step_tilt(by))
            .child(canvas(Shape::new().stroke(points, 1.6, color)).size(10.0, 10.0))
    };
    row()
        .key("tilt")
        .role("group")
        .label(format!("Tilt {:.1} degrees", s.radar.tilt))
        .h(24.0)
        .px(2.0)
        .items_center()
        .radius(7.0)
        .fill(t.tint(0.05))
        .child(arrow("tilt-down", "Lower tilt", down, vec![[1.5, 3.5], [5.0, 7.0], [8.5, 3.5]], -1))
        .child(row().grow(1.0).justify_center().child(text(format!("{:.1}\u{b0}", s.radar.tilt)).font(CLOCK).color(t.ink())))
        .child(arrow("tilt-up", "Higher tilt", up, vec![[1.5, 6.5], [5.0, 3.0], [8.5, 6.5]], 1))
}

/// What the radar measures, to choose one from.
fn products(s: &State) -> El {
    let mut group = segments(s.theme, "products", if s.is_split() { format!("Product in the {} half", s.focus().word()) } else { "Product".to_owned() });
    for product in Product::ALL {
        group = group.child(product_button(s, product));
    }
    group
}

fn product_button(s: &State, product: Product) -> El {
    let (t, name) = (s.theme, product.name());
    let (on, measured) = (s.is_on(Command::Show(product)) == Some(true), s.can(Command::Show(product)));
    let ink = if on {
        t.ink()
    } else if measured {
        t.soft()
    } else {
        t.soft().alpha(0.35)
    };
    row()
        .key(name)
        .role("radio")
        .label(name)
        .help(if measured { name.to_owned() } else { format!("{name} isn\u{2019}t measured by airport radars") })
        .checked(on)
        .disabled(!measured)
        .h(23.0)
        .px(8.0)
        .items_center()
        .radius(6.0)
        .fill(if on { t.chosen() } else { t.tint(0.0) })
        .hover(t.tint(if on || !measured { 0.0 } else { 0.04 }))
        .focusable(true)
        .on_press(move |s: &mut State| s.choose(product))
        .child(text(product.short_name()).font(CONTROL).color(ink))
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
        .w(128.0)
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
        Product::Reflectivity => "Echo strength".to_owned(),
        Product::Velocity => if s.unfold || s.site.is_airport() { "Toward / away" } else { "As measured" }.to_owned(),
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
