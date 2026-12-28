//! Reads a street tile, a Mapbox Vector Tile in the OpenMapTiles schema, into shapes ready to draw.

use std::ops::Range;

use super::TileId;
use crate::geo::PLACES;
use crate::net::Result;

/// How many steps across a tile its coordinates have.
pub const EXTENT: f64 = 4096.0;

/// Filled ground, in the order it's drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fill {
    Green,
    Water,
    /// Piers and causeways, over the water.
    Land,
    Airfield,
    Building,
}

impl Fill {
    const ALL: [Fill; 5] = [Fill::Green, Fill::Water, Fill::Land, Fill::Airfield, Fill::Building];

    fn of(layer: &str, class: &str, z: u8) -> Option<Self> {
        Some(match layer {
            "water" => Fill::Water,
            "building" => Fill::Building,
            "landcover" if matches!(class, "grass" | "wood") && z >= 9 => Fill::Green,
            "landuse" if matches!(class, "cemetery" | "pitch" | "park" | "zoo") => Fill::Green,
            "park" if z >= 9 => Fill::Green,
            "aeroway" if class != "aerodrome" => Fill::Airfield,
            "transportation" if matches!(class, "pier" | "bridge") => Fill::Land,
            _ => return None,
        })
    }
}

/// Lines, in the order they're drawn: the biggest roads last.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Line {
    Stream,
    Taxiway,
    Runway,
    Path,
    Rail,
    Service,
    Minor,
    Tertiary,
    Secondary,
    Primary,
    Ramp,
    Motorway,
    County,
    State,
}

impl Line {
    const ALL: [Line; 14] = [
        Line::Stream,
        Line::Taxiway,
        Line::Runway,
        Line::Path,
        Line::Rail,
        Line::Service,
        Line::Minor,
        Line::Tertiary,
        Line::Secondary,
        Line::Primary,
        Line::Ramp,
        Line::Motorway,
        Line::County,
        Line::State,
    ];

    fn of(layer: &str, f: &Feature<'_>) -> Option<Self> {
        match (layer, f.text("class")) {
            ("waterway", _) => Some(Line::Stream),
            ("aeroway", "runway") => Some(Line::Runway),
            ("aeroway", "taxiway") => Some(Line::Taxiway),
            ("transportation", class) => Self::road(class, f.number("ramp") == Some(1)),
            ("boundary", _) if f.number("maritime") != Some(1) => Self::border(f.number("admin_level")?),
            _ => None,
        }
    }

    fn border(level: i64) -> Option<Self> {
        match level {
            ..=4 => Some(Line::State),
            5 | 6 => Some(Line::County),
            _ => None,
        }
    }

    fn road(class: &str, ramp: bool) -> Option<Self> {
        Some(match class {
            "motorway" if ramp => Line::Ramp,
            "motorway" => Line::Motorway,
            "trunk" | "primary" | "secondary" if ramp => Line::Tertiary,
            "trunk" | "primary" => Line::Primary,
            "secondary" => Line::Secondary,
            "tertiary" => Line::Tertiary,
            "minor" => Line::Minor,
            "service" => Line::Service,
            "track" | "path" => Line::Path,
            "rail" | "transit" => Line::Rail,
            // Ferries, and roads that aren't open yet.
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Network {
    Interstate,
    Us,
    State,
}

/// A road's name or number, and the line it runs along.
pub struct Street {
    pub name: Option<String>,
    pub number: Option<(Network, String)>,
    /// 0 for the biggest roads.
    pub rank: u8,
    pub line: Vec<[i16; 2]>,
}

/// A part of a city, or a place too small for Doppler's own list.
pub struct Area {
    pub name: String,
    pub at: [i16; 2],
    pub rank: u8,
}

/// A tile's shapes, in steps of [`EXTENT`] from its north-west corner.
#[derive(Default)]
pub struct Streets {
    pub points: Vec<[i16; 2]>,
    pub indices: Vec<u32>,
    pub fills: Vec<(Fill, Range<u32>)>,
    /// Each a line from one point to another.
    pub segments: Vec<[i16; 4]>,
    /// The outlines of `fills`, in `segments`.
    pub edges: Vec<(Fill, Range<u32>)>,
    pub lines: Vec<(Line, Range<u32>)>,
    pub streets: Vec<Street>,
    pub areas: Vec<Area>,
}

impl Streets {
    pub fn bytes(&self) -> usize {
        let words: usize = self.streets.iter().map(|s| 64 + s.line.len() * 4).sum();
        self.points.len() * 4 + self.indices.len() * 4 + self.segments.len() * 8 + words + self.areas.len() * 48
    }
}

pub fn read(id: TileId, bytes: &[u8]) -> Result<Streets> {
    let mut build = Build { id, ..Build::default() };
    let mut tile = Reader(bytes);
    while let Some((field, value)) = tile.next()? {
        if let (3, Field::Bytes(layer)) = (field, value) {
            build.layer(layer)?;
        }
    }
    Ok(build.finish())
}

// ---- protocol buffers

struct Reader<'a>(&'a [u8]);

enum Field<'a> {
    Number(u64),
    Bytes(&'a [u8]),
}

impl<'a> Reader<'a> {
    fn number(&mut self) -> Result<u64> {
        let mut out = 0;
        for shift in (0..64).step_by(7) {
            let (&byte, rest) = self.0.split_first().ok_or("the tile is cut short")?;
            self.0 = rest;
            out |= ((byte & 127) as u64) << shift;
            if byte < 128 {
                return Ok(out);
            }
        }
        Err("the tile has a number without end".into())
    }

    fn take(&mut self, count: u64) -> Result<&'a [u8]> {
        let (taken, rest) = usize::try_from(count).ok().and_then(|n| self.0.split_at_checked(n)).ok_or("the tile is cut short")?;
        self.0 = rest;
        Ok(taken)
    }

    fn next(&mut self) -> Result<Option<(u64, Field<'a>)>> {
        if self.0.is_empty() {
            return Ok(None);
        }
        let key = self.number()?;
        let value = match key & 7 {
            0 => Field::Number(self.number()?),
            1 => Field::Bytes(self.take(8)?),
            2 => {
                let count = self.number()?;
                Field::Bytes(self.take(count)?)
            }
            5 => Field::Bytes(self.take(4)?),
            _ => return Err("the tile isn\u{2019}t one Doppler can read".into()),
        };
        Ok(Some((key >> 3, value)))
    }

    fn numbers(mut self) -> Result<Vec<u64>> {
        let mut out = Vec::new();
        while !self.0.is_empty() {
            out.push(self.number()?);
        }
        Ok(out)
    }
}

/// A number that was written with its sign in the last bit.
fn signed(n: u64) -> i64 {
    (n >> 1) as i64 ^ -((n & 1) as i64)
}

// ---- features

#[derive(Clone, Copy)]
enum Tag<'a> {
    Text(&'a str),
    Number(i64),
    Other,
}

impl<'a> Tag<'a> {
    fn read(bytes: &'a [u8]) -> Result<Self> {
        Ok(match Reader(bytes).next()? {
            Some((1, Field::Bytes(text))) => Tag::Text(std::str::from_utf8(text)?),
            Some((4 | 5 | 7, Field::Number(n))) => Tag::Number(n as i64),
            Some((6, Field::Number(n))) => Tag::Number(signed(n)),
            _ => Tag::Other,
        })
    }
}

struct Feature<'a> {
    keys: &'a [&'a str],
    values: &'a [Tag<'a>],
    tags: Vec<u64>,
    kind: u64,
    geometry: &'a [u8],
}

impl<'a> Feature<'a> {
    fn read(bytes: &'a [u8], keys: &'a [&'a str], values: &'a [Tag<'a>]) -> Result<Self> {
        let mut feature = Self { keys, values, tags: Vec::new(), kind: 0, geometry: &[] };
        let mut fields = Reader(bytes);
        while let Some(field) = fields.next()? {
            match field {
                (2, Field::Bytes(tags)) => feature.tags = Reader(tags).numbers()?,
                (3, Field::Number(kind)) => feature.kind = kind,
                (4, Field::Bytes(geometry)) => feature.geometry = geometry,
                _ => {}
            }
        }
        Ok(feature)
    }

    fn tag(&self, name: &str) -> Option<Tag<'a>> {
        let pair = self.tags.as_chunks::<2>().0.iter().find(|t| self.keys.get(t[0] as usize).is_some_and(|k| *k == name))?;
        self.values.get(pair[1] as usize).copied()
    }

    fn text(&self, name: &str) -> &'a str {
        match self.tag(name) {
            Some(Tag::Text(text)) => text,
            _ => "",
        }
    }

    fn number(&self, name: &str) -> Option<i64> {
        match self.tag(name) {
            Some(Tag::Number(number)) => Some(number),
            _ => None,
        }
    }
}

const POINT: u64 = 1;
const LINE: u64 = 2;
const POLYGON: u64 = 3;

/// Every line or ring of a shape. A ring's first point isn't repeated at its end.
fn parts(geometry: &[u8], scale: f64) -> Result<Vec<Vec<[i16; 2]>>> {
    let mut numbers = Reader(geometry).numbers()?.into_iter();
    let (mut out, mut at): (Vec<Vec<[i16; 2]>>, [i64; 2]) = (Vec::new(), [0, 0]);
    while let Some(command) = numbers.next() {
        let (verb, count) = (command & 7, command >> 3);
        if verb == 7 {
            continue;
        }
        for _ in 0..count {
            for along in &mut at {
                let step = numbers.next().ok_or("a shape in the tile is cut short")?;
                *along = along.saturating_add(signed(step));
            }
            let point = at.map(|v| (v as f64 * scale).round().clamp(i16::MIN as f64, i16::MAX as f64) as i16);
            match (verb, out.last_mut()) {
                (1, _) => out.push(vec![point]),
                (2, Some(part)) => {
                    if part.last() != Some(&point) {
                        part.push(point);
                    }
                }
                _ => return Err("a shape in the tile makes no sense".into()),
            }
        }
    }
    Ok(out)
}

/// Twice a ring's area: positive for an outline, negative for a hole.
fn doubled_area(ring: &[[i16; 2]]) -> f64 {
    let next = ring.iter().cycle().skip(1);
    ring.iter().zip(next).map(|(a, b)| a[0] as f64 * b[1] as f64 - b[0] as f64 * a[1] as f64).sum()
}

// ---- the tile

#[derive(Default)]
struct Build {
    id: TileId,
    points: Vec<[i16; 2]>,
    indices: [Vec<u32>; Fill::ALL.len()],
    edges: [Vec<[i16; 4]>; Fill::ALL.len()],
    lines: [Vec<[i16; 4]>; Line::ALL.len()],
    streets: Vec<Street>,
    areas: Vec<Area>,
}

impl Build {
    fn layer(&mut self, bytes: &[u8]) -> Result<()> {
        let (mut name, mut keys, mut values, mut features, mut extent) = ("", Vec::new(), Vec::new(), Vec::new(), EXTENT);
        let mut layer = Reader(bytes);
        while let Some(field) = layer.next()? {
            match field {
                (1, Field::Bytes(text)) => name = std::str::from_utf8(text)?,
                (2, Field::Bytes(feature)) => features.push(feature),
                (3, Field::Bytes(text)) => keys.push(std::str::from_utf8(text)?),
                (4, Field::Bytes(value)) => values.push(Tag::read(value)?),
                (5, Field::Number(n)) if n > 0 => extent = n as f64,
                _ => {}
            }
        }
        const USED: [&str; 11] =
            ["water", "waterway", "landcover", "landuse", "park", "aeroway", "building", "transportation", "transportation_name", "boundary", "place"];
        if !USED.contains(&name) {
            return Ok(());
        }
        for bytes in features {
            self.feature(name, &Feature::read(bytes, &keys, &values)?, EXTENT / extent)?;
        }
        Ok(())
    }

    fn feature(&mut self, layer: &str, f: &Feature<'_>, scale: f64) -> Result<()> {
        match f.kind {
            POLYGON => self.polygon(layer, f, scale),
            LINE if layer == "transportation_name" => self.street(f, scale),
            LINE => self.line(layer, f, scale),
            POINT if layer == "place" => self.place(f, scale),
            _ => Ok(()),
        }
    }

    fn polygon(&mut self, layer: &str, f: &Feature<'_>, scale: f64) -> Result<()> {
        if let Some(fill) = Fill::of(layer, f.text("class"), self.id.z) {
            self.fill(fill, &parts(f.geometry, scale)?);
        }
        Ok(())
    }

    fn line(&mut self, layer: &str, f: &Feature<'_>, scale: f64) -> Result<()> {
        let Some(line) = Line::of(layer, f) else { return Ok(()) };
        for part in parts(f.geometry, scale)? {
            self.lines[line as usize].extend(part.windows(2).map(|w| [w[0][0], w[0][1], w[1][0], w[1][1]]));
        }
        Ok(())
    }

    fn place(&mut self, f: &Feature<'_>, scale: f64) -> Result<()> {
        let rank = match f.text("class") {
            "town" | "village" => 0,
            "suburb" | "borough" | "quarter" => 1,
            "hamlet" | "neighbourhood" => 2,
            _ => return Ok(()),
        };
        let name = f.text("name");
        if let Some(&at) = parts(f.geometry, scale)?.first().and_then(|p| p.first()).filter(|_| !name.is_empty() && !self.is_listed(name)) {
            self.areas.push(Area { name: name.to_owned(), at, rank });
        }
        Ok(())
    }

    /// Doppler's own list has this place, near here, and will name it.
    fn is_listed(&self, name: &str) -> bool {
        let (min, max) = self.id.bounds();
        let (near, plain) = (0.002, |name: &str| name.to_lowercase().replace("saint ", "st. ").replace(['\'', '\u{2019}'], ""));
        let name = plain(name);
        PLACES.iter().any(|p| p.at.x > min.x - near && p.at.x < max.x + near && p.at.y > min.y - near && p.at.y < max.y + near && plain(p.name) == name)
    }

    fn fill(&mut self, fill: Fill, rings: &[Vec<[i16; 2]>]) {
        // Less than a pixel or so, before the most detailed tiles.
        let least = if self.id.z < 14 { 48.0 } else { 0.0 };
        let mut shapes: Vec<Vec<&Vec<[i16; 2]>>> = Vec::new();
        for ring in rings.iter().filter(|r| r.len() > 2) {
            let area = doubled_area(ring);
            if area > 0.0 {
                shapes.push(vec![ring]);
            } else if let Some(shape) = shapes.last_mut().filter(|_| area < -least) {
                shape.push(ring);
            }
        }
        for shape in shapes.iter().filter(|s| doubled_area(s[0]) > least) {
            let (mut flat, mut holes) = (Vec::new(), Vec::new());
            for (i, ring) in shape.iter().enumerate() {
                if i > 0 {
                    holes.push(flat.len() / 2);
                }
                flat.extend(ring.iter().flatten().map(|&v| v as f64));
            }
            let Ok(triangles) = earcutr::earcut(&flat, &holes, 2) else { continue };
            let first = self.points.len() as u32;
            self.indices[fill as usize].extend(triangles.into_iter().map(|i| first + i as u32));
            for ring in shape {
                self.points.extend_from_slice(ring);
                self.edges[fill as usize].extend(ring.iter().zip(ring.iter().cycle().skip(1)).map(|(a, b)| [a[0], a[1], b[0], b[1]]));
            }
        }
    }

    fn street(&mut self, f: &Feature<'_>, scale: f64) -> Result<()> {
        let rank = match f.text("class") {
            "motorway" => 0,
            "trunk" | "primary" => 1,
            "secondary" => 2,
            "tertiary" => 3,
            "minor" => 4,
            "service" => 5,
            "path" | "track" => 6,
            _ => return Ok(()),
        };
        let number = f.text("ref").split(';').next().unwrap_or_default().trim();
        let network = match f.text("network") {
            // Alaska's interstates are signed as state routes, such as "AK 1".
            "us-interstate" if !number.starts_with(|c: char| c.is_ascii_digit()) => Some(Network::State),
            "us-interstate" => Some(Network::Interstate),
            "us-highway" => Some(Network::Us),
            "us-state" => Some(Network::State),
            _ => None,
        };
        let number = network.filter(|_| (1..=4).contains(&number.chars().count())).map(|n| (n, number.to_owned()));
        let name = Some(f.text("name")).filter(|n| !n.is_empty()).map(str::to_owned);
        if name.is_none() && number.is_none() {
            return Ok(());
        }
        for line in parts(f.geometry, scale)?.into_iter().filter(|l| l.len() > 1) {
            self.streets.push(Street { name: name.clone(), number: number.clone(), rank, line });
        }
        Ok(())
    }

    fn finish(mut self) -> Streets {
        let mut out = Streets { points: self.points, ..Streets::default() };
        for fill in Fill::ALL {
            let (from, edge) = (out.indices.len() as u32, out.segments.len() as u32);
            out.indices.append(&mut self.indices[fill as usize]);
            out.segments.append(&mut self.edges[fill as usize]);
            if out.indices.len() as u32 > from {
                out.fills.push((fill, from..out.indices.len() as u32));
                out.edges.push((fill, edge..out.segments.len() as u32));
            }
        }
        for line in Line::ALL {
            let from = out.segments.len() as u32;
            out.segments.append(&mut self.lines[line as usize]);
            if out.segments.len() as u32 > from {
                out.lines.push((line, from..out.segments.len() as u32));
            }
        }
        // The biggest roads get their names first, then the longest.
        let length = |s: &Street| s.line.windows(2).map(|w| (w[0][0] as f64 - w[1][0] as f64).hypot(w[0][1] as f64 - w[1][1] as f64)).sum::<f64>();
        let mut streets: Vec<(f64, Street)> = self.streets.into_iter().map(|s| (length(&s), s)).collect();
        streets.sort_by(|a, b| a.1.rank.cmp(&b.1.rank).then(b.0.total_cmp(&a.0)));
        out.streets = streets.into_iter().map(|s| s.1).collect();
        self.areas.sort_by_key(|a| a.rank);
        out.areas = self.areas;
        out
    }
}

/// Writes small tiles for tests.
#[cfg(test)]
pub mod write {
    fn number(out: &mut Vec<u8>, mut n: u64) {
        while n > 127 {
            out.push(n as u8 | 128);
            n >>= 7;
        }
        out.push(n as u8);
    }

    fn bytes(out: &mut Vec<u8>, field: u64, body: &[u8]) {
        number(out, field << 3 | 2);
        number(out, body.len() as u64);
        out.extend_from_slice(body);
    }

    pub enum Shape<'a> {
        Point([i32; 2]),
        Line(&'a [[i32; 2]]),
        /// An outline, clockwise on screen, then any holes the other way.
        Polygon(&'a [&'a [[i32; 2]]]),
    }

    pub struct Layer {
        name: &'static str,
        keys: Vec<String>,
        values: Vec<Vec<u8>>,
        features: Vec<Vec<u8>>,
    }

    impl Layer {
        pub fn new(name: &'static str) -> Self {
            Self { name, keys: Vec::new(), values: Vec::new(), features: Vec::new() }
        }

        /// Adds a shape. A tag that's a number is written as one.
        pub fn add(&mut self, tags: &[(&str, &str)], shape: &Shape<'_>) -> &mut Self {
            let mut pairs = Vec::new();
            for (key, value) in tags {
                let mut body = Vec::new();
                match value.parse::<u64>() {
                    Ok(n) if *key != "ref" && *key != "name" => {
                        number(&mut body, 4 << 3);
                        number(&mut body, n);
                    }
                    _ => bytes(&mut body, 1, value.as_bytes()),
                }
                number(&mut pairs, self.keys.len() as u64);
                number(&mut pairs, self.values.len() as u64);
                self.keys.push((*key).to_owned());
                self.values.push(body);
            }
            let (mut geometry, mut at) = (Vec::new(), [0, 0]);
            let mut run = |verb: u64, points: &[[i32; 2]]| {
                number(&mut geometry, (points.len() as u64) << 3 | verb);
                for p in points {
                    for i in 0..2 {
                        let step = (p[i] - at[i]) as i64;
                        number(&mut geometry, (step << 1 ^ step >> 63) as u64);
                        at[i] = p[i];
                    }
                }
            };
            let kind = match shape {
                Shape::Point(p) => {
                    run(1, &[*p]);
                    super::POINT
                }
                Shape::Line(line) => {
                    run(1, &line[..1]);
                    run(2, &line[1..]);
                    super::LINE
                }
                Shape::Polygon(rings) => {
                    for ring in *rings {
                        run(1, &ring[..1]);
                        run(2, &ring[1..]);
                        run(7, &[]);
                    }
                    super::POLYGON
                }
            };
            let mut feature = Vec::new();
            bytes(&mut feature, 2, &pairs);
            number(&mut feature, 3 << 3);
            number(&mut feature, kind);
            bytes(&mut feature, 4, &geometry);
            self.features.push(feature);
            self
        }
    }

    pub fn tile(layers: &[Layer]) -> Vec<u8> {
        let mut out = Vec::new();
        for layer in layers {
            let mut body = Vec::new();
            bytes(&mut body, 1, layer.name.as_bytes());
            layer.features.iter().for_each(|f| bytes(&mut body, 2, f));
            layer.keys.iter().for_each(|k| bytes(&mut body, 3, k.as_bytes()));
            layer.values.iter().for_each(|v| bytes(&mut body, 4, v));
            bytes(&mut out, 3, &body);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::write::{Layer, Shape, tile};
    use super::*;
    use crate::geo::Point;

    fn tampa() -> TileId {
        TileId::over(Point::from_lat_lon(27.95, -82.46), 14)
    }

    fn sample() -> Vec<u8> {
        let mut water = Layer::new("water");
        let (outline, hole) = ([[0, 0], [1000, 0], [1000, 1000], [0, 1000]], [[400, 400], [400, 600], [600, 600], [600, 400]]);
        water.add(&[("class", "lake")], &Shape::Polygon(&[&outline, &hole]));
        let mut roads = Layer::new("transportation");
        roads.add(&[("class", "minor")], &Shape::Line(&[[0, 0], [100, 0], [100, 50]]));
        roads.add(&[("class", "motorway"), ("ramp", "1")], &Shape::Line(&[[-64, 10], [4160, 10]]));
        roads.add(&[("class", "motorway_construction")], &Shape::Line(&[[0, 0], [9, 9]]));
        let mut names = Layer::new("transportation_name");
        names.add(&[("class", "minor"), ("name", "Short Street")], &Shape::Line(&[[0, 0], [100, 0]]));
        names.add(&[("class", "minor"), ("name", "Long Street")], &Shape::Line(&[[0, 0], [900, 0]]));
        names.add(&[("class", "motorway"), ("ref", "275"), ("network", "us-interstate")], &Shape::Line(&[[0, 0], [50, 0]]));
        let mut places = Layer::new("place");
        places.add(&[("class", "suburb"), ("name", "Ybor City")], &Shape::Point([9, 7]));
        places.add(&[("class", "suburb"), ("name", "Tampa")], &Shape::Point([9, 7]));
        tile(&[water, roads, names, places, Layer::new("poi")])
    }

    #[test]
    fn alaskas_interstates_are_state_routes() {
        let mut names = Layer::new("transportation_name");
        names.add(&[("class", "motorway"), ("ref", "AK 1"), ("network", "us-interstate")], &Shape::Line(&[[0, 0], [50, 0]]));
        let s = read(tampa(), &tile(&[names])).unwrap();
        assert_eq!(s.streets[0].number, Some((Network::State, "AK 1".into())));
    }

    #[test]
    fn a_tile_becomes_shapes_and_names() {
        let s = read(tampa(), &sample()).unwrap();
        let area: f64 = s.indices.as_chunks::<3>().0.iter().map(|t| doubled_area(&[0, 1, 2].map(|i| s.points[t[i] as usize])).abs() / 2.0).sum();
        assert_eq!(area, 1000.0 * 1000.0 - 200.0 * 200.0, "the hole is left open");
        assert_eq!((s.fills.len(), s.edges[0].1.len()), (1, 8));
        let lines: Vec<(Line, usize)> = s.lines.iter().map(|(l, r)| (*l, r.len())).collect();
        assert_eq!(lines, [(Line::Minor, 2), (Line::Ramp, 1)], "a road being built isn't drawn");
        let names: Vec<_> = s.streets.iter().map(|s| s.name.as_deref().unwrap_or("275")).collect();
        assert_eq!(names, ["275", "Long Street", "Short Street"]);
        assert_eq!(s.streets[0].number, Some((Network::Interstate, "275".into())));
    }

    #[test]
    fn a_place_doppler_already_names_is_left_out() {
        let areas: Vec<_> = read(tampa(), &sample()).unwrap().areas.into_iter().map(|a| a.name).collect();
        assert_eq!(areas, ["Ybor City"]);
    }

    #[test]
    fn a_damaged_tile_is_an_error_and_never_a_crash() {
        let whole = sample();
        for cut in 1..whole.len() {
            read(tampa(), &whole[..cut]).ok();
            let mut bent = whole.clone();
            bent[cut] ^= 0x5a;
            read(tampa(), &bent).ok();
        }
        assert!(read(tampa(), &whole[..whole.len() - 1]).is_err());
        assert!(read(tampa(), &[]).unwrap().points.is_empty());
    }
}
