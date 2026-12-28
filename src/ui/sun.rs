//! The sun on the map: names for the line where it's rising or setting and, if asked for, a card with its
//! times at a place and a dial around that place with its bearings.

use super::*;
use crate::sun::{Clock, Day, HORIZON, Look, Spot, Sun, TWILIGHT};

const W: f32 = 256.0;
const PAD: f32 = 12.0;
const HEAD_H: f32 = 24.0;
const ROW_H: f32 = 18.0;
/// The room a name on the line takes.
const NAME_W: f32 = 104.0;
const NAME_H: f32 = 22.0;
/// The room a cross-section needs beside the card.
const SECTION_W: f32 = 420.0;

const SUN: &str = "M7 4.4A2.6 2.6 0 1 1 7 9.6A2.6 2.6 0 1 1 7 4.4ZM7 0.8V1.9M7 12.1V13.2M0.8 7H1.9M12.1 7H13.2M2.6 2.6L3.4 3.4M10.6 10.6L11.4 11.4M2.6 11.4L3.4 10.6M10.6 3.4L11.4 2.6";
const MOON: &str = "M12.2 8.6A5.6 5.6 0 1 1 5.4 1.8A4.4 4.4 0 0 0 12.2 8.6Z";

/// What there is to say about the sun at a place.
struct Told {
    spot: Spot,
    look: Look,
    day: Day,
    rows: Vec<Row>,
}

struct Row {
    name: &'static str,
    /// Rising and setting have the colours of their line on the map.
    color: Option<Color>,
    value: String,
    bearing: Option<f64>,
}

fn told(s: &State) -> Option<Told> {
    let (spot, ms) = (s.sun_spot()?, s.sun_ms());
    let clock = s.sun_clock(&spot);
    let (day, today) = s.sun_day(&spot, &clock);
    let look = Sun::at(ms).look(spot.at);
    let rows = rows(s.theme, &spot, look, &day, |ms| clock.write(ms, today), &clock);
    Some(Told { spot, look, day, rows })
}

fn rows(t: Theme, spot: &Spot, look: Look, day: &Day, write: impl Fn(i64) -> String, clock: &Clock) -> Vec<Row> {
    let plain = |name, value: String| Row { name, color: None, value, bearing: None };
    let event = |name, color, ms: i64| Row { name, color: Some(color), value: write(ms), bearing: Some(Sun::at(ms).look(spot.at).bearing) };
    // Straight up is no direction.
    let bearing = (look.height < 89.0).then_some(look.bearing);
    let mut rows = vec![Row { name: "Sun", color: None, value: height(look.height), bearing }];
    rows.extend(day.dawn.map(|ms| plain("Dawn", write(ms))));
    rows.extend(day.sunrise.map(|ms| event("Sunrise", t.sunrise(), ms)));
    rows.extend(day.sunset.map(|ms| event("Sunset", t.sunset(), ms)));
    if day.sunrise.is_none() && day.sunset.is_none() {
        rows.push(plain("Today", format!("The sun doesn\u{2019}t {}", if day.sunny { "set" } else { "rise" })));
    }
    rows.extend(day.dusk.map(|ms| plain("Dusk", write(ms))));
    let minutes = day.sunlit().map_or(0, |(from, until)| (until - from + 30_000) / 60_000);
    if day.sunrise.is_some() || day.sunset.is_some() {
        rows.push(plain("Daylight", format!("{} hr {} min", minutes / 60, minutes % 60)));
    }
    if clock.borrowed {
        rows.push(plain("Zone", format!("Your {}\u{2019}s time zone", platform::MACHINE)));
    }
    rows
}

fn height(up: f64) -> String {
    match up.round() {
        0.0 => "On the horizon".to_owned(),
        up if up > 0.0 => format!("{up:.0}\u{b0} high"),
        down => format!("{:.0}\u{b0} below horizon", -down),
    }
}

/// Day, twilight or night, by the sun's height.
fn light(up: f64) -> &'static str {
    match up {
        HORIZON.. => "Day",
        TWILIGHT.. => "Twilight",
        _ => "Night",
    }
}

// ---- the marks

/// The dial, the line's names, and where the sun is overhead. Each marks where it is as `taken`.
pub fn marks(s: &State, taken: &mut Vec<[f32; 4]>) -> El {
    let layer = el().key("sun").absolute(0.0, 0.0).w_full().h_full().inert();
    let (Some(sun), Some(told)) = (s.sun(), told(s)) else { return layer };
    let h = card_h(&told);
    let card = card_at(s, h).map(|[x, y]| [x, y, x + W, y + h]);
    let layer = layer.children(s.layers.sun_ring.then(|| dial(s, &told, taken)));
    let layer = layer.children(names(s, sun, card, taken));
    layer.children(overhead(s, sun, taken))
}

/// Marks where the sun is straight overhead, if that's in view.
fn overhead(s: &State, sun: Sun, taken: &mut Vec<[f32; 4]>) -> Option<El> {
    let t = s.theme;
    let [x, y] = s.camera.project(sun.overhead(), s.size);
    if !card::on_map(s, [x, y]) {
        return None;
    }
    taken.push([x - 14.0, y - 14.0, x + 14.0, y + 32.0]);
    let shape = Shape::new().stroke_svg(SUN, 3.2, LineCap::Round, t.surface()).stroke_svg(SUN, 1.4, LineCap::Round, t.sunrise());
    let name = text("Sun overhead").font(NAMES).color(t.ink()).text_stroke(1.6, t.name_halo());
    let place = col().key("overhead").absolute(x - 60.0, y - 7.0).w(120.0).gap(3.0).items_center().frame_motion(Anim::INSTANT);
    Some(place.child(canvas(shape).size(14.0, 14.0)).child(name))
}

/// The sky as seen from the place, with the horizon as its rim and straight up in the middle: the sun's
/// way across it today, from where it rises to where it sets, and where it is now.
fn dial(s: &State, told: &Told, taken: &mut Vec<[f32; 4]>) -> El {
    const R: f32 = 42.0;
    const ROOM: f32 = 16.0;
    const MIDDLE: f32 = R + ROOM;
    const STEPS: i64 = 32;
    let t = s.theme;
    let [x, y] = s.camera.project(told.spot.at, s.size);
    let spot = |bearing: f64, out: f32| [MIDDLE + out * bearing.to_radians().sin() as f32, MIDDLE - out * bearing.to_radians().cos() as f32];
    let in_sky = |look: Look| spot(look.bearing, R * (1.0 - look.height.max(0.0) as f32 / 90.0));
    let at = |ms: i64| Sun::at(ms).look(told.spot.at);
    let ring = |[x, y]: [f32; 2], r: f32| format!("M{} {y}A{r} {r} 0 1 1 {} {y}A{r} {r} 0 1 1 {} {y}Z", x - r, x + r, x - r);
    let rim = ring([MIDDLE; 2], R);
    let mut shape = Shape::new().stroke_svg(&rim, 3.4, LineCap::Round, t.surface().alpha(0.6)).stroke_svg(&rim, 1.2, LineCap::Round, t.ink().alpha(0.6));
    if let Some((from, until)) = told.day.sunlit() {
        let way: Vec<[f32; 2]> = (0..=STEPS).map(|i| in_sky(at(from + (until - from) * i / STEPS))).collect();
        shape = shape.stroke(way.clone(), 3.4, t.surface().alpha(0.6)).stroke(way, 1.4, t.sunrise().alpha(0.9));
    }
    for (ms, color) in [(told.day.sunrise, t.sunrise()), (told.day.sunset, t.sunset())] {
        let Some(ms) = ms else { continue };
        let bearing = at(ms).bearing;
        let tick = vec![spot(bearing, R - 6.0), spot(bearing, R + 6.0)];
        shape = shape.stroke(tick.clone(), 6.0, t.surface().alpha(0.8)).stroke(tick, 3.4, color);
    }
    // Under the horizon it's outside the rim, and hollow.
    let up = told.look.height >= HORIZON;
    let sun = if up { in_sky(told.look) } else { spot(told.look.bearing, R + 9.0) };
    shape = shape.fill_svg(&ring(sun, 6.5), t.surface()).fill_svg(&ring(sun, 5.0), t.sunrise());
    if !up {
        shape = shape.fill_svg(&ring(sun, 3.2), t.surface());
    }
    let corner = [x - MIDDLE, y - MIDDLE];
    let mark = [corner[0] + sun[0], corner[1] + sun[1]];
    taken.push([mark[0] - 7.0, mark[1] - 7.0, mark[0] + 7.0, mark[1] + 7.0]);
    canvas(shape).key("sun-dial").absolute(corner[0], corner[1]).size(2.0 * MIDDLE, 2.0 * MIDDLE).frame_motion(Anim::INSTANT).transition(Transition::none())
}

/// Names the line where it has room, with the sun on its day side and the moon on its night side.
fn names(s: &State, sun: Sun, card: Option<[f32; 4]>, taken: &mut Vec<[f32; 4]>) -> Vec<El> {
    let t = s.theme;
    let hidden = panels(s, card);
    let icon = |path: &str, color: Color| canvas(Shape::new().stroke_svg(path, 1.3, LineCap::Round, color)).size(14.0, 14.0);
    let mut names = Vec::new();
    for (setting, name, color) in [(false, "Sunrise", t.sunrise()), (true, "Sunset", t.sunset())] {
        let is_free = |room: [f32; 4]| !hidden.iter().chain(taken.iter()).any(|r| overlap(room, *r));
        let Some(room) = name_room(s, sun, setting, is_free) else { continue };
        taken.push(room);
        // The sun sets on land to the west while it's still day there, and rises on land to the east.
        let (day, night) = (icon(SUN, color), icon(MOON, t.soft()));
        let (west, east) = if setting { (day, night) } else { (night, day) };
        let words = text(name).font(NAMES).color(t.ink());
        let pill = row().h(NAME_H).px(7.0).gap(5.0).items_center().radius(NAME_H / 2.0).fill(t.surface().alpha(0.82)).border(1.0, color.alpha(0.55));
        let pill = pill.child(west).child(words).child(east);
        let place =
            row().key(name).absolute(room[0].round(), room[1].round()).w(NAME_W).justify_center().frame_motion(Anim::INSTANT).transition(Transition::none());
        names.push(place.child(pill));
    }
    names
}

/// Where along the line there's room for its name.
fn name_room(s: &State, sun: Sun, setting: bool, is_free: impl Fn([f32; 4]) -> bool) -> Option<[f32; 4]> {
    /// Down the map, from where it's looked for first.
    const ROWS: [f32; 9] = [0.36, 0.28, 0.44, 0.2, 0.52, 0.6, 0.14, 0.68, 0.76];
    ROWS.iter().find_map(|down| {
        let y = s.size[1] * down;
        let lat = s.camera.unproject([0.0, y], s.size).lat();
        let [rising_lon, setting_lon] = sun.edges(lat)?;
        let lon = if setting { setting_lon } else { rising_lon };
        // The map may run past the 180th meridian.
        let rooms = [lon, lon - 360.0, lon + 360.0].map(|lon| {
            let x = s.camera.project(geo::Point::from_lat_lon(lat, lon), s.size)[0];
            [x - NAME_W / 2.0, y - NAME_H / 2.0, x + NAME_W / 2.0, y + NAME_H / 2.0]
        });
        rooms.into_iter().find(|room| room[0] > 4.0 && room[2] < s.size[0] - 4.0 && is_free(*room))
    })
}

/// What lies over the map, in its own points. The halves of a split map share one answer.
fn panels(s: &State, card: Option<[f32; 4]>) -> Vec<[f32; 4]> {
    let [w, h] = s.window;
    let dock = h - dock_h(s) - 2.0 * MARGIN;
    let mut over = vec![[0.0, 0.0, w, 56.0], [0.0, above_dock(s, notes_h(s)), if notes_h(s) > 0.0 { NOTES_W } else { 0.0 }, dock]];
    over.extend(card);
    if beside_panels(s) < w - MARGIN {
        over.push([beside_panels(s), 0.0, w, dock]);
    }
    let shifts = if s.is_split() { vec![0.0, s.size[0]] } else { vec![0.0] };
    let mut over: Vec<[f32; 4]> = shifts.into_iter().flat_map(|by| over.iter().map(move |r| [r[0] - by, r[1], r[2] - by, r[3]])).collect();
    over.push([0.0, dock, s.size[0], h]);
    over.extend(covered(s));
    over
}

// ---- the card

fn card_h(told: &Told) -> f32 {
    (HEAD_H + told.rows.len() as f32 * ROW_H) * grown() + 2.0 * PAD - 4.0
}

/// The card's left and top, while it's wanted and there's room: it gives way to the radars' card, and to panels it
/// would otherwise lie over.
fn card_at(s: &State, height: f32) -> Option<[f32; 2]> {
    let left = if phone::is_on() { phone::header_at(s, Side::Left)[0] } else { MARGIN };
    let sliced = s.sectioning().is_some_and(|c| c.line.from.is_some() && c.line.to.is_some());
    let beside = if sliced { MARGIN + SECTION_W } else { 0.0 };
    let right = beside_panels(s);
    (s.layers.sun_card && left + W + beside <= right && s.nearby_card().is_none()).then(|| [left, above_dock(s, height + notes_h(s))])
}

/// The card's right edge while it's up, for what goes beside it.
pub fn right(s: &State) -> Option<f32> {
    Some(card_at(s, card_h(&told(s)?))?[0] + W)
}

pub fn card(s: &State) -> Option<El> {
    let (t, told) = (s.theme, told(s)?);
    let [left, top] = card_at(s, card_h(&told))?;
    let head = row()
        .w_full()
        .h(HEAD_H * grown())
        .gap(8.0)
        .child(text(told.spot.name.clone()).font(sized(STRONG)).color(t.ink()).shrink().truncate())
        .child(spacer())
        .child(text(light(told.look.height)).font(sized(SMALL)).color(t.soft()));
    let line = |r: &Row| {
        let name =
            row().w(68.0 * grown()).gap(6.0).items_center().child(text(r.name).font(sized(SMALL)).color(t.soft())).children(r.color.map(|c| dot(6.0, c)));
        let bearing = r.bearing.map(|b| text(format!("{} {:.0}\u{b0}", geo::compass(b), b.round() % 360.0)).font(sized(SMALL)).color(t.soft()));
        row()
            .key(r.name)
            .w_full()
            .h(ROW_H * grown())
            .items_center()
            .child(name)
            .child(text(r.value.clone()).font(sized(SMALL)).color(t.ink()))
            .child(spacer())
            .children(bearing)
    };
    let label = format!("The sun at {}", if told.spot.middle { "the middle of the view" } else { &told.spot.name });
    let words =
        col().role("group").label(label).w(W).h(card_h(&told)).px(PAD).pt(PAD - 3.0).child(head).children(told.rows.iter().map(line).collect::<Vec<_>>());
    let card = solid(glass(t, words)).key("sun-card").on_wheel(|_: &mut State, _, _| true);
    Some(el().key("sun-place").absolute(left, top).frame_motion(Anim::INSTANT).child(card))
}

// ---- states for headless snapshots

/// The sun and its card over a saved place at a set time, in a view so many metres from middle to edge.
fn stage(s: &mut State, utc: &str, name: &str, (lat, lon): (f64, f64), zone: Option<&str>, radius_m: f64) {
    let at = geo::Point::from_lat_lon(lat, lon);
    (s.layers.sun, s.layers.sun_card, s.size) = (true, true, [1280.0, 820.0]);
    set_time(s, utc);
    s.site = geo::nearest_site(at);
    s.camera = geo::Camera::around(at, radius_m, s.size);
    s.places = if name.is_empty() { Vec::new() } else { vec![Place::new(name, at)] };
    if let Some(zone) = zone {
        s.hear_time_zone(&crate::zones::coordinates(at), Some(zone));
    }
}

fn set_time(s: &mut State, utc: &str) {
    s.sun.staged_ms = utc.parse().ok().map(jiff::Timestamp::as_millisecond);
}

const OKLAHOMA_CITY: (f64, f64) = (35.4676, -97.5164);

/// Just before sunset on a winter's day.
pub fn scene(s: &mut State) {
    stage(s, "2026-12-21T23:14:00Z", "Home", OKLAHOMA_CITY, Some("America/Chicago"), 190_000.0);
}

/// As the layer is when it's first turned on.
pub fn scene_plain(s: &mut State) {
    scene(s);
    (s.layers.sun_card, s.open) = (false, Some(Open::Layers));
}

/// With the ring, which is off until it's asked for.
pub fn scene_ring(s: &mut State) {
    scene(s);
    (s.layers.sun_ring, s.open, s.options_of) = (true, Some(Open::Layers), Some(crate::layers::Layer::Sun));
}

/// Sunset across the whole country, told for the middle of it.
pub fn scene_national(s: &mut State) {
    stage(s, "2026-12-21T23:20:00Z", "", (39.0, -98.0), Some("America/Chicago"), 190_000.0);
    (s.national, s.camera) = (true, geo::country(s.size));
}

pub fn scene_sunrise(s: &mut State) {
    stage(s, "2026-04-20T12:10:00Z", "", (39.0, -98.0), Some("America/Chicago"), 190_000.0);
    (s.national, s.camera) = (true, geo::country(s.size));
}

/// Past midnight, with the sun yet to set.
pub fn scene_alaska(s: &mut State) {
    stage(s, "2026-06-22T08:20:00Z", "Cabin", (64.8378, -147.7164), Some("America/Anchorage"), 900_000.0);
}

/// Where the sun doesn't rise.
pub fn scene_winter(s: &mut State) {
    stage(s, "2026-12-21T22:20:00Z", "Utqiagvik", (71.2906, -156.7886), None, 900_000.0);
}

pub fn scene_overhead(s: &mut State) {
    stage(s, "2026-05-26T22:29:00Z", "Honolulu", (21.3069, -157.8583), Some("Pacific/Honolulu"), 300_000.0);
}

/// Night over a made-up storm, to hold against the `rotation` scene: the echoes must match.
pub fn scene_storm(s: &mut State) {
    scenes::example_rotation(s);
    s.layers.sun = true;
    set_time(s, "2026-12-21T06:00:00Z");
}

/// With every panel open that could be in its way.
pub fn scene_crowded(s: &mut State) {
    scene(s);
    (s.open, s.list_open, s.layers.stations, s.layers.cells) = (Some(Open::Places), true, true, true);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layers::Layer;

    #[test]
    fn heights_and_light_are_put_into_words() {
        assert_eq!([24.4, 0.3, -0.4, -12.2].map(height), ["24\u{b0} high", "On the horizon", "On the horizon", "12\u{b0} below horizon"]);
        assert_eq!([24.4, -0.5, -0.9, -6.1].map(light), ["Day", "Day", "Twilight", "Night"]);
    }

    #[test]
    fn the_card_shows_only_when_asked_for() {
        let mut s = State::new();
        assert!(!s.layers.sun_card && !s.can(Command::Layer(Layer::SunCard)));
        scene(&mut s);
        s.window = s.size;
        assert!(card(&s).is_some() && right(&s).is_some());
        s.layers.sun_card = false;
        assert!(card(&s).is_none() && right(&s).is_none(), "nothing makes room for it");
        assert!(s.sun().is_some() && s.can(Command::Layer(Layer::SunCard)));
    }

    #[test]
    fn the_ring_shows_only_when_asked_for() {
        let mut s = State::new();
        scene(&mut s);
        let marked = |s: &State| {
            let mut taken = Vec::new();
            marks(s, &mut taken);
            taken.len()
        };
        let plain = marked(&s);
        assert!(!s.layers.sun_ring && s.can(Command::Layer(Layer::SunRing)));
        s.layers.sun_ring = true;
        assert_eq!(marked(&s), plain + 1);
        s.layers.sun = false;
        assert!(!s.can(Command::Layer(Layer::SunRing)) && s.is_on(Command::Layer(Layer::SunRing)) == Some(false));
    }

    fn lines(set: fn(&mut State)) -> Vec<(&'static str, String)> {
        let mut s = State::new();
        set(&mut s);
        told(&s).unwrap().rows.into_iter().map(|r| (r.name, r.value)).collect()
    }

    #[test]
    fn a_place_where_the_sun_does_not_rise_says_so() {
        let winter = lines(scene_winter);
        assert_eq!(winter.iter().map(|l| l.0).collect::<Vec<_>>(), ["Sun", "Dawn", "Today", "Dusk", "Zone"]);
        assert_eq!(winter[2].1, "The sun doesn\u{2019}t rise");
        let summer = lines(scene_alaska);
        assert_eq!(summer.iter().map(|l| l.0).collect::<Vec<_>>(), ["Sun", "Sunrise", "Sunset", "Daylight"], "it never gets dark");
        assert_eq!(summer[3].1, "21 hr 50 min");
    }

    /// The card keeps clear of every panel, in a window of any size.
    #[test]
    fn the_card_never_lies_over_a_panel() {
        for window in [[920.0, 560.0], [1280.0, 820.0]] {
            for open in 0..16 {
                let on = |bit: u32| open >> bit & 1 == 1;
                let mut s = State::new();
                scene(&mut s);
                (s.window, s.size) = (window, window);
                if on(2) {
                    s.show_rainfall(Period::Day);
                }
                (s.list_open, s.open) = (on(0), on(1).then_some(Open::Places));
                if on(3) {
                    let [a, b] = [250.0, 70.0].map(|bearing| geo::destination(s.site.at, 90_000.0, bearing));
                    s.section = Some(crate::section::Section::between(a, b));
                }
                let h = card_h(&told(&s).unwrap());
                let Some([left, top]) = card_at(&s, h) else {
                    assert!(window[0] < 1000.0 || on(0) && on(1) && on(3), "there was room: {open:b}");
                    continue;
                };
                let card = [left, top, left + W, top + h];
                let bar = window[1] - dock_h(&s) - 2.0 * MARGIN;
                assert!(top >= 52.0 && card[3] <= bar, "{card:?} in {window:?}, {open:b}");
                let panels = on(0) as usize + on(1) as usize;
                assert!(card[2] <= window[0] - MARGIN - panels as f32 * PANEL_W, "over a panel at the right: {open:b}");
            }
        }
    }
}
