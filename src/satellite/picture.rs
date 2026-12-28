//! What a picture of the clouds is made of: sheets of codes, and the ground they lie over.

use super::goes::{self, Window};
use super::kind::{DARK, NO_DATA};
use super::nowcoast::Frame;
use super::{Plan, sunlight};
use crate::geo::{Camera, Point};

/// A piece of the map.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub min: Point,
    pub max: Point,
}

impl Area {
    pub(super) fn of(camera: Camera, size: [f32; 2]) -> Self {
        Self { min: camera.unproject([0.0; 2], size), max: camera.unproject(size, size) }
    }

    pub(super) fn meet(self, other: Self) -> Option<Self> {
        let min = Point { x: self.min.x.max(other.min.x), y: self.min.y.max(other.min.y) };
        let max = Point { x: self.max.x.min(other.max.x), y: self.max.y.min(other.max.y) };
        (min.x < max.x && min.y < max.y).then_some(Self { min, max })
    }

    pub(super) fn holds(self, inner: Self) -> bool {
        self.min.x <= inner.min.x && self.min.y <= inner.min.y && self.max.x >= inner.max.x && self.max.y >= inner.max.y
    }

    /// Places spread evenly inside it, so many across and down.
    pub(super) fn sample(self, across: usize) -> impl Iterator<Item = Point> {
        let along = move |from: f64, to: f64, i: usize| from + (to - from) * (i as f64 + 0.5) / across as f64;
        (0..across * across).map(move |i| Point { x: along(self.min.x, self.max.x, i % across), y: along(self.min.y, self.max.y, i / across) })
    }
}

/// Where a sheet's pixels lie.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ground {
    /// As a satellite sees them.
    Sky(Window),
    /// Laid out on the map.
    Map(Frame),
}

impl Ground {
    /// Pixels across and down.
    pub fn size(self) -> [usize; 2] {
        match self {
            Ground::Sky(w) => [w.cols, w.rows],
            Ground::Map(f) => [f.cols, f.rows],
        }
    }

    /// Where a place is on its own axes: the angles east and north its satellite sees it at, or its spot on the map.
    pub(super) fn spot(self, p: Point) -> Option<[f64; 2]> {
        match self {
            Ground::Sky(w) => w.bird.sees(p),
            Ground::Map(_) => Some([p.x, p.y]),
        }
    }

    /// Where a spot on its axes is in it, in pixels right and down from its corner, even if that's outside.
    pub(super) fn cell(self, [x, y]: [f64; 2]) -> [f64; 2] {
        let ([left, top], [across, down]) = (self.corner(), self.pixel());
        [(x - left) / across, (y - top) / down]
    }

    /// The spot at its north-west corner.
    pub fn corner(self) -> [f64; 2] {
        match self {
            Ground::Sky(w) => w.corner(),
            Ground::Map(f) => [f.area.min.x, f.area.min.y],
        }
    }

    /// The most a metre on the ground can be on its axes.
    pub fn per_metre(self) -> f64 {
        match self {
            // Straight under the satellite.
            Ground::Sky(_) => 1.0 / goes::HEIGHT_M,
            Ground::Map(f) => f.area.min.per_metre().max(f.area.max.per_metre()),
        }
    }

    /// How far on its axes the next pixel to the right is, and the next one down.
    pub fn pixel(self) -> [f64; 2] {
        match self {
            Ground::Sky(w) => [w.step(), -w.step()],
            Ground::Map(f) => [(f.area.max.x - f.area.min.x) / f.cols as f64, (f.area.max.y - f.area.min.y) / f.rows as f64],
        }
    }
}

/// What a sheet has of a picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layer {
    /// What the kind measures, at its finest.
    Main,
    /// Infrared, for the night or for colour.
    Tops,
    /// How green and how blue it is, against its red.
    Tint,
}

/// A code for each pixel, a row at a time. See [`super::Kind`].
#[derive(Clone, Debug, PartialEq)]
pub enum Codes {
    Bytes(Vec<u8>),
    Deep(Vec<u16>),
    Pairs(Vec<[u8; 2]>),
}

impl Codes {
    pub(super) fn get(&self, i: usize) -> u16 {
        match self {
            Codes::Bytes(codes) => codes[i] as u16,
            Codes::Deep(codes) => codes[i],
            Codes::Pairs(codes) => codes[i][0] as u16,
        }
    }

    /// The same at half the size, each pixel the mean of four, for a screen that can't show them all.
    fn halved(&self, cols: usize, rows: usize) -> Self {
        /// The mean of those that are measurements. With none, night wins over nothing.
        fn mean(four: [u16; 4]) -> u16 {
            let (sum, count) = four.iter().filter(|c| **c > DARK).fold((0, 0), |(sum, count), &c| (sum + c as u32, count + 1));
            let mean = (sum + count / 2).checked_div(count);
            mean.map_or_else(|| four.into_iter().max().unwrap_or(NO_DATA), |mean| mean as u16)
        }
        fn halve<T: Copy, U>(codes: &[T], cols: usize, rows: usize, one: impl Fn([T; 4]) -> U) -> Vec<U> {
            let (across, down) = ((cols / 2).max(1), (rows / 2).max(1));
            let at = |c: usize, r: usize| codes[r.min(rows - 1) * cols + c.min(cols - 1)];
            (0..across * down).map(|i| (i % across * 2, i / across * 2)).map(|(c, r)| one([at(c, r), at(c + 1, r), at(c, r + 1), at(c + 1, r + 1)])).collect()
        }
        match self {
            Codes::Bytes(codes) => Codes::Bytes(halve(codes, cols, rows, |four| mean(four.map(u16::from)) as u8)),
            Codes::Deep(codes) => Codes::Deep(halve(codes, cols, rows, mean)),
            Codes::Pairs(codes) => Codes::Pairs(halve(codes, cols, rows, |four| [0, 1].map(|i| mean(four.map(|c| c[i] as u16)) as u8))),
        }
    }
}

/// One satellite's part of a layer, or the whole of one from nowCOAST.
pub struct Sheet {
    pub layer: Layer,
    pub ground: Ground,
    pub codes: Codes,
    /// The same at a half and a quarter of the size.
    pub smaller: [Codes; 2],
}

impl Sheet {
    pub(super) fn new(layer: Layer, ground: Ground, codes: Codes) -> Self {
        let [cols, rows] = ground.size();
        let half = codes.halved(cols, rows);
        let quarter = half.halved((cols / 2).max(1), (rows / 2).max(1));
        Self { layer, ground, codes, smaller: [half, quarter] }
    }

    /// The code at a place, if there's data for it.
    pub(super) fn at(&self, p: Point) -> Option<u16> {
        self.at_spot(self.ground.spot(p)?)
    }

    /// The same for a spot on its ground's own axes.
    pub(super) fn at_spot(&self, spot: [f64; 2]) -> Option<u16> {
        let [x, y] = self.ground.cell(spot);
        let [cols, rows] = self.ground.size();
        let inside = (0.0..cols as f64).contains(&x) && (0.0..rows as f64).contains(&y);
        inside.then(|| self.codes.get(y as usize * cols + x as usize)).filter(|&code| code != NO_DATA)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// The satellites' own files.
    Files,
    NowCoast,
}

pub struct Picture {
    /// When it was taken, in Unix milliseconds.
    pub ms: i64,
    pub plan: Plan,
    pub origin: Origin,
    /// It has less detail than its plan. The rest is on its way.
    pub(super) rough: bool,
    /// Each layer from GOES-East, then GOES-West, if both see the view.
    pub sheets: Vec<Sheet>,
}

impl Picture {
    /// The way to the sun when it was taken, on axes from the Earth's centre towards 0 east, 90 east and
    /// the north pole.
    pub fn sun(&self) -> [f64; 3] {
        sunlight::sun(self.ms)
    }

    pub(super) fn layer(&self, layer: Layer, p: Point) -> u16 {
        self.sheets.iter().filter(|s| s.layer == layer).find_map(|s| s.at(p)).unwrap_or(NO_DATA)
    }

    /// The part of a layer that comes from one of the satellites, by where it is among them.
    pub(super) fn sheet(&self, layer: Layer, i: usize) -> Option<&Sheet> {
        self.sheets.iter().filter(|s| s.layer == layer).nth(i)
    }

    /// The code at a place, or [`NO_DATA`].
    pub fn at(&self, p: Point) -> u16 {
        self.layer(Layer::Main, p)
    }

    /// The shares of a view it has no data for, and where it was too dark for a visible one.
    pub(super) fn gaps(&self, view: Area) -> [f32; 2] {
        const ACROSS: usize = 16;
        let bare = |p: Point, code: u16| code == NO_DATA || code == DARK && self.plan.kind.has_night() && self.layer(Layer::Tops, p) == NO_DATA;
        let count = view.sample(ACROSS).fold([0, 0], |[none, dark], p| {
            let code = self.at(p);
            [none + bare(p, code) as usize, dark + (code == DARK && !bare(p, code)) as usize]
        });
        count.map(|c| c as f32 / (ACROSS * ACROSS) as f32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn half_the_size_keeps_the_mean_and_leaves_gaps_out_of_it() {
        let codes = Codes::Deep(vec![10, 20, NO_DATA, DARK, 30, 40, NO_DATA, NO_DATA, NO_DATA, 9, 7, 7, 9, 9, 7, 8]);
        assert_eq!(codes.halved(4, 4), Codes::Deep(vec![25, DARK, 9, 7]));
        assert_eq!(Codes::Bytes(vec![4]).halved(1, 1), Codes::Bytes(vec![4]));
        assert_eq!(Codes::Pairs(vec![[2, 10], [4, 20]]).halved(2, 1), Codes::Pairs(vec![[3, 15]]));
    }
}
