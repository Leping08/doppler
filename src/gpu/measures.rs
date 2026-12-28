//! What the tools that measure draw on the map: a ruler, and the rotation meter's couplet.

use super::*;
use crate::geo::{EARTH_M, destination, distance_bearing};
use crate::rotation::REACH_M;

/// The measurement: a dashed line between its points, and everywhere as far from the first.
pub struct Ruler {
    ends: [[f32; 2]; 2],
    disc: Buffer,
    lines: Buffer,
    /// Segments in the circle, then in the line.
    circle: u32,
    dashes: u32,
}

impl Ruler {
    /// `scale` is in points per Mercator unit.
    pub fn new(device: &Device, from: Point, to: Point, scale: f64) -> Self {
        const STEPS: usize = 720;
        const PERIOD: f64 = 9.0;
        const DASH: f64 = 0.55;
        const MOST_DASHES: f64 = 2000.0;
        let (metres, bearing) = distance_bearing(from, to);
        let center = from.local();
        // One that comes near the pole would stretch without end on this projection.
        let fits = metres / EARTH_M < 0.8 * (90.0 - from.lat().abs()).to_radians();
        let turns = (0..=STEPS).filter(|_| fits && metres > 0.0).map(|i| bearing + i as f64 * 360.0 / STEPS as f64);
        let rim: Vec<[f32; 2]> = turns.map(|turn| destination(from, metres, turn).local()).collect();
        let disc: Vec<[[f32; 2]; 3]> = rim.windows(2).map(|w| [center, w[0], w[1]]).collect();
        let mut lines: Vec<[f32; 4]> = rim.windows(2).map(|w| join(w[0], w[1])).collect();
        let circle = lines.len() as u32;
        let dashes = ((to.x - from.x).hypot(to.y - from.y) * scale / PERIOD).clamp(1.0, MOST_DASHES);
        let along = |dash: f64| destination(from, metres * (dash / dashes).min(1.0), bearing).local();
        lines.extend((0..dashes.ceil() as usize).map(|i| join(along(i as f64), along(i as f64 + DASH))));
        Self {
            ends: [center, to.local()],
            disc: buffer(device, cast_slice(&disc), BufferUsages::VERTEX),
            dashes: lines.len() as u32 - circle,
            lines: buffer(device, cast_slice(&lines), BufferUsages::VERTEX),
            circle,
        }
    }

    pub fn draw(&self, pass: &mut RenderPass<'_>, pen: &Pen<'_>, color: [f32; 3], halo: [f32; 3], sites: &Buffer) {
        let [r, g, b] = color;
        pen.fill(pass, [r, g, b, 0.08]);
        pass.set_vertex_buffer(0, self.disc.slice(..));
        pass.draw(0..self.circle * 3, 0..1);
        pass.set_vertex_buffer(0, self.lines.slice(..));
        for range in [0..self.circle, self.circle..self.circle + self.dashes] {
            for (width, color) in [(4.0, halo), (1.8, color)] {
                pen.pick(pass, &Stroke { width, color: opaque(color), round: true });
                pass.draw(0..4, range.clone());
            }
        }
        pass.set_vertex_buffer(0, sites.slice(..));
        let anchor = SITES[0].at.local();
        for end in self.ends {
            pen.dot(pass, end, anchor, 15.0, opaque(halo));
            pen.dot(pass, end, anchor, 11.0, opaque(color));
        }
    }
}

/// What the rotation meter found: a solid line between two ringed gates, in a circle around the
/// ground it looked at.
pub struct Couplet {
    /// Inbound, then outbound.
    peaks: Option<[[f32; 2]; 2]>,
    /// The circle's segments, then the line's.
    lines: Buffer,
    circle: u32,
}

impl Couplet {
    pub fn new(device: &Device, at: Point, peaks: Option<[Point; 2]>) -> Self {
        const STEPS: u32 = 96;
        let rim = |i: u32| destination(at, REACH_M, i as f64 * 360.0 / STEPS as f64).local();
        let peaks = peaks.map(|p| p.map(Point::local));
        let ends = (0..STEPS).map(|i| [rim(i), rim(i + 1)]).chain(peaks);
        let lines: Vec<[f32; 4]> = ends.map(|[a, b]| join(a, b)).collect();
        Self { peaks, lines: buffer(device, cast_slice(&lines), BufferUsages::VERTEX), circle: STEPS }
    }

    pub fn draw(&self, pass: &mut RenderPass<'_>, pen: &Pen<'_>, color: [f32; 3], halo: [f32; 3], sites: &Buffer) {
        pass.set_vertex_buffer(0, self.lines.slice(..));
        for (width, color) in [(3.0, halo), (1.2, color)] {
            pen.pick(pass, &line(width, color, 0.75));
            pass.draw(0..4, 0..self.circle);
        }
        let Some(peaks) = self.peaks else { return };
        for (width, color) in [(5.5, halo), (2.6, color)] {
            pen.pick(pass, &Stroke { width, color: opaque(color), round: true });
            pass.draw(0..4, self.circle..self.circle + 1);
        }
        pass.set_vertex_buffer(0, sites.slice(..));
        let anchor = SITES[0].at.local();
        // Each centre has the colour the scale gives its direction.
        for (peak, knots) in peaks.into_iter().zip([-50.0, 50.0]) {
            let [r, g, b, _] = unit(Product::Velocity.color(knots));
            for (width, color) in [(13.0, halo), (10.5, color), (6.5, halo), (4.5, [r, g, b])] {
                pen.dot(pass, peak, anchor, width, opaque(color));
            }
        }
    }
}
