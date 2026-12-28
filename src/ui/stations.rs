//! Weather stations on the map: the temperature over the dew point, and a barb for the wind.

use super::hurricanes::still;
use super::*;
use crate::recovery::now_ms;
use crate::stations::{Age, KNOT, Reading, Trouble, Wind};

const NUMBER: TextStyle = TextStyle::new(11.5, 650.0).features("\"tnum\"");
const GUST: TextStyle = TextStyle::new(10.0, 600.0).features("\"tnum\"");
const LINE_H: f32 = 13.0;
/// From the station to its numbers, clear of the ring that means calm.
const ASIDE: f32 = 8.0;
/// Half the side of the square a barb is drawn in.
const REACH: f32 = 54.0;
const STAFF: f32 = 26.0;
/// How far out of view a plot can be and still show in part.
const EDGE: f32 = 40.0;

/// A wind barb around a station at the origin, in points with y down.
pub struct Barb {
    pub lines: Vec<[[f32; 2]; 2]>,
    /// Filled, for 50 knots each.
    pub flags: Vec<[[f32; 2]; 3]>,
}

/// The staff points to where the wind comes from. Its strokes are on the clockwise side, as they
/// are drawn north of the equator: half for 5 knots, full for 10.
pub fn barb(bearing: f64, knots: f64) -> Barb {
    const FULL: f32 = 10.0;
    /// Strokes lean outwards by this much.
    const LEAN: f32 = 3.5;
    const FLAG_W: f32 = 5.5;
    const GAP: f32 = 4.0;
    let (sin, cos) = (bearing.to_radians().sin() as f32, bearing.to_radians().cos() as f32);
    // `along` the staff from the station, and `out` to its clockwise side.
    let point = |along: f32, out: f32| [sin * along + cos * out, -cos * along + sin * out];
    let fives = (knots / 5.0).round() as usize;
    let (flags, fulls, half) = (fives / 10, fives % 10 / 2, fives % 2);
    let needed = flags as f32 * (FLAG_W + 1.0) + (fulls + half) as f32 * GAP;
    let mut at = STAFF.max(needed + ASIDE);
    let mut barb = Barb { lines: vec![[point(0.0, 0.0), point(at, 0.0)]], flags: Vec::new() };
    for _ in 0..flags {
        barb.flags.push([point(at, 0.0), point(at, FULL), point(at - FLAG_W, 0.0)]);
        at -= FLAG_W + 1.0;
    }
    if flags > 0 {
        at -= 1.0;
    }
    for _ in 0..fulls {
        barb.lines.push([point(at, 0.0), point(at + LEAN, FULL)]);
        at -= GAP;
    }
    if half > 0 {
        // Alone at the end it could be taken for a full one.
        at -= if fives == 1 { GAP } else { 0.0 };
        barb.lines.push([point(at, 0.0), point(at + LEAN / 2.0, FULL / 2.0)]);
    }
    barb
}

/// Where a plot's numbers go, clear of its barb: whether to the right, and the first line's top.
fn beside(wind: Option<Wind>) -> (bool, f32) {
    let Some(Wind::From { bearing, .. }) = wind else { return (false, -LINE_H) };
    let right = (185.0..335.0).contains(&bearing);
    // A staff that heads down has its strokes where the third line would be.
    let down = (100.0..260.0).contains(&bearing);
    (right, if down { -LINE_H - 10.0 } else { -LINE_H })
}

/// A reading in view, and where.
struct Plot<'a> {
    reading: &'a Reading,
    at: [f32; 2],
    age: Age,
    /// Left, top, right and bottom.
    rect: [f32; 4],
}

/// The time the map shows.
fn shown_at(s: &State, now_ms: i64) -> i64 {
    s.shown_ms().filter(|_| !s.is_at_newest()).unwrap_or(now_ms)
}

/// The stations with room at this zoom that are no further than `margin` out of view.
fn in_view(s: &State, margin: f32, at_ms: i64) -> impl Iterator<Item = Plot<'_>> {
    let spaced = s.stations.readings.iter().filter(|r| r.has_room(s.camera));
    spaced.filter_map(move |reading| {
        let [x, y] = s.camera.project(reading.at, s.size);
        let inside = (-margin..s.size[0] + margin).contains(&x) && (-margin..s.size[1] + margin).contains(&y);
        inside.then(|| {
            let [left, top, right, bottom] = bounds(reading);
            Plot { reading, at: [x, y], age: reading.age(at_ms), rect: [x + left, y + top, x + right, y + bottom] }
        })
    })
}

/// The room a plot takes up around its station. Only what's drawn counts, to leave towns their names.
fn bounds(r: &Reading) -> [f32; 4] {
    let (right, top) = beside(r.wind);
    let (wide, lines) = if third_line(r).is_some() { (ASIDE + 38.0, 3.0) } else { (ASIDE + 25.0, 2.0) };
    let numbers = if right { [-5.0, top, wide, top + lines * LINE_H] } else { [-wide, top, 5.0, top + lines * LINE_H] };
    let Some(Wind::From { bearing, speed }) = r.wind else { return numbers };
    let Barb { lines, flags } = barb(bearing, speed / KNOT);
    let points = lines.iter().flatten().chain(flags.iter().flatten());
    points.fold(numbers, |[l, t, r, b], &[x, y]| [l.min(x), t.min(y), r.max(x), b.max(y)])
}

/// The speed under the numbers, and whether it's a gust: one the barb doesn't show.
fn third_line(r: &Reading) -> Option<(f64, bool)> {
    match (r.gust, r.wind) {
        (Some(gust), _) => Some((gust, true)),
        (None, Some(Wind::NoDirection { speed })) => Some((speed, false)),
        _ => None,
    }
}

/// Draws the stations, marking where they are as `taken`, and the card for the one under the pointer.
pub fn plots(s: &State, taken: &mut Vec<[f32; 4]>) -> (El, Option<El>) {
    let mut layer = el().key("stations").absolute(0.0, 0.0).w_full().h_full().inert();
    if !s.layers.stations || s.forecast.on {
        return (layer, None);
    }
    let now = now_ms();
    let mut hovered: Option<(f32, Plot)> = None;
    for plot in in_view(s, EDGE, shown_at(s, now)) {
        if matches!(plot.age, Age::Later | Age::Gone) || taken.iter().any(|t| overlap(plot.rect, *t)) {
            continue;
        }
        taken.push(plot.rect);
        layer = draw(s, &plot, layer);
        let away = pointer(s).filter(|&[x, y]| overlap(plot.rect, [x, y, x, y])).map(|[x, y]| (x - plot.at[0]).hypot(y - plot.at[1]));
        if let Some(away) = away.filter(|away| hovered.as_ref().is_none_or(|h| *away < h.0)) {
            hovered = Some((away, plot));
        }
    }
    (layer, hovered.map(|(_, plot)| card(s, &plot, now)))
}

/// The pointer, unless it's busy with something else on the map.
fn pointer(s: &State) -> Option<[f32; 2]> {
    let busy =
        s.measuring_cursor().is_some() || s.is_picking() || s.is_picking_week() || s.section.is_some() || s.soundings.on.is_some() || s.hovered_site.is_some();
    s.pointer.filter(|&at| !busy && place_at(s, at).is_none())
}

fn draw(s: &State, plot: &Plot, layer: El) -> El {
    let (t, r) = (s.theme, plot.reading);
    let strength = if plot.age == Age::Old { 0.5 } else { 1.0 };
    let [x, y] = plot.at;
    let sign = canvas(sign(t, r.wind, t.ink().alpha(strength))).size(2.0 * REACH, 2.0 * REACH);
    let mut layer = layer.child(still(sign, format!("wind-{}", r.id), [x - REACH, y - REACH]));

    let third = third_line(r).map(|(speed, gust)| format!("{}{}", if gust { "G " } else { "" }, s.units.wind(speed)));
    let lines = [
        ("temperature", r.temperature.map(|c| s.units.temperature(c)), NUMBER, t.warm(), 6.9),
        ("dew-point", r.dew_point.map(|c| s.units.temperature(c)), NUMBER, t.damp(), 6.9),
        ("gust", third, GUST, t.ink(), 5.6),
    ];
    let (right, top) = beside(r.wind);
    for (i, (key, line, font, color, each)) in lines.into_iter().enumerate() {
        let Some(line) = line else { continue };
        // The degree sign hangs past the digits, which line up.
        let wide = line.trim_end_matches('\u{b0}').chars().count() as f32 * each + if line.ends_with('\u{b0}') { 4.0 } else { 0.0 };
        let left = if right { x + ASIDE } else { x - ASIDE - wide };
        let line = text(line).font(font).color(color.alpha(strength)).text_stroke(2.0, t.name_halo());
        layer = layer.child(still(line, format!("{key}-{}", r.id), [left, y + top + i as f32 * LINE_H - 0.5]));
    }
    layer
}

/// The barb, a ring for calm, or a dot when there's no direction to show.
fn sign(t: Theme, wind: Option<Wind>, ink: Color) -> Shape {
    const HALO: f32 = 2.4;
    let halo = t.name_halo();
    let round = |r: f32| format!("M{REACH} {}A{r} {r} 0 1 1 {REACH} {}A{r} {r} 0 1 1 {REACH} {}Z", REACH - r, REACH + r, REACH - r);
    let shift = |p: [f32; 2]| [p[0] + REACH, p[1] + REACH];
    let mut shape = Shape::new();
    match wind {
        Some(Wind::From { bearing, speed }) => {
            let Barb { lines, flags } = barb(bearing, speed / KNOT);
            for (width, color) in [(1.5 + HALO, halo), (1.5, ink)] {
                shape = lines.iter().fold(shape, |shape, line| shape.stroke(line.map(shift).to_vec(), width, color));
                shape = flags.iter().fold(shape, |shape, flag| shape.fill(flag.map(shift).to_vec(), color));
            }
            shape.fill_svg(&round(2.4), ink)
        }
        Some(Wind::Calm) => shape.stroke_svg(&round(4.5), 1.5 + HALO, LineCap::Round, halo).stroke_svg(&round(4.5), 1.5, LineCap::Round, ink),
        _ => shape.fill_svg(&round(2.4 + HALO / 2.0), halo).fill_svg(&round(2.4), ink),
    }
}

// ---- the card

/// Everything a reading says, beside its plot.
fn card(s: &State, plot: &Plot, now_ms: i64) -> El {
    const W: f32 = 236.0;
    const ROW_H: f32 = 17.0;
    const CLEAR: f32 = 8.0;
    let (t, r) = (s.theme, plot.reading);
    let lines = about(s, r, now_ms);
    let h = card::height(lines.len());
    let head = row().h(20.0).gap(7.0).items_center().child(text(r.id.clone()).font(VALUE).color(t.ink()));
    let head = head.children(r.near.map(|town| text(format!("Near {town}")).font(SMALL).color(t.soft()).truncate()));
    let body = lines.into_iter().map(|(line, color)| text(line).font(SMALL).color(color).h(ROW_H).w_full().truncate());
    let content = glass(t, col().role("status").w(W).h(h).px(13.0).justify_center().child(head).children(body)).radius(12.0);
    let [left, _, right, _] = plot.rect;
    let x = if right + CLEAR + W <= s.size[0] { right + CLEAR } else { left - CLEAR - W };
    let [highest, lowest] = card::heights(s, h);
    let y = (plot.at[1] - h / 2.0).clamp(highest, lowest);
    el().key("station-card").inert().absolute(x.round(), y.round()).frame_motion(Anim::INSTANT).child(content)
}

/// The card's lines under the station's name.
fn about(s: &State, r: &Reading, now_ms: i64) -> Vec<(String, Color)> {
    let (t, u) = (s.theme, s.units);
    let taken = format!("{} \u{b7} {}", clock(r.ms), ago((now_ms - r.ms).max(0) / 1000));
    let mut lines = vec![if r.age(now_ms) == Age::Fresh { (taken, t.soft()) } else { (format!("{taken}, may have changed"), t.amber()) }];
    let or_missing = |c: Option<f64>| c.map_or_else(|| "not reported".to_owned(), |c| u.temperature(c));
    lines.push((format!("Temperature {}", or_missing(r.temperature)), t.ink()));
    lines.push((format!("Dew point {}", or_missing(r.dew_point)), t.ink()));
    let gusts = r.gust.map_or_else(String::new, |g| format!(", gusts {}", u.wind(g)));
    let wind = match r.wind {
        None => "Wind not reported".to_owned(),
        Some(Wind::Calm) => "Calm".to_owned(),
        Some(Wind::NoDirection { speed }) => format!("Wind {}{gusts}, no set direction", u.wind(speed)),
        Some(Wind::From { bearing, speed }) => format!("Wind from {} at {}{gusts}", geo::compass(bearing), u.wind(speed)),
    };
    lines.push((wind, t.ink()));
    if let Some((metres, more)) = r.visibility {
        // Longer ones are reported in whole miles.
        let far = if metres < 4800.0 { u.distance(metres) } else { u.rough_distance(metres) };
        lines.push((format!("Visibility {far}{}", if more { " or more" } else { "" }), t.ink()));
    }
    if !r.weather.is_empty() {
        lines.push((r.weather.clone(), t.ink()));
    }
    if matches!(r.wind, Some(Wind::From { .. })) {
        lines.push(("Barb: half 5 kt, full 10 kt, flag 50 kt".to_owned(), t.soft()));
    }
    lines
}

// ---- the note

/// Why the layer is on but shows little or nothing, and whether that's trouble.
pub fn note(s: &State, now_ms: i64) -> Option<(&'static str, bool)> {
    if !s.layers.stations || s.forecast.on {
        return None;
    }
    match s.stations.trouble(now_ms) {
        Some(Trouble::Loading) => return Some(("Loading weather stations", false)),
        Some(Trouble::Unavailable) => return Some(("Weather stations unavailable. Trying again.", true)),
        Some(Trouble::Old) => return Some(("Weather station readings aren\u{2019}t updating", true)),
        None => {}
    }
    // A playing loop is judged by its first frame throughout, so that this doesn't come and go.
    let at = if s.is_playing() { s.times().first().copied().unwrap_or(now_ms) } else { shown_at(s, now_ms) };
    let (mut any, mut later) = (false, false);
    for plot in in_view(s, 0.0, at) {
        any |= matches!(plot.age, Age::Fresh | Age::Old);
        later |= plot.age == Age::Later;
    }
    if later {
        return Some(("Station readings taken after this time are hidden", false));
    }
    (!any).then_some(("No weather station readings here", false))
}

// ---- states for headless snapshots

/// Made-up stations around the radar, with every kind of wind, a missing dew point and an old reading.
pub fn scene(s: &mut State) {
    // East and north in kilometres, minutes old, then the file's own columns.
    const MADE_UP: [(f64, f64, i64, &str); 14] = [
        (-70.0, 60.0, 8, "KAAA,2,-4,0,0,,10+,,"),
        (0.0, 62.0, 8, "KAAB,12,9,20,2,,10+,,"),
        (70.0, 60.0, 9, "KAAC,18,14,90,5,,10+,,"),
        (-105.0, 20.0, 14, "KAAD,24,19,135,10,,8,HZ,"),
        (-35.0, 22.0, 22, "KAAE,31,22,180,15,27,6,-RA BR,"),
        (38.0, 24.0, 3, "KAAF,33,,225,25,,10+,,"),
        (108.0, 22.0, 41, "KAAG,-12,-17,270,35,52,0.5,+SN BLSN,"),
        (-70.0, -16.0, 7, "KAAH,21,17,315,50,,2.5,+TSRA,"),
        (0.0, -18.0, 7, "KAAI,27,24,200,65,88,1,+TSRA,"),
        (72.0, -16.0, 7, "KAAJ,27,24,340,115,140,0.25,+TSRA GR,"),
        (-105.0, -54.0, 96, "KAAK,8,3,250,15,24,10+,,"),
        (-35.0, -55.0, 12, "KAAL,15,11,0,4,,7,,TRUE"),
        (36.0, -56.0, 12, "KAAM,15,11,,,,7,,TRUE"),
        (105.0, -54.0, 12, "KAAN,38,-2,360,45,,10+,,TRUE"),
    ];
    s.size = [1280.0, 820.0];
    s.camera = geo::Camera::around(s.site.at, 105_000.0, s.size);
    let mut csv =
        "observation_time,latitude,longitude,station_id,temp_c,dewpoint_c,wind_dir_degrees,wind_speed_kt,wind_gust_kt,visibility_statute_mi,wx_string,auto\n"
            .to_owned();
    for (east, north, minutes, rest) in MADE_UP {
        let at = geo::destination(s.site.at, east.hypot(north) * 1000.0, east.atan2(north).to_degrees());
        let time = jiff::Timestamp::now() - jiff::SignedDuration::from_mins(minutes);
        csv += &format!("{time},{:.4},{:.4},{rest}\n", at.lat(), at.lon());
        if rest.starts_with("KAAE") {
            s.pointer = Some(s.camera.project(at, s.size));
        }
    }
    s.stations.stage(&csv);
    s.layers.stations = true;
}

/// The same with the loop paused 21 minutes back, before most of the readings.
pub fn scene_past(s: &mut State) {
    let camera = s.camera;
    for minutes in [50, 21, 1] {
        let storm = rotation::example(rotation::Spot { ground_m: 62_000.0, bearing: 228.0 }, now_ms() - minutes * 60_000);
        s.show_example(storm, camera);
    }
    (s.product, s.pointer) = (Product::Velocity, None);
    s.step(-1);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: [f32; 2], b: [f32; 2]) -> bool {
        (a[0] - b[0]).hypot(a[1] - b[1]) < 0.01
    }

    #[test]
    fn a_barb_points_to_where_the_wind_comes_from_with_its_strokes_clockwise() {
        for (bearing, end, side) in
            [(360.0, [0.0, -26.0], [1.0, 0.0]), (90.0, [26.0, 0.0], [0.0, 1.0]), (180.0, [0.0, 26.0], [-1.0, 0.0]), (270.0, [-26.0, 0.0], [0.0, -1.0])]
        {
            let b = barb(bearing, 10.0);
            assert!(close(b.lines[0][0], [0.0; 2]) && close(b.lines[0][1], end), "{bearing}: {:?}", b.lines[0]);
            let [from, to] = b.lines[1];
            assert!(close(from, end), "a full stroke starts at the end");
            let out = (to[0] - from[0]) * side[0] + (to[1] - from[1]) * side[1];
            assert!((out - 10.0).abs() < 0.01, "{bearing}: {out}");
        }
    }

    #[test]
    fn strokes_and_flags_add_up_to_the_wind_in_knots() {
        for knots in 0..=160 {
            let b = barb(30.0, knots as f64);
            let strokes = b.lines[1..].iter().map(|[a, b]| (a[0] - b[0]).hypot(a[1] - b[1]));
            let sum: i32 = strokes.map(|long| if long > 8.0 { 10 } else { 5 }).sum::<i32>() + b.flags.len() as i32 * 50;
            assert!((sum - knots).abs() <= 2, "{knots} is drawn as {sum}");
        }
        let alone = barb(360.0, 5.0).lines[1];
        assert!(alone[0][1] > -25.0, "a half stroke alone stands in from the end");
    }

    #[test]
    fn strokes_stay_apart_and_inside_their_square() {
        for knots in [5.0, 45.0, 95.0, 145.0, 195.0, 220.0] {
            let b = barb(0.0, knots);
            let mut starts: Vec<f32> = b.flags.iter().flat_map(|f| [f[0][1], f[2][1]]).chain(b.lines[1..].iter().map(|l| l[0][1])).collect();
            assert!(starts.is_sorted(), "{knots}: {starts:?}");
            starts.dedup();
            assert!(starts.last().unwrap() < &-5.0, "{knots} runs into the station");
            assert!(b.lines.iter().flatten().chain(b.flags.iter().flatten()).all(|p| p[0].hypot(p[1]) < REACH), "{knots}");
        }
    }

    #[test]
    fn numbers_are_clear_of_the_barb_whichever_way_the_wind_blows() {
        for bearing in (5..=360).step_by(5) {
            for knots in [5.0, 25.0, 65.0, 95.0] {
                let wind = Wind::From { bearing: bearing as f64, speed: knots * KNOT };
                let (right, top) = beside(Some(wind));
                let b = barb(bearing as f64, knots);
                let edges = b.lines.iter().copied().chain(b.flags.iter().flat_map(|&[a, b, c]| [[a, b], [b, c], [c, a]]));
                let points: Vec<[f32; 2]> = edges.flat_map(|[a, b]| (0..=20).map(move |i| [0, 1].map(|k| a[k] + (b[k] - a[k]) * i as f32 / 20.0))).collect();
                for (line, wide) in [(0, 25.0), (1, 25.0), (2, 38.0)] {
                    let (y, inner, outer) = (top + line as f32 * LINE_H + 1.5, ASIDE, ASIDE + wide);
                    let rect = if right { [inner, y, outer, y + 10.0] } else { [-outer, y, -inner, y + 10.0] };
                    assert!(!points.iter().any(|p| overlap(rect, [p[0], p[1], p[0], p[1]])), "line {line} at {bearing}, {knots} kt");
                }
            }
        }
    }

    #[test]
    fn a_loop_in_the_past_hides_later_readings_and_says_so() {
        let mut s = State::new();
        scene(&mut s);
        let drawn = |s: &State| {
            let mut taken = Vec::new();
            plots(s, &mut taken);
            taken.len()
        };
        assert_eq!((drawn(&s), note(&s, now_ms())), (14, None));
        scene_past(&mut s);
        // Those taken 22, 41 and 96 minutes ago, and four within ten minutes of the scan.
        assert_eq!(drawn(&s), 7);
        assert_eq!(note(&s, now_ms()), Some(("Station readings taken after this time are hidden", false)));
        s.show_newest();
        assert_eq!((drawn(&s), note(&s, now_ms())), (14, None));
        s.playback.next_frame = Some(0.0);
        assert!(note(&s, now_ms()).is_some(), "it holds through a playing loop's newest frame");
    }

    #[test]
    fn readings_that_stop_or_never_come_say_so() {
        let mut s = State::new();
        scene(&mut s);
        let later = now_ms() + 16 * 60_000;
        assert_eq!(note(&s, later), Some(("Weather station readings aren\u{2019}t updating", true)));
        s.stations.stage_lost();
        assert_eq!(note(&s, now_ms()), Some(("Weather stations unavailable. Trying again.", true)));
    }

    #[test]
    fn a_view_without_readings_says_so() {
        let mut s = State::new();
        s.layers.stations = true;
        assert_eq!(note(&s, now_ms()), Some(("Loading weather stations", false)));
        scene(&mut s);
        s.camera.center = geo::Point::from_lat_lon(48.0, -120.0);
        assert_eq!(note(&s, now_ms()), Some(("No weather station readings here", false)));
        s.layers.stations = false;
        assert_eq!(note(&s, now_ms()), None);
    }
}
