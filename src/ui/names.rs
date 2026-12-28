//! Highway shields and county names on the map.

use super::*;
use crate::names::{self, width};
use crate::tiles::mvt::Network;

const COUNTY: TextStyle = TextStyle::new(9.0, 600.0).tracking(1.1);
const NUMBER: TextStyle = TextStyle::new(10.0, 700.0).features("\"tnum\"");
const SHIELD_H: f32 = 20.0;
/// Before this the map is too far out for shields, and the roads are still faint.
const SHIELDS_FROM: f64 = 15.2;
/// How far the map reaches from its centre, in metres, when county names start to show. One radar's
/// view reaches 190 km and is busy enough without them.
const COUNTIES_WITHIN: f64 = 150_000.0;
/// Shields leave room for the names of cities this big.
const BIG_CITY: u32 = 200_000;
/// How far outside the window a shield can reach.
const EDGE: f32 = 64.0;

/// The zoom county names start at in a window this size.
fn counties_from(s: &State) -> f64 {
    geo::Camera::around(s.camera.center, COUNTIES_WITHIN, s.size).zoom
}

/// In the window and below the top bar, where only pieces would show between the buttons.
fn in_view(s: &State, [x, y]: [f32; 2], half: f32) -> bool {
    x > -half && y > TOP_H + SHIELD_H / 2.0 && x < s.size[0] + half && y < s.size[1] + SHIELD_H
}

/// Interstate numbers along their roads, from Doppler's own list.
pub fn shields(s: &State, taken: &mut Vec<[f32; 4]>) -> El {
    let mut layer = el().key("shields").absolute(0.0, 0.0).w_full().h_full().inert();
    let zoom = s.camera.zoom;
    if !s.layers.names || zoom < SHIELDS_FROM {
        return layer;
    }
    let cities = PLACES.iter().take_while(|p| p.population >= BIG_CITY).map(|p| name_room(p, s.camera.project(p.at, s.size)).2);
    let cities: Vec<_> = cities.filter(|r| overlap(*r, [-EDGE, -EDGE, s.size[0] + EDGE, s.size[1] + EDGE])).collect();
    for (i, shield) in names::shields(zoom) {
        let [x, y] = s.camera.project(shield.at, s.size);
        if !in_view(s, [x, y], shield_width(shield.number)) || cities.iter().any(|c| overlap(room(shield.number, [x, y]), *c)) {
            continue;
        }
        layer = layer.children(sign(s.theme, Network::Interstate, shield.number, [x, y], taken).map(|sign| sign.key(format!("shield-{i}"))));
    }
    layer
}

fn room(number: &str, [x, y]: [f32; 2]) -> [f32; 4] {
    let (w, h) = (shield_width(number) / 2.0 + 2.0, SHIELD_H / 2.0 + 2.0);
    [x - w, y - h, x + w, y + h]
}

/// A highway's number on its sign, if there's room for it.
pub fn sign(t: Theme, network: Network, number: &str, at: [f32; 2], taken: &mut Vec<[f32; 4]>) -> Option<El> {
    let (w, rect) = (shield_width(number), room(number, at));
    if taken.iter().any(|t| overlap(rect, *t)) {
        return None;
    }
    taken.push(rect);
    let (black, white) = (Color::srgb(0x1b2028), Color::srgb(0xffffff));
    let (shape, ink, down) = match network {
        Network::Interstate => (outline(w, t.shield(), white.alpha(0.8)), white, 1.5),
        Network::Us => (outline(w, white, black.alpha(0.75)), black, 1.5),
        Network::State => {
            (Shape::new().rounded_rect([0.5, 2.0, w - 1.0, 16.0], 8.0, black.alpha(0.75)).rounded_rect([1.5, 3.0, w - 3.0, 14.0], 7.0, white), black, 0.0)
        }
    };
    let number = text(number.to_owned()).font(NUMBER).color(ink);
    let sign = row().w(w).h(SHIELD_H).pb(down).items_center().justify_center().child(canvas(shape).absolute(0.0, 0.0).size(w, SHIELD_H)).child(number);
    Some(sign.absolute((at[0] - w / 2.0).round(), (at[1] - SHIELD_H / 2.0).round()).frame_motion(Anim::INSTANT).transition(Transition::none()))
}

fn shield_width(number: &str) -> f32 {
    match number.len() {
        ..=2 => 20.0,
        3 if number.ends_with(char::is_alphabetic) => 30.0,
        3 => 26.0,
        _ => 32.0,
    }
}

/// The interstate shield: two shallow scallops along the top, and sides that curve in to a point.
fn outline(w: f32, fill: Color, rim: Color) -> Shape {
    let x = |along: f32| along * w;
    let path = format!(
        "M{} 1.2Q{} 3.4 {} 1.6Q{} 3.4 {} 1.2C{} 5 {} 8 {} 10.5C{} 15 {} 17.4 {} 19.2C{} 17.4 {} 15 {} 10.5C{} 8 {} 5 {} 1.2Z",
        x(0.17),
        x(0.34),
        x(0.5),
        x(0.66),
        x(0.83),
        x(0.93),
        x(0.96),
        x(0.95),
        x(0.93),
        x(0.7),
        x(0.5),
        x(0.3),
        x(0.07),
        x(0.05),
        x(0.04),
        x(0.07),
        x(0.17),
    );
    Shape::new().fill_svg(&path, fill).stroke_svg(&path, 1.0, LineCap::Round, rim)
}

/// County names, each only where it fits inside its county and clear of everything else, `lines` included.
pub fn counties(s: &State, taken: &mut Vec<[f32; 4]>, lines: &[[[f32; 2]; 2]]) -> El {
    let t = s.theme;
    let mut layer = el().key("counties").absolute(0.0, 0.0).w_full().h_full().inert();
    let zoom = s.camera.zoom;
    if !s.layers.names || zoom < counties_from(s) {
        return layer;
    }
    for (i, county) in names::counties(zoom) {
        let half = width(&county.name) as f32 / 2.0;
        let clear = county.spots.iter().filter(|spot| spot.fits <= zoom).find_map(|spot| {
            let [x, y] = s.camera.project(spot.at, s.size);
            let rect = [x - half - 4.0, y - 8.0, x + half + 4.0, y + 8.0];
            (in_view(s, [x, y], half) && !taken.iter().any(|t| overlap(rect, *t)) && !lines.iter().any(|l| section::clip(*l, rect).is_some()))
                .then_some(([x, y], rect))
        });
        let Some(([x, y], rect)) = clear else { continue };
        taken.push(rect);
        let name = text(county.name.as_str()).font(COUNTY).color(t.county()).text_stroke(1.6, t.name_halo());
        let place = row().key(format!("county-{i}")).w(2.0 * half).h(12.0).items_center().justify_center().child(name);
        layer = layer.child(place.absolute((x - half).round(), (y - 6.0).round()).frame_motion(Anim::INSTANT).transition(Transition::none()));
    }
    layer
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geo::{Camera, Point};

    fn state(lat: f64, lon: f64, metres: f64) -> State {
        let mut s = State::new();
        s.size = [1280.0, 820.0];
        s.camera = Camera::around(Point::from_lat_lon(lat, lon), metres, s.size);
        s
    }

    fn no_lines(s: &State, taken: &mut Vec<[f32; 4]>) -> El {
        counties(s, taken, &[])
    }

    fn count(s: &State, draw: fn(&State, &mut Vec<[f32; 4]>) -> El) -> usize {
        let mut taken = Vec::new();
        draw(s, &mut taken);
        taken.len()
    }

    #[test]
    fn names_wait_for_a_closer_map_and_can_be_turned_off() {
        let mut s = state(35.33, -97.28, 190_000.0);
        assert_eq!(count(&s, no_lines), 0, "one radar's own view");
        assert!(count(&s, shields) > 0);
        s.camera = Camera::around(s.camera.center, 80_000.0, s.size);
        assert!(count(&s, no_lines) > 5);
        s.layers.names = false;
        assert_eq!((count(&s, no_lines), count(&s, shields)), (0, 0));
        assert_eq!(count(&State { camera: geo::country(s.size), ..state(39.0, -98.0, 80_000.0) }, shields), 0, "the whole country");
    }

    #[test]
    fn a_county_gives_way_to_what_is_already_there() {
        let s = state(35.33, -97.28, 80_000.0);
        let mut taken = vec![[0.0, 0.0, 1280.0, 410.0]];
        counties(&s, &mut taken, &[]);
        assert!(taken.len() > 1);
        for (i, a) in taken.iter().enumerate() {
            assert!(taken[..i].iter().all(|b| !overlap(*a, *b)), "{a:?}");
        }
    }

    #[test]
    fn shields_leave_big_cities_their_names() {
        for (lat, lon) in [(35.47, -97.52), (33.75, -84.39), (40.73, -74.17)] {
            for metres in [190_000.0, 100_000.0, 40_000.0, 15_000.0] {
                let s = state(lat, lon, metres);
                let mut taken = Vec::new();
                shields(&s, &mut taken);
                for city in PLACES.iter().take_while(|p| p.population >= BIG_CITY) {
                    let room = name_room(city, s.camera.project(city.at, s.size)).2;
                    assert!(taken.iter().all(|t| !overlap(*t, room)), "{} at {metres}", city.name);
                }
            }
        }
    }
}
