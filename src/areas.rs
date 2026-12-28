//! The ground under the Weather Service's zones, for warnings that name zones rather than draw a shape.
//!
//! The outlines are simplified, and only for drawing: a warning is matched to a place by the zones' codes. They're
//! redrawn about twice a year, so one that isn't here has to be listed and matched all the same.

use std::collections::{BTreeSet, HashMap};
use std::io::Read;
use std::sync::LazyLock;

use crate::geo::{ORIGIN, Point};
use crate::zones::FIRE;

/// Made by `tools/build_basemap.py`, which says how it's laid out.
static ZONES: &[u8] = include_bytes!("../assets/zones.bin");
/// Steps across the world in that file.
const GRID: f64 = (1 << 19) as f64;

type Corner = [i32; 2];

/// The ground under some zones, as one shape.
#[derive(Debug, Default, PartialEq)]
pub struct Area {
    /// Its edges in no order, as offsets from the map's origin. A border that two of the zones share isn't one.
    pub edges: Vec<[f32; 4]>,
    /// The triangles that fill it.
    pub fill: Vec<[f32; 2]>,
    pub bounds: Option<(Point, Point)>,
    /// How many of the zones aren't on the map, or have been drawn since it was made.
    pub missing: usize,
}

impl Area {
    pub fn of<'a>(zones: impl IntoIterator<Item = &'a str>) -> Self {
        let mut area = Self::default();
        let mut edges: HashMap<[Corner; 2], bool> = HashMap::new();
        for zone in zones.into_iter().collect::<BTreeSet<_>>() {
            let Some(rings) = ATLAS.rings(zone) else {
                area.missing += 1;
                continue;
            };
            for ring in &rings {
                for (&a, &b) in sides(ring) {
                    // An edge that comes up twice has the area on both sides.
                    edges.entry([a.min(b), a.max(b)]).and_modify(|once| *once = !*once).or_insert(true);
                }
            }
            area.fill.extend(filled(&rings));
        }
        let mut edges: Vec<[Corner; 2]> = edges.into_iter().filter(|(_, once)| *once).map(|(edge, _)| edge).collect();
        // In the same order each time, so that the same zones make the same area.
        edges.sort_unstable();
        area.add(edges.into_iter().map(|[a, b]| [point(a), point(b)]));
        area
    }

    /// Adds a warning's own shape.
    pub fn include(&mut self, ring: &[Point]) {
        let flat: Vec<f64> = ring.iter().flat_map(|p| [p.x - ORIGIN.x, p.y - ORIGIN.y]).collect();
        self.fill.extend(earcutr::earcut(&flat, &[], 2).unwrap_or_default().into_iter().map(|i| ring[i].local()));
        self.add(sides(ring).map(|(a, b)| [*a, *b]));
    }

    fn add(&mut self, edges: impl Iterator<Item = [Point; 2]>) {
        for [a, b] in edges {
            let (lo, hi) = self.bounds.unwrap_or((a, a));
            self.bounds =
                Some((Point { x: lo.x.min(a.x).min(b.x), y: lo.y.min(a.y).min(b.y) }, Point { x: hi.x.max(a.x).max(b.x), y: hi.y.max(a.y).max(b.y) }));
            self.edges.push([a.local()[0], a.local()[1], b.local()[0], b.local()[1]]);
        }
    }

    pub fn contains(&self, p: Point) -> bool {
        let [x, y] = p.local();
        let is_crossed = |[ax, ay, bx, by]: &&[f32; 4]| (*ay > y) != (*by > y) && x < (bx - ax) * (y - ay) / (by - ay) + ax;
        self.edges.iter().filter(is_crossed).count() % 2 == 1
    }
}

/// Each corner of a ring with the next, and the last with the first.
pub fn sides<T>(ring: &[T]) -> impl Iterator<Item = (&T, &T)> {
    ring.iter().zip(ring.iter().cycle().skip(1))
}

struct Atlas {
    bytes: Vec<u8>,
    /// Where each zone's rings begin.
    zones: HashMap<String, usize>,
}

static ATLAS: LazyLock<Atlas> = LazyLock::new(Atlas::open);

impl Atlas {
    fn open() -> Self {
        let mut bytes = Vec::new();
        flate2::read::ZlibDecoder::new(ZONES).read_to_end(&mut bytes).expect("the embedded zones are whole");
        let mut zones = HashMap::new();
        let mut at = 4;
        while at < bytes.len() {
            let name = at + 1..at + 1 + bytes[at] as usize;
            at = name.end;
            zones.insert(String::from_utf8_lossy(&bytes[name]).into_owned(), at);
            rings_at(&bytes, &mut at);
        }
        Self { bytes, zones }
    }

    /// The outlines of a zone, and of the holes in it.
    fn rings(&self, zone: &str) -> Option<Vec<Vec<Corner>>> {
        let mut at = *self.zones.get(zone)?;
        let rings = rings_at(&self.bytes, &mut at);
        // The same ground as the forecast zone with its code.
        if rings.is_empty() { self.rings(zone.strip_prefix(FIRE)?) } else { Some(rings) }
    }
}

fn number(bytes: &[u8], at: &mut usize) -> i32 {
    let (mut whole, mut shift) = (0u32, 0);
    loop {
        let byte = bytes[*at];
        *at += 1;
        whole |= ((byte & 127) as u32) << shift;
        shift += 7;
        if byte < 128 {
            return (whole >> 1) as i32 ^ -((whole & 1) as i32);
        }
    }
}

fn rings_at(bytes: &[u8], at: &mut usize) -> Vec<Vec<Corner>> {
    let mut next = || number(bytes, at);
    let count = next();
    let mut ring = |_| {
        let mut corner = [0; 2];
        (0..next())
            .map(|_| {
                corner = [corner[0] + next(), corner[1] + next()];
                corner
            })
            .collect()
    };
    (0..count).map(&mut ring).collect()
}

fn point([x, y]: Corner) -> Point {
    Point { x: x as f64 / GRID, y: y as f64 / GRID }
}

/// Triangles that fill a zone, whose rings are outlines each followed by the holes in it.
fn filled(rings: &[Vec<Corner>]) -> Vec<[f32; 2]> {
    let mut parts: Vec<Vec<&Vec<Corner>>> = Vec::new();
    for ring in rings {
        match parts.last_mut().filter(|part| is_inside(ring[0], part[0])) {
            Some(part) => part.push(ring),
            None => parts.push(vec![ring]),
        }
    }
    let mut fill = Vec::new();
    for part in parts {
        let corners: Vec<Corner> = part.iter().flat_map(|ring| ring.iter().copied()).collect();
        // Small numbers, which the arithmetic keeps exact.
        let flat: Vec<f64> = corners.iter().flat_map(|c| [(c[0] - corners[0][0]) as f64, (c[1] - corners[0][1]) as f64]).collect();
        let holes: Vec<usize> = part[..part.len() - 1]
            .iter()
            .scan(0, |at, ring| {
                *at += ring.len();
                Some(*at)
            })
            .collect();
        fill.extend(earcutr::earcut(&flat, &holes, 2).unwrap_or_default().into_iter().map(|i| point(corners[i]).local()));
    }
    fill
}

fn is_inside(p: Corner, ring: &[Corner]) -> bool {
    let [x, y] = p.map(f64::from);
    let is_crossed = |(a, b): &(&Corner, &Corner)| {
        let ([ax, ay], [bx, by]) = (a.map(f64::from), b.map(f64::from));
        (ay > y) != (by > y) && x < (bx - ax) * (y - ay) / (by - ay) + ax
    };
    sides(ring).filter(is_crossed).count() % 2 == 1
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(lat: f64, lon: f64) -> Point {
        Point::from_lat_lon(lat, lon)
    }

    #[test]
    fn a_zone_is_where_it_should_be() {
        for (zone, inside, outside) in [
            ("OKC109", at(35.47, -97.52), at(35.2, -97.4)),
            ("OKZ025", at(35.47, -97.52), at(36.2, -97.5)),
            ("GMZ056", at(27.0, -90.0), at(30.0, -90.0)),
            ("LMZ874", at(43.0, -87.0), at(43.0, -88.5)),
        ] {
            let area = Area::of([zone]);
            assert!(area.contains(inside) && !area.contains(outside), "{zone}");
            let (lo, hi) = area.bounds.unwrap();
            assert!(lo.x < inside.x && inside.x < hi.x && lo.y < inside.y && inside.y < hi.y);
        }
    }

    #[test]
    fn a_fire_weather_zone_is_not_the_forecast_zone_with_its_code() {
        // The service puts this spot in HIZ054 for forecasts, and in HIZ340 for fire weather.
        let kohala = at(20.02, -155.67);
        assert!(Area::of(["HIZ054"]).contains(kohala) && Area::of(["fire/HIZ340"]).contains(kohala));
        assert!(!Area::of(["fire/HIZ308"]).contains(kohala));
        assert_eq!(Area::of(["fire/OKZ025"]).edges, Area::of(["OKZ025"]).edges, "in Oklahoma they're the same");
    }

    #[test]
    fn neighbours_join_without_the_border_between_them() {
        let (one, two) = (Area::of(["OKZ025"]), Area::of(["OKZ026"]));
        let both = Area::of(["OKZ026", "OKZ025", "OKZ025"]);
        let shared = one.edges.iter().filter(|e| two.edges.contains(e)).count();
        assert!(shared > 0);
        assert_eq!(both.edges.len(), one.edges.len() + two.edges.len() - 2 * shared);
        assert_eq!(both.fill.len(), one.fill.len() + two.fill.len());
        assert!(both.contains(at(35.47, -97.52)));
    }

    /// How much ground, in square units of the map.
    fn size(area: &Area) -> [f64; 2] {
        let cross =
            |a: [f32; 2], b: [f32; 2], c: [f32; 2]| ((b[0] - a[0]) as f64 * (c[1] - a[1]) as f64 - (b[1] - a[1]) as f64 * (c[0] - a[0]) as f64).abs() / 2.0;
        let (lo, hi) = area.bounds.unwrap();
        // The part of a grid of points that's inside, against the triangles.
        const N: usize = 90;
        let step = |i: usize| (i as f64 + 0.5) / N as f64;
        let spots = (0..N * N).map(|i| Point { x: lo.x + (hi.x - lo.x) * step(i % N), y: lo.y + (hi.y - lo.y) * step(i / N) });
        let share = spots.filter(|p| area.contains(*p)).count() as f64 / (N * N) as f64;
        [area.fill.chunks(3).map(|t| cross(t[0], t[1], t[2])).sum(), share * (hi.x - lo.x) * (hi.y - lo.y)]
    }

    #[test]
    fn the_fill_covers_the_area_and_leaves_its_holes() {
        // Islands, a county around a city of its own, waters around islands, and a few from every part of the file.
        let mut zones: Vec<&str> = ATLAS.zones.keys().map(String::as_str).collect();
        zones.sort_unstable();
        for zone in ["HIC009", "VAC003", "MEZ029", "PZZ530"].into_iter().chain(zones.into_iter().step_by(97)) {
            let [filled, inside] = size(&Area::of([zone]));
            assert!((filled / inside - 1.0).abs() < 0.08, "{zone}: {filled:e} filled of {inside:e}");
        }
        let around = Area::of(["VAC003"]);
        assert!(around.contains(at(38.1, -78.6)) && !around.contains(at(38.035, -78.485)), "Charlottesville isn't in Albemarle County");
    }

    #[test]
    fn a_zone_that_is_not_in_the_file_is_counted_and_costs_no_other() {
        let area = Area::of(["OKZ025", "OKZ999", "GUZ001"]);
        assert_eq!((area.missing, area.edges.len()), (2, Area::of(["OKZ025"]).edges.len()));
        let nowhere = Area::of(["GUZ001"]);
        assert!(nowhere.bounds.is_none() && nowhere.edges.is_empty() && !nowhere.contains(at(35.0, -97.0)));
    }

    #[test]
    fn every_zone_can_be_read() {
        assert_eq!(ATLAS.zones.len(), u32::from_le_bytes(ATLAS.bytes[..4].try_into().unwrap()) as usize);
        for zone in ATLAS.zones.keys() {
            assert!(ATLAS.rings(zone).is_some_and(|rings| rings.iter().all(|r| r.len() > 2)), "{zone}");
        }
    }
}
