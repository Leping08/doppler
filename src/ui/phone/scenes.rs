//! States to photograph a phone from, and the phone's own marks around them.

use super::*;

type Scene = (&'static str, fn(&mut State));

/// After a scene made for the Mac's window, which leaves its size and its pointer behind.
fn on_the_phone(s: &mut State) {
    if s.window[0] == 0.0 {
        s.window = asked_size().unwrap_or([411.0, 918.0]);
    }
    s.size = s.map_size();
    s.pointer = None;
}

/// The size a picture was asked for, since a scene is set before anything is laid out.
fn asked_size() -> Option<[f32; 2]> {
    let size = std::env::args().skip_while(|arg| arg != "--size").nth(1)?;
    let (w, h) = size.split_once('x')?;
    Some([w.parse().ok()?, h.parse().ok()?])
}

/// How large words are in a picture of a phone.
pub fn words() -> Option<f32> {
    std::env::var("DOPPLER_PHONE").ok().filter(|_| is_pictured())?.parse().ok()
}

/// What a phone's glass has that an app must keep clear of.
pub struct Phone {
    /// How deep the strip with the clock and the camera is.
    strip: f32,
    /// How far the middle of the camera is from the edge, and its radius.
    camera: [f32; 2],
    corner: f32,
}

/// A Pixel 10 Pro, as measured on one at the size it's sold set to, 411 by 918.
const PIXEL: Phone = Phone { strip: 65.5, camera: [32.8, 15.7], corner: 50.3 };
/// A smaller, cheaper phone.
const SMALL: Phone = Phone { strip: 38.0, camera: [19.0, 12.0], corner: 30.0 };
const GESTURES: f32 = 24.0;

impl Phone {
    pub fn like(s: &State) -> &'static Phone {
        if s.window[0].min(s.window[1]) > 380.0 { &PIXEL } else { &SMALL }
    }

    /// On its side the clock goes, to leave more of the map, and the camera is at the left.
    pub fn pads(&self, sideways: bool) -> [f32; 4] {
        if sideways { [0.0, 0.0, GESTURES, self.strip] } else { [self.strip, 0.0, GESTURES, 0.0] }
    }
}

/// Puts the map where it was heading.
fn land(s: &mut State) {
    s.camera = s.bound_for();
    s.moving.stop();
}

fn no_warnings(s: &mut State) {
    s.warnings.stage(Vec::new());
    s.staged = true;
}

/// One radar's rain with clouds under it.
fn clouded(s: &mut State) {
    crate::satellite::example(s);
    on_the_phone(s);
    no_warnings(s);
    s.camera = geo::Camera { center: s.site.at, zoom: 15.2 };
}

pub const SCENES: &[Scene] = &[
    ("phone-radar", |s| {
        clouded(s);
    }),
    ("phone-value", |s| {
        clouded(s);
        let storm = geo::destination(s.site.at, 62_000.0, 228.0);
        s.pointer = Some(s.camera.project(storm, s.size));
    }),
    ("phone-satellite", |s| {
        crate::satellite::example_of(s, Clouds::Infrared, false);
        s.show_satellite();
        on_the_phone(s);
        no_warnings(s);
    }),
    ("phone-rainfall", |s| {
        rainfall::scene(s, Source::Gauges, 1);
        on_the_phone(s);
        s.camera = geo::Camera::around(s.site.at, 190_000.0, s.size);
    }),
    ("phone-forecast", forecasting),
    ("phone-fields", |s| {
        forecasting(s);
        s.open = Some(Open::Fields);
    }),
    ("phone-models", |s| {
        forecasting(s);
        s.open = Some(Open::Models);
    }),
    ("phone-warnings", |s| {
        warned(s);
        s.list_open = true;
        let [x, y] = clear_of_sheet(s);
        s.camera.pan(x, y);
    }),
    ("phone-warned", warned),
    ("phone-warned-here", |s| {
        warned(s);
        let tornado = s.warnings.list.iter().find(|w| w.kind == Kind::Tornado).and_then(Warning::center);
        s.places.extend(tornado.map(|at| Place::new("School", at)));
    }),
    ("phone-warned-elsewhere", elsewhere),
    ("phone-warned-elsewhere-list", |s| {
        elsewhere(s);
        s.list_open = true;
    }),
    ("phone-warned-nowhere-known", |s| {
        warned(s);
        s.places.clear();
    }),
    ("phone-others-off", |s| {
        warnings::others_off(s, |_| false);
        on_the_phone(s);
        s.list_open = false;
    }),
    ("phone-others-off-tornado", |s| {
        warnings::others_off(s, |kind| kind == Kind::Tornado);
        on_the_phone(s);
        s.list_open = false;
    }),
    ("phone-others-off-list", |s| {
        warnings::others_off(s, |kind| kind == Kind::Tornado);
        on_the_phone(s);
    }),
    ("phone-warning", |s| {
        super::super::scenes::stage_storm(s, &[(-28.0, -6.0)]);
        on_the_phone(s);
        let key = s.warnings.list[0].key.clone();
        s.select(&key);
        s.camera = geo::Camera::around(s.warnings.list[0].center().unwrap_or(s.site.at), 70_000.0, s.size);
        let [x, y] = clear_of_sheet(s);
        s.camera.pan(x, y);
    }),
    ("phone-layers", |s| {
        clouded(s);
        s.open = Some(Open::Layers);
    }),
    ("phone-products", |s| {
        clouded(s);
        s.open = Some(Open::Fields);
    }),
    ("phone-week-from", |s| {
        on_the_phone(s);
        week::scenes::way_in(s);
    }),
    ("phone-week", |s| {
        on_the_phone(s);
        week::scenes::week(s);
    }),
    ("phone-week-day", |s| {
        on_the_phone(s);
        week::scenes::day(s);
    }),
    ("phone-week-evening", |s| {
        on_the_phone(s);
        week::scenes::evening(s);
    }),
    ("phone-week-old", |s| {
        on_the_phone(s);
        week::scenes::old(s);
    }),
    ("phone-week-cut-off", |s| {
        on_the_phone(s);
        week::scenes::cut_off(s);
    }),
    ("phone-week-never-came", |s| {
        on_the_phone(s);
        week::scenes::never_came(s);
    }),
    ("phone-week-abroad", |s| {
        on_the_phone(s);
        week::scenes::abroad(s);
    }),
    ("phone-week-at-sea", |s| {
        on_the_phone(s);
        week::scenes::at_sea(s);
    }),
    ("phone-week-lost", |s| {
        on_the_phone(s);
        week::scenes::lost(s);
    }),
    ("phone-more", |s| {
        clouded(s);
        s.open = Some(Open::More);
    }),
    ("phone-go-to", |s| {
        places::scene(s);
        on_the_phone(s);
        (s.editing, s.open) = (None, Some(Open::GoTo));
    }),
    ("phone-places", |s| {
        places::scene(s);
        on_the_phone(s);
        s.editing = None;
    }),
    ("phone-time", |s| {
        clouded(s);
        s.open = Some(Open::Pace);
    }),
    ("phone-section", |s| {
        section::scene(s);
        on_the_phone(s);
        no_warnings(s);
        s.show_ruled();
        land(s);
    }),
    ("phone-section-start", |s| {
        clouded(s);
        s.section = Some(Default::default());
    }),
    ("phone-sounding", |s| {
        sounding::scene(s, crate::sounding::example::Example::Stormy);
        on_the_phone(s);
        if let Some(at) = s.soundings.on.as_ref().and_then(|on| on.at) {
            show_clear(s, at);
        }
        land(s);
    }),
    ("phone-many", |s| {
        forecast::scene_many(s, "refs", Field::Radar);
        on_the_phone(s);
        s.camera = geo::Camera::around(geo::Point::from_lat_lon(39.5, -94.5), 560_000.0, s.size);
        s.open = Some(Open::Fields);
    }),
    ("phone-hour", |s| {
        crate::satellite::example_of(s, Clouds::Infrared, false);
        s.show_satellite();
        on_the_phone(s);
        no_warnings(s);
        s.open = Some(Open::Hour);
    }),
    ("phone-measure", |s| {
        clouded(s);
        let ends = [250.0, 120.0].map(|bearing| Some(geo::destination(s.site.at, 60_000.0, bearing)));
        s.measure = Some(crate::measuring::Measure { from: ends[0], to: ends[1], grip: None });
    }),
    ("phone-pick", |s| {
        clouded(s);
        (s.open, s.editing) = (Some(Open::Places), Some(crate::places::Editing::Picking));
    }),
    ("phone-name", |s| {
        clouded(s);
        s.name_place(s.site.at);
    }),
    ("phone-nearby", |s| {
        clouded(s);
        s.step_radar(1);
    }),
    ("phone-compare", |s| {
        compare::scene(s);
        on_the_phone(s);
        s.camera = geo::Camera::around(s.site.at, 120_000.0, s.size);
    }),
    ("phone-sun", |s| {
        sun::scene(s);
        on_the_phone(s);
    }),
    ("phone-sun-layers", |s| {
        sun::scene(s);
        on_the_phone(s);
        s.open = Some(Open::Layers);
    }),
    ("phone-cell", |s| {
        super::super::scenes::cells(s);
        on_the_phone(s);
    }),
    ("phone-offline", |s| {
        warned(s);
        crate::recovery::outage(s);
    }),
];

fn forecasting(s: &mut State) {
    forecast::scene(s, Field::Radar);
    on_the_phone(s);
    s.camera = geo::Camera::around(geo::Point::from_lat_lon(39.5, -94.5), 560_000.0, s.size);
}

fn warned(s: &mut State) {
    warnings::scene(s);
    on_the_phone(s);
    s.list_open = false;
    s.camera = geo::Camera::around(geo::Point::from_lat_lon(38.3, -77.6), 190_000.0, s.size);
}

/// The same warnings, seen from Florida.
fn elsewhere(s: &mut State) {
    warned(s);
    let zones = ["FLC095", "FLZ045", "fire/FLZ045"].map(str::to_owned).to_vec();
    let home = geo::Point::from_lat_lon(28.54, -81.38);
    s.places = vec![Place { zones, ..Place::new("Home", home) }];
    s.camera = geo::Camera::around(home, 190_000.0, s.size);
}

/// The clock, camera, gesture bar and round corners of the phone itself, so that a picture shows what they'd cover.
pub fn the_phones_own(s: &State) -> El {
    let ([w, h], phone) = (s.window, Phone::like(s));
    let ink = if s.theme == Theme::Light { Color::srgb(0x10131a) } else { Color::srgb(0xffffff) };
    let black = Color::srgb(0x000000);
    let r = phone.corner;
    // What's outside a quarter circle, at each corner.
    let curve: Vec<[f32; 2]> =
        (0..=16).map(|i| (i as f32 / 16.0 * std::f32::consts::FRAC_PI_2).sin_cos()).map(|(sin, cos)| [r - r * sin, r - r * cos]).collect();
    let corner = |x: f32, y: f32| {
        let flip = |p: [f32; 2]| [if x > 0.0 { r - p[0] } else { p[0] }, if y > 0.0 { r - p[1] } else { p[1] }];
        let outline: Vec<_> = std::iter::once([0.0, 0.0]).chain(curve.iter().copied()).map(flip).collect();
        canvas(Shape::new().fill(outline, black)).absolute(x, y).size(r, r)
    };
    let mut marks = over_map("the-phones-own");
    marks = marks.child(el().absolute((w - 108.0) / 2.0, h - 14.0).size(108.0, 4.0).radius(2.0).fill(ink.alpha(0.85)));
    marks = marks.child(corner(0.0, 0.0)).child(corner(w - r, 0.0)).child(corner(0.0, h - r)).child(corner(w - r, h - r));
    let [middle, reach] = phone.camera;
    let hole = el().size(2.0 * reach, 2.0 * reach).radius(reach).fill(black);
    if is_sideways(s) {
        return marks.child(hole.absolute(middle - reach, h / 2.0 - reach));
    }
    let small = |words: &str| text(words.to_owned()).font(TextStyle::new(14.0, 600.0)).color(ink).text_stroke(1.4, s.theme.name_halo());
    marks
        .child(hole.absolute(w / 2.0 - reach, middle - reach))
        .child(small("2:08").absolute(28.0, middle - 9.0))
        .child(small("5G  82%").absolute(w - 84.0, middle - 9.0))
}
