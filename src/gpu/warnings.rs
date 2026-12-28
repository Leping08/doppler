//! The warnings that stand out: a shape for each, and the path of the selected one's storm.

use super::*;
use crate::track::{Track, middle};

/// Every warning's shape, which is only made again for another list.
pub struct Shapes {
    of: Arc<Vec<Warning>>,
    vertices: Buffer,
    segments: Buffer,
    /// Each warning's fill vertices and outline segments.
    ranges: Vec<(Range<u32>, Range<u32>)>,
}

impl Shapes {
    /// Keeps what was made before for as long as it's of the same warnings.
    pub fn prepare(before: Option<Self>, device: &Device, warnings: &Arc<Vec<Warning>>) -> Self {
        before.filter(|shapes| Arc::ptr_eq(&shapes.of, warnings)).unwrap_or_else(|| Self::new(device, warnings))
    }

    fn new(device: &Device, warnings: &Arc<Vec<Warning>>) -> Self {
        let (mut vertices, mut segments, mut ranges) = (Vec::<[f32; 2]>::new(), Vec::<[f32; 4]>::new(), Vec::new());
        for warning in warnings.iter() {
            let (v, s) = (vertices.len() as u32, segments.len() as u32);
            // The others are drawn on their own, so nothing is drawn for them here.
            for ring in warning.rings.iter().filter(|_| !warning.kind.is_other()) {
                let points: Vec<[f32; 2]> = ring.iter().map(|p| p.local()).collect();
                let flat: Vec<f64> = ring.iter().flat_map(|p| [p.x - ORIGIN.x, p.y - ORIGIN.y]).collect();
                vertices.extend(earcutr::earcut(&flat, &[], 2).unwrap_or_default().into_iter().map(|i| points[i]));
                segments.extend(points.iter().zip(points.iter().cycle().skip(1)).map(|(a, b)| join(*a, *b)));
            }
            ranges.push((v..vertices.len() as u32, s..segments.len() as u32));
        }
        Self {
            of: warnings.clone(),
            vertices: buffer(device, cast_slice(&vertices), BufferUsages::VERTEX),
            segments: buffer(device, cast_slice(&segments), BufferUsages::VERTEX),
            ranges,
        }
    }

    /// Least urgent first, so a tornado warning is never under a thunderstorm's; the selected one on top. Over a forecast
    /// they're only outlines, since they say what's in effect now rather than then.
    pub fn draw(&self, pass: &mut RenderPass<'_>, pen: &Pen<'_>, scene: &Scene<'_>) {
        if self.ranges.iter().any(|(_, outline)| !outline.is_empty()) {
            drew("warnings");
        }
        let (selected, ahead) = (scene.selected, scene.ahead);
        let (rest, top): (Vec<_>, Vec<_>) = self.of.iter().zip(&self.ranges).rev().partition(|(w, _)| Some(w.key.as_str()) != selected);
        for (chosen, (warning, (fill, outline))) in rest.into_iter().map(|w| (false, w)).chain(top.into_iter().map(|w| (true, w))) {
            if outline.is_empty() {
                continue;
            }
            let [r, g, b] = unit(scene.theme.warning(warning.kind));
            if !ahead {
                pen.fill(pass, [r, g, b, if chosen { 0.16 } else { 0.05 }]);
                pass.set_vertex_buffer(0, self.vertices.slice(..));
                pass.draw(fill.clone(), 0..1);
            }
            pass.set_vertex_buffer(0, self.segments.slice(..));
            let (width, solid) = (if chosen { 3.0 } else { 1.8 }, if ahead && !chosen { 0.75 } else { 1.0 });
            pen.pick(pass, &Stroke { width: width + 2.4, color: [0.02, 0.03, 0.05, solid], round: true });
            pass.draw(0..4, outline.clone());
            pen.pick(pass, &Stroke { width, color: [r, g, b, solid], round: true });
            pass.draw(0..4, outline.clone());
        }
    }
}

/// The selected warning's storm: where it was seen, and a solid line to where it will be when the
/// warning ends, crossed every quarter of an hour. A line of storms is crossed by its own shape.
pub struct Path {
    /// Where a single storm was seen; a line's shape shows that by itself.
    seen: Option<[f32; 2]>,
    lines: Buffer,
    /// Segments in the crossings, then in the line as seen and the path.
    marks: u32,
    path: u32,
}

impl Path {
    /// `scale` is in points per Mercator unit.
    pub fn new(device: &Device, track: &Track, expires: jiff::Timestamp, scale: f64) -> Self {
        const TICK: f64 = 7.0;
        const HEAD: f64 = 10.0;
        let [dx, dy] = track.direction();
        // So many points ahead of `p`, and to the right of its way.
        let beside = |p: Point, ahead: f64, right: f64| Point { x: p.x + (dx * ahead - dy * right) / scale, y: p.y + (dy * ahead + dx * right) / scale };
        let join = |a: Point, b: Point| join(a.local(), b.local());
        let shape = |points: &[Point]| points.windows(2).map(|w| join(w[0], w[1])).collect::<Vec<_>>();
        let single = track.points.len() == 1;
        let mut lines: Vec<[f32; 4]> = Vec::new();
        for time in track.marks(expires, scale) {
            let points = track.at(time);
            lines.extend(if single { vec![join(beside(points[0], 0.0, -TICK), beside(points[0], 0.0, TICK))] } else { shape(&points) });
        }
        let marks = lines.len() as u32;
        lines.extend(shape(&track.points));
        let (from, to) = (middle(&track.points), middle(&track.at(expires)));
        if !track.is_still(expires) {
            lines.extend([join(from, to), join(beside(to, -HEAD, -TICK), to), join(beside(to, -HEAD, TICK), to)]);
        }
        Self { seen: single.then(|| from.local()), marks, path: lines.len() as u32 - marks, lines: buffer(device, cast_slice(&lines), BufferUsages::VERTEX) }
    }

    pub fn draw(&self, pass: &mut RenderPass<'_>, pen: &Pen<'_>, color: [f32; 3], halo: [f32; 3], sites: &Buffer) {
        pass.set_vertex_buffer(0, self.lines.slice(..));
        let (marks, path) = (0..self.marks, self.marks..self.marks + self.path);
        // Every halo goes under every line, so none cuts across another.
        for (range, width, color) in [(marks.clone(), 4.2, halo), (path.clone(), 6.0, halo), (marks, 1.8, color), (path, 3.0, color)] {
            pen.pick(pass, &Stroke { width, color: opaque(color), round: true });
            pass.draw(0..4, range);
        }
        if let Some(seen) = self.seen {
            pass.set_vertex_buffer(0, sites.slice(..));
            let anchor = SITES[0].at.local();
            for (width, color) in [(18.0, halo), (15.0, color), (9.0, halo)] {
                pen.dot(pass, seen, anchor, width, opaque(color));
            }
        }
    }
}
