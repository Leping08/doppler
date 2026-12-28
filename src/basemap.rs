//! The map that's built in: land, coasts, borders and main roads, as `tools/build_basemap.py` lays them out. It needs no network.
//!
//! Points are offsets from [`crate::geo::ORIGIN`].

use bytemuck::{Pod, Zeroable};

static FILE: &[u8] = include_bytes!("../assets/basemap.bin");

/// The kinds of line, in file order.
#[derive(Clone, Copy, PartialEq)]
pub enum Layer {
    Coast,
    County,
    State,
    Road,
}

/// A run of one layer's segments that lie in one grid cell.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct Cell {
    pub min: [f32; 2],
    pub max: [f32; 2],
    pub layer: u32,
    pub start: u32,
    pub count: u32,
}

/// The file's parts, as they're handed to a graphics card.
pub struct Parts {
    /// The land's corners, and three of them to a triangle.
    pub vertices: &'static [u8],
    pub indices: &'static [u8],
    pub index_count: usize,
    pub cells: Vec<Cell>,
    /// The two ends of each.
    pub segments: &'static [u8],
}

pub fn parts() -> Parts {
    let (header, rest) = FILE.split_at(16);
    let count = |i: usize| u32::from_le_bytes(header[i * 4..][..4].try_into().expect("four bytes")) as usize;
    let (vertices, rest) = rest.split_at(count(0) * size_of::<[f32; 2]>());
    let (indices, rest) = rest.split_at(count(1) * size_of::<u32>());
    let (cells, segments) = rest.split_at(count(2) * size_of::<Cell>());
    Parts { vertices, indices, index_count: count(1), cells: bytemuck::pod_collect_to_vec(cells), segments }
}

/// Whether two boxes, each its least corner and its greatest, share any ground.
fn meet(a: [[f32; 2]; 2], b: [[f32; 2]; 2]) -> bool {
    (0..2).all(|i| a[1][i] >= b[0][i] && a[0][i] <= b[1][i])
}

impl Parts {
    fn corner(&self, at: usize) -> [f32; 2] {
        let index: u32 = bytemuck::pod_read_unaligned(&self.indices[at * 4..][..4]);
        bytemuck::pod_read_unaligned(&self.vertices[index as usize * 8..][..8])
    }

    /// The triangles of land that reach into a box.
    pub fn land(&self, within: [[f32; 2]; 2]) -> impl Iterator<Item = [[f32; 2]; 3]> {
        let all = (0..self.index_count / 3).map(|i| [0, 1, 2].map(|corner| self.corner(i * 3 + corner)));
        all.filter(move |t| {
            let reach = |pick: fn(f32, f32) -> f32| [0, 1].map(|i| pick(pick(t[0][i], t[1][i]), t[2][i]));
            meet([reach(f32::min), reach(f32::max)], within)
        })
    }

    /// One layer's lines that reach into a box, each as its two ends.
    pub fn lines(&self, layer: Layer, within: [[f32; 2]; 2]) -> impl Iterator<Item = [[f32; 2]; 2]> {
        let cells = self.cells.iter().filter(move |cell| cell.layer == layer as u32 && meet([cell.min, cell.max], within));
        let all = cells.flat_map(|cell| {
            (cell.start..cell.start + cell.count).map(|i| bytemuck::pod_read_unaligned::<[[f32; 2]; 2]>(&self.segments[i as usize * 16..][..16]))
        });
        all.filter(move |[a, b]| meet([[0, 1].map(|i| a[i].min(b[i])), [0, 1].map(|i| a[i].max(b[i]))], within))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geo::Point;

    /// A box this many degrees out from a place.
    fn around(lat: f64, lon: f64, degrees: f64) -> [[f32; 2]; 2] {
        [Point::from_lat_lon(lat + degrees, lon - degrees).local(), Point::from_lat_lon(lat - degrees, lon + degrees).local()]
    }

    #[test]
    fn there_is_land_inland_and_none_out_at_sea() {
        let parts = parts();
        assert!(parts.land(around(40.76, -111.89, 0.5)).next().is_some());
        assert!(parts.land(around(35.0, -60.0, 0.5)).next().is_none());
    }

    #[test]
    fn only_lines_near_the_place_asked_about_are_given() {
        let parts = parts();
        let near = around(40.76, -111.89, 0.8);
        let count = |layer| parts.lines(layer, near).count();
        assert!(count(Layer::Road) > 0 && count(Layer::County) > 0 && count(Layer::Coast) < 2_000, "{} {}", count(Layer::Road), count(Layer::County));
        assert!(parts.lines(Layer::Road, near).all(|[a, b]| a[0].min(b[0]) <= near[1][0] && a[0].max(b[0]) >= near[0][0]));
    }
}
