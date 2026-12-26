//! The bar of controls along the bottom: the past hour and the tilt, the products, their scale, and what the radar sees
//! under the pointer.

use super::*;

pub fn view(s: &State) -> El {
    let t = s.theme;
    if s.forecast.on {
        return docked(s, forecast::dock(s));
    }
    let raining = s.rainfall.shown.is_some();
    let controls = row().w_full().h(34.0).items_center().children(dock_middle(s)).child(
        switch(t, "smooth", "Smooth", "Smooth radar bins", s.smooth, |s| s.smooth = !s.smooth),
    );
    let bar = col().key("dock").w(DOCK_W).h(dock_h(s)).px(DOCK_PAD).pt(6.0).gap(3.0).child(if raining { rainfall::instead_of_timeline(t) } else { timeline(s) }).child(controls);
    docked(s, bar)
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
    if s.rainfall.shown.is_some() {
        return vec![products(s), spacer()];
    }
    let value = match s.national {
        true => national_probe(s).and_then(|p| p.0),
        false => probe(s, s.product).and_then(|p| p.value),
    };
    vec![products(s), spacer(), legend(s, s.shown_product(), value), spacer(), readout(s)]
}

pub fn switch(t: Theme, key: &'static str, name: &'static str, label: &'static str, on: bool, flip: fn(&mut State)) -> El {
    row()
        .key(key)
        .role("switch")
        .label(label)
        .checked(on)
        .h(24.0)
        .px(8.0)
        .items_center()
        .radius(7.0)
        .fill(t.tint(if on { 0.09 } else { 0.0 }))
        .hover(t.tint(0.04))
        .focusable(true)
        .on_press(move |s: &mut State| flip(s))
        .child(text(name).font(CONTROL).color(if on { t.ink() } else { t.soft() }))
}

/// Play, the past hour, the time on show, and one radar's tilt.
fn timeline(s: &State) -> El {
    let t = s.theme;
    const PLAY_W: f32 = 28.0;
    const TIME_W: f32 = 144.0;
    const TILT_W: f32 = 92.0;
    const UNFOLD_W: f32 = 58.0;
    const GAP: f32 = 10.0;
    let folds = s.can(Command::Dealias) && Side::BOTH.iter().any(|&side| s.product_in(side).moment() == Moment::Velocity);
    let extras = [(folds, UNFOLD_W), (!s.national, TILT_W)].into_iter().filter(|e| e.0).map(|e| e.1 + GAP).sum::<f32>();
    let track = DOCK_W - 2.0 * DOCK_PAD - PLAY_W - TIME_W - 2.0 * GAP - extras;
    let mut bar = row()
        .key("timeline")
        .w_full()
        .h(28.0)
        .gap(GAP)
        .items_center()
        .child(play_button(s).w(PLAY_W))
        .child(scrubber(s, track))
        .child(shown_time(s).w(TIME_W));
    if folds {
        bar = bar.child(switch(t, "unfold", "Dealias", "Correct velocities past the radar's limit", s.unfold, |s| s.unfold = !s.unfold).w(UNFOLD_W));
    }
    if s.national { bar } else { bar.child(tilt_stepper(s).w(TILT_W)) }
}

pub fn play_button(s: &State) -> El {
    let t = s.theme;
    let ready = s.can(Command::Play);
    let playing = s.is_on(Command::Play) == Some(true);
    let color = if ready { t.ink() } else { t.soft().alpha(0.5) };
    let icon = if playing {
        Shape::new().rounded_rect([1.5, 1.0, 3.2, 10.0], 1.0, color).rounded_rect([7.3, 1.0, 3.2, 10.0], 1.0, color)
    } else {
        Shape::new().fill(vec![[2.0, 0.8], [11.0, 6.0], [2.0, 11.2]], color)
    };
    row()
        .key("play")
        .role("button")
        .label(if playing { "Pause" } else if s.forecast.on { "Play the forecast" } else { "Play the past hour" })
        .disabled(!ready)
        .h(28.0)
        .items_center()
        .justify_center()
        .radius(8.0)
        .hover(t.tint(0.06))
        .press(t.tint(0.1))
        .focusable(true)
        .on_press(|s: &mut State, tx: &mut Tx| s.run(Command::Play, tx))
        .child(canvas(icon).size(12.0, 12.0))
}

/// The past hour, with a mark for each frame. It fills in from the right as they load.
fn scrubber(s: &State, width: f32) -> El {
    let t = s.theme;
    const INSET: f32 = 7.0;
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
    let clock = time.to_zoned(jiff::tz::TimeZone::system()).strftime("%-I:%M %p").to_string();
    let (color, note) = match (s.at_newest(), s.is_live()) {
        (true, true) => (t.live(), "Live".to_owned()),
        (true, false) => (t.amber(), s.age().map_or_else(|| "Latest".to_owned(), ago)),
        (false, _) => (t.amber(), ago((jiff::Timestamp::now().as_second() - time.as_second()).max(0))),
    };
    row()
        .key("time")
        .role("button")
        .label(format!("Showing {clock}, {note}. Return to the newest scan"))
        .h(28.0)
        .px(8.0)
        .gap(8.0)
        .items_center()
        .radius(8.0)
        .hover(t.tint(if s.at_newest() { 0.0 } else { 0.05 }))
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

fn products(s: &State) -> El {
    let t = s.theme;
    let mut group = segments(t, "products", if s.is_split() { format!("Product in the {} half", s.focus().word()) } else { "Product".to_owned() });
    for product in Product::ALL {
        let on = s.is_on(Command::Show(product)) == Some(true);
        let measured = s.can(Command::Show(product));
        group = group.child(
            row()
                .key(product.name())
                .role("radio")
                .label(product.name())
                .help(if measured { product.name().to_owned() } else { format!("{} isn\u{2019}t measured by airport radars", product.name()) })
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
                .child(text(product.short_name()).font(CONTROL).color(if on { t.ink() } else if measured { t.soft() } else { t.soft().alpha(0.35) })),
        );
    }
    group
}

/// A product's scale, with a mark at the value under the pointer.
pub fn legend(s: &State, product: Product, value: Option<f32>) -> El {
    let t = s.theme;
    const STEPS: usize = 84;
    let (lo, hi) = product.range();
    let place = |value: f32| ((value - lo) / (hi - lo)).clamp(0.0, 1.0) * LEGEND_W;
    let mut bar = row().key("bar").absolute(0.0, 9.0).w(LEGEND_W).h(8.0).clip_rounded(4.0);
    for i in 0..STEPS {
        let [r, g, b, a] = product.color(lo + (i as f32 + 0.5) / STEPS as f32 * (hi - lo));
        bar = bar.child(el().w(LEGEND_W / STEPS as f32).h(8.0).fill(rgb([r, g, b]).alpha(a as f32 / 255.0)));
    }
    let mut scale = el().key("legend").inert().w(LEGEND_W).h(34.0).child(bar);
    for (at, tick) in product.ticks(s.units) {
        scale = scale.child(
            row()
                .key(format!("tick-{tick}"))
                .absolute(place(at) - 15.0, 20.0)
                .w(30.0)
                .justify_center()
                .child(text(tick).font(TICK).color(t.soft())),
        );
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
    let sweep = s.sweep().or(s.sweep_in(s.focus().across())).filter(|_| !s.national && !s.radar_hidden() && metres < RANGE_M)?;
    Some(sweep.beam_height_m(metres) + s.site.elevation_m as f64)
}

/// The national reflectivity under the pointer, and the nearest city.
fn national_probe(s: &State) -> Option<(Option<f32>, &'static str)> {
    let (mosaic, at) = (s.mosaic()?, s.camera.unproject(s.pointer?, s.size));
    crate::mosaic::covers(at).then(|| (mosaic.full.sample(at), nearest_city(at).name))
}

pub fn nearest_city(at: geo::Point) -> &'static geo::Place {
    const CITY: u32 = 40_000;
    let away = |p: &geo::Place| (p.at.x - at.x).hypot(p.at.y - at.y);
    PLACES.iter().take_while(|p| p.population >= CITY).min_by(|a, b| away(a).total_cmp(&away(b))).expect("some are embedded")
}

fn readout(s: &State) -> El {
    let unsure = s.product == Product::StormRelative && motion_unknown(s);
    let t = s.theme;
    let echo = |v: Option<f32>| v.map_or_else(|| "No echo".to_owned(), |v| s.shown_product().format(v, s.units));
    let (value, detail) = match (probe(s, s.product), s.sweep()) {
        _ if s.national => match (national_probe(s), s.mosaic()) {
            (Some((value, city)), _) => (echo(value), format!("Near {city}")),
            (None, Some(_)) => ("dBZ".to_owned(), "All radars".to_owned()),
            (None, None) => ("\u{2013}".to_owned(), "Waiting for radar".to_owned()),
        },
        (Some(p), _) if unsure => (echo(p.value), about(s, s.product)),
        (Some(p), _) => (echo(p.value), whereabouts(s, &p)),
        (None, Some(_)) => (s.product.unit(s.units).to_owned(), about(s, s.product)),
        (None, None) => ("\u{2013}".to_owned(), "Waiting for radar".to_owned()),
    };
    col()
        .key("readout")
        .w(128.0)
        .gap(1.0)
        .child(text(value).font(VALUE).color(t.ink()))
        .child(text(detail).font(SMALL).color(if unsure { t.amber() } else { t.soft() }).w_full().truncate())
}

/// A product on show takes off the storm's motion, and there's none to take: it's plain velocity.
pub fn motion_unknown(s: &State) -> bool {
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
