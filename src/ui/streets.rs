//! What the detailed map writes: streets' names along them, highway numbers, parts of cities, and whose
//! map it is.

use rune::{Path, TextAnchor, TextPath};

use super::*;
use crate::tiles::mvt::{EXTENT, Network, Street};
use crate::tiles::{Ground, Piece};

const STREET: TextStyle = TextStyle::new(11.0, 550.0).tracking(0.15);
const AREA: TextStyle = TextStyle::new(11.0, 600.0).tracking(0.5);
const CREDIT: TextStyle = TextStyle::new(9.5, 500.0);
/// From here highway numbers come with the streets. Further out, Doppler's own interstates are better spaced.
pub const NUMBERS_FROM: f64 = 18.5;
/// The zoom each rank of street is named from, the biggest first.
const NAMED_FROM: [f64; 7] = [20.5, 20.8, 21.6, 22.3, 22.9, 24.0, 25.2];
/// The zoom each rank of area is named from: small towns, then suburbs, then neighbourhoods.
const AREAS_FROM: [f64; 3] = [19.4, 20.6, 22.2];
const MOST_STREETS: usize = 48;
const MOST_NUMBERS: usize = 20;
/// About how far apart one street's names are along it, and at least how far on the map, in points.
const EVERY: f32 = 420.0;
const APART: f32 = 260.0;
/// The sharpest a name bends, as the cosine of the turn at a corner.
const STRAIGHT: f32 = 0.86;

/// Turns a tile's own coordinates into places on the map.
fn placer(s: &State, piece: &Piece) -> impl Fn([i16; 2]) -> [f32; 2] + use<> {
    let id = piece.tile.key.1;
    let (min, step, camera, size) = (id.bounds().0, id.side() / EXTENT, s.camera, s.size);
    move |[x, y]| camera.project(geo::Point { x: min.x + x as f64 * step, y: min.y + y as f64 * step }, size)
}

/// Where a piece is on the map. A name goes with the piece its middle is in, so none is written twice.
fn bounds(s: &State, piece: &Piece) -> [f32; 4] {
    let (min, max) = piece.within.bounds();
    let ([x0, y0], [x1, y1]) = (s.camera.project(min, s.size), s.camera.project(max, s.size));
    [x0.max(0.0), y0.max(TOP_H), x1.min(s.size[0]), y1.min(s.size[1])]
}

fn is_in(bounds: [f32; 4], [x, y]: [f32; 2]) -> bool {
    x >= bounds[0] && x < bounds[2] && y >= bounds[1] && y < bounds[3]
}

/// A line on the map, and how far along it each of its points is.
struct Way {
    points: Vec<[f32; 2]>,
    along: Vec<f32>,
}

impl Way {
    fn new(points: impl Iterator<Item = [f32; 2]>) -> Self {
        let mut way = Way { points: Vec::new(), along: Vec::new() };
        for p in points {
            let far = way.points.last().map_or(0.0, |q| (p[0] - q[0]).hypot(p[1] - q[1]));
            way.along.push(way.length() + far);
            way.points.push(p);
        }
        way
    }

    fn length(&self) -> f32 {
        self.along.last().copied().unwrap_or(0.0)
    }

    fn at(&self, far: f32) -> [f32; 2] {
        let i = self.along.partition_point(|a| *a < far).clamp(1, self.points.len() - 1);
        let (a, b, from, to) = (self.points[i - 1], self.points[i], self.along[i - 1], self.along[i]);
        let t = if to > from { ((far - from) / (to - from)).clamp(0.0, 1.0) } else { 0.0 };
        [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
    }

    /// Places to write along it, the middle first. Zooming in only adds more between them, so that
    /// none slides about.
    fn spots(&self) -> impl Iterator<Item = f32> + use<> {
        let length = self.length();
        let levels = (length / EVERY).max(1.0).log2().floor() as u32;
        (1..=levels + 1).flat_map(move |level| (1..1u32 << level).step_by(2).map(move |n| length * n as f32 / (1u32 << level) as f32))
    }

    /// The stretch a name `width` wide takes around `middle`, read left to right. `None` where it
    /// doesn't fit or bends too much.
    fn stretch(&self, middle: f32, width: f32) -> Option<Vec<[f32; 2]>> {
        const ENDS: f32 = 3.0;
        const FINEST: f32 = 4.0;
        let (from, to) = (middle - width / 2.0 - ENDS, middle + width / 2.0 + ENDS);
        if from < 0.0 || to > self.length() {
            return None;
        }
        let mut out = vec![self.at(from)];
        for (p, _) in self.points.iter().zip(&self.along).filter(|(_, a)| **a > from + FINEST && **a < to - FINEST) {
            if out.last().is_some_and(|q| (p[0] - q[0]).hypot(p[1] - q[1]) > FINEST) {
                out.push(*p);
            }
        }
        out.push(self.at(to));
        let turn = |w: &[[f32; 2]]| {
            let (a, b) = ([w[1][0] - w[0][0], w[1][1] - w[0][1]], [w[2][0] - w[1][0], w[2][1] - w[1][1]]);
            (a[0] * b[0] + a[1] * b[1]) / (a[0].hypot(a[1]) * b[0].hypot(b[1])).max(1e-6)
        };
        let (first, last) = (out[0], out[out.len() - 1]);
        if out.windows(3).any(|w| turn(w) < STRAIGHT) || (last[0] - first[0]).hypot(last[1] - first[1]) < 0.9 * (to - from) {
            return None;
        }
        if last[0] < first[0] {
            out.reverse();
        }
        Some(out)
    }
}

/// The room a name takes, as a few boxes along it: one around the whole of a slanted name would keep
/// everything out of the corners it doesn't use.
fn boxes(stretch: &[[f32; 2]]) -> Vec<[f32; 4]> {
    const HALF: f32 = 8.0;
    const STEP: f32 = 12.0;
    let way = Way::new(stretch.iter().copied());
    let count = (way.length() / STEP).ceil() as usize;
    (0..=count).map(|i| way.at(way.length() * i as f32 / count as f32)).map(|[x, y]| [x - HALF, y - HALF, x + HALF, y + HALF]).collect()
}

fn far_from(others: &[(&str, [f32; 2])], name: &str, at: [f32; 2]) -> bool {
    others.iter().all(|(other, p)| *other != name || (p[0] - at[0]).hypot(p[1] - at[1]) > APART)
}

/// Streets' names, each along its street and clear of everything else, `lines` included.
pub fn names(s: &State, ground: &Ground, taken: &mut Vec<[f32; 4]>, lines: &[[[f32; 2]; 2]]) -> El {
    let t = s.theme;
    let mut layer = el().key("streets").absolute(0.0, 0.0).w_full().h_full().inert();
    let zoom = s.camera.zoom;
    if !s.layers.names || zoom < NAMED_FROM[0] {
        return layer;
    }
    let mut written: Vec<(&str, [f32; 2])> = Vec::new();
    for (rank, _) in NAMED_FROM.iter().enumerate().filter(|(_, from)| zoom >= **from) {
        for piece in &ground.streets {
            let (place, bounds) = (placer(s, piece), bounds(s, piece));
            for (i, street) in piece.tile.streets.streets.iter().enumerate().filter(|(_, s)| s.rank as usize == rank) {
                let Some(name) = street.name.as_deref() else { continue };
                let Some(way) = way(street, &place, bounds) else { continue };
                let width = rune::text::measure(name, &[], STREET, None).0;
                for (n, spot) in way.spots().enumerate() {
                    let middle = way.at(spot);
                    if !is_in(bounds, middle) || !far_from(&written, name, middle) {
                        continue;
                    }
                    let Some(stretch) = way.stretch(spot, width) else { continue };
                    let room = boxes(&stretch);
                    if room.iter().any(|r| taken.iter().any(|t| overlap(*r, *t)) || lines.iter().any(|l| section::clip(*l, *r).is_some())) {
                        continue;
                    }
                    taken.extend(room);
                    written.push((name, middle));
                    let id = piece.tile.key.1;
                    let name = text(name.to_owned())
                        .key(format!("street-{}-{}-{}-{i}-{n}", id.z, id.x, id.y))
                        .font(STREET)
                        .color(t.street())
                        .text_stroke(1.6, t.name_halo());
                    layer = layer.child(along(name, &stretch, middle, width));
                    if written.len() >= MOST_STREETS {
                        return layer;
                    }
                }
            }
        }
    }
    layer
}

/// A street on the map, unless none of it is.
fn way(street: &Street, place: impl Fn([i16; 2]) -> [f32; 2], bounds: [f32; 4]) -> Option<Way> {
    let way = Way::new(street.line.iter().map(|p| place(*p)));
    let reach = way
        .points
        .iter()
        .fold([f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY], |r, p| [r[0].min(p[0]), r[1].min(p[1]), r[2].max(p[0]), r[3].max(p[1])]);
    (way.points.len() > 1 && reach[0] <= bounds[2] && reach[2] >= bounds[0] && reach[1] <= bounds[3] && reach[3] >= bounds[1]).then_some(way)
}

/// Text along a line around `middle`. The path is written from there, so that panning doesn't change it.
fn along(text: El, stretch: &[[f32; 2]], middle: [f32; 2], width: f32) -> El {
    const DOWN: f32 = 3.8;
    let half = width / 2.0 + 14.0;
    let tidy = |v: f32| (v * 4.0).round() / 4.0;
    let mut path = Path::new();
    for (i, p) in stretch.iter().enumerate() {
        let (x, y) = (tidy(p[0] - middle[0]) + half, tidy(p[1] - middle[1]) + half);
        path = if i == 0 { path.move_to([x, y]) } else { path.line_to([x, y]) };
    }
    text.text_path(TextPath::new(path).anchor(TextAnchor::Middle).start_offset_frac(0.5).baseline_offset(DOWN))
        .pixel_snap(false)
        .absolute(middle[0] - half, middle[1] - half)
        .size(2.0 * half, 2.0 * half)
        .frame_motion(Anim::INSTANT)
        .transition(Transition::none())
}

/// Highway numbers along their roads.
pub fn numbers(s: &State, ground: &Ground, taken: &mut Vec<[f32; 4]>) -> El {
    let mut layer = el().key("numbers").absolute(0.0, 0.0).w_full().h_full().inert();
    if !s.layers.names || s.camera.zoom < NUMBERS_FROM {
        return layer;
    }
    let mut written: Vec<(&str, [f32; 2])> = Vec::new();
    for network in [Network::Interstate, Network::Us, Network::State] {
        for piece in &ground.streets {
            let (place, bounds) = (placer(s, piece), bounds(s, piece));
            for street in &piece.tile.streets.streets {
                let Some((_, number)) = street.number.as_ref().filter(|n| n.0 == network) else { continue };
                let Some(way) = way(street, &place, bounds) else { continue };
                for at in way.spots().map(|spot| way.at(spot)) {
                    if !is_in(bounds, at) || !far_from(&written, number, at) {
                        continue;
                    }
                    let Some(sign) = names::sign(s.theme, network, number, at, taken) else { continue };
                    layer = layer.child(sign.key(format!("number-{}", written.len())));
                    written.push((number, at));
                    if written.len() >= MOST_NUMBERS {
                        return layer;
                    }
                }
            }
        }
    }
    layer
}

/// Suburbs, neighbourhoods and places too small for Doppler's own list.
pub fn areas(s: &State, ground: &Ground, taken: &mut Vec<[f32; 4]>) -> El {
    let t = s.theme;
    let mut layer = el().key("areas").absolute(0.0, 0.0).w_full().h_full().inert();
    let zoom = s.camera.zoom;
    for piece in &ground.streets {
        let (place, bounds, id) = (placer(s, piece), bounds(s, piece), piece.tile.key.1);
        for (i, area) in piece.tile.streets.areas.iter().enumerate().filter(|(_, a)| zoom >= AREAS_FROM[a.rank as usize]) {
            let [x, y] = place(area.at);
            let half = rune::text::measure(&area.name, &[], AREA, None).0 / 2.0;
            let room = [x - half - 10.0, y - 11.0, x + half + 10.0, y + 11.0];
            if !is_in(bounds, [x, y]) || taken.iter().any(|t| overlap(room, *t)) {
                continue;
            }
            taken.push(room);
            let name = text(area.name.clone()).font(AREA).color(t.area()).text_stroke(1.6, t.name_halo());
            let name = name.key(format!("area-{}-{}-{}-{i}", id.z, id.x, id.y)).absolute((x - half).round(), (y - 7.5).round());
            layer = layer.child(name.frame_motion(Anim::INSTANT).transition(Transition::none()));
        }
    }
    layer
}

/// Why the map has gaps or looks soft, when it isn't about to get better by itself.
pub fn note(s: &State) -> Option<(String, bool)> {
    let blurred = || s.lacks_photos().then_some(("No detailed photos here", false));
    s.tiles_trouble().map(|words| (words, true)).or_else(blurred).map(|(words, warn)| (words.to_owned(), warn))
}

/// Where the credits go on the map, about, so that names keep clear of them.
pub fn credits_room(s: &State) -> Option<[f32; 4]> {
    let maps = match s.credits() {
        (false, false) => 0.0,
        (true, false) => 290.0,
        (false, true) => 130.0,
        (true, true) => 410.0,
    };
    let model: f32 = forecast::credits(s).iter().map(|(credit, _)| 16.0 + credit.short.len() as f32 * 5.0).sum();
    let wide = maps + model;
    (wide > 0.0).then_some([s.size[0] - wide, s.size[1] - 16.0, s.size[0], s.size[1]])
}

/// Whose map and photos are on show, which their licences ask for. Under the bar at the bottom.
pub fn credits(s: &State) -> El {
    let row = row().key("credits").absolute(0.0, s.window[1] - CREDIT_H - 1.0).w_full().h(CREDIT_H).px(10.0).gap(5.0).justify_end().frame_motion(Anim::INSTANT);
    row.children(whose(s))
}

/// The same for a screen too narrow for them in one line.
pub fn credit_words(s: &State) -> El {
    row().key("credits").w_full().px(10.0).gap(5.0).justify_end().flex_wrap().children(whose(s))
}

const CREDIT_H: f32 = 13.0;

fn whose(s: &State) -> Vec<El> {
    let t = s.theme;
    let (streets, photos) = s.credits();
    let link = |words: &'static str, url: &'static str| {
        let words = text(words).font(CREDIT).color(t.soft()).text_stroke(1.4, t.name_halo());
        row()
            .key(url)
            .role("link")
            .label(url)
            .h(CREDIT_H)
            .items_center()
            .cursor(Cursor::Pointer)
            .on_press(move |_: &mut State, tx: &mut Tx| _ = tx.open_url(url))
            .child(words)
    };
    let mut all = Vec::new();
    for (credit, _) in forecast::credits(s) {
        let words = text(credit.short).font(CREDIT).color(t.soft()).text_stroke(1.4, t.name_halo());
        let open = |s: &mut State| {
            s.close_menu();
            s.forecast.credit_open = !s.forecast.credit_open;
        };
        all.push(
            row()
                .key(credit.short)
                .role("button")
                .label(credit.short)
                .help("Its licence, and what Doppler changes")
                .h(CREDIT_H)
                .items_center()
                .cursor(Cursor::Pointer)
                .focusable(true)
                .on_press(open)
                .child(words),
        );
    }
    if streets {
        all.push(link("OpenFreeMap", "https://openfreemap.org"));
        all.push(link("\u{a9} OpenMapTiles", "https://www.openmaptiles.org/"));
        all.push(link("Data from OpenStreetMap", "https://www.openstreetmap.org/copyright"));
    }
    if photos {
        all.push(link("Photos: USGS and USDA", "https://www.usgs.gov/programs/national-geospatial-program/national-map"));
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    fn way(points: &[[f32; 2]]) -> Way {
        Way::new(points.iter().copied())
    }

    #[test]
    fn a_name_is_read_left_to_right_and_only_where_its_street_is_long_and_straight_enough() {
        let street = way(&[[200.0, 0.0], [0.0, 0.0]]);
        let stretch = street.stretch(100.0, 60.0).unwrap();
        assert!(stretch[0][0] < stretch[1][0], "{stretch:?}");
        assert!(street.stretch(100.0, 199.0).is_none(), "it would hang over the ends");
        assert!(way(&[[0.0, 0.0], [100.0, 0.0], [100.0, 100.0]]).stretch(100.0, 60.0).is_none(), "round a corner");
        assert!(way(&[[0.0, 0.0], [100.0, 0.0], [200.0, 15.0]]).stretch(100.0, 60.0).is_some(), "a gentle bend");
    }

    #[test]
    fn zooming_in_adds_names_between_those_already_there() {
        let spots = |scale: f32| {
            let street = way(&[[0.0, 0.0], [1000.0 * scale, 0.0]]);
            street.spots().map(|s| (s / street.length() * 1000.0).round() as i32).collect::<Vec<_>>()
        };
        assert_eq!(spots(0.3), [500]);
        for scale in [0.5, 1.0, 2.0, 4.0] {
            let (far, near) = (spots(scale), spots(scale * 2.0));
            assert!(near.len() > far.len() && far.iter().all(|s| near.contains(s)), "{far:?} {near:?}");
        }
    }

    #[test]
    fn a_slanted_name_leaves_its_corners_free() {
        let room = boxes(&[[0.0, 0.0], [100.0, 100.0]]);
        let hits = |r: [f32; 4]| room.iter().any(|b| overlap(*b, r));
        assert!(hits([48.0, 48.0, 52.0, 52.0]) && !hits([80.0, 0.0, 100.0, 20.0]));
    }
}
