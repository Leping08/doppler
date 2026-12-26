//! Storm cells: a mark for each, where it has been, the radar's guess at where it's going, and a ring
//! wherever it found rotation, which can be miles from the mark.
//!
//! Drawn more quietly than a warning's path: a forecast is a straight line from past movement.

use super::*;
use crate::cells::Cell;

pub struct Tracks {
    lines: Buffer,
    /// The selected cell's come last, so that they lie on top.
    marks: Vec<Mark>,
}

struct Mark {
    at: [f32; 2],
    selected: bool,
    past: Range<u32>,
    ahead: Range<u32>,
    rings: Range<u32>,
}

impl Tracks {
    /// `scale` is in points per Mercator unit.
    pub fn new(device: &Device, cells: &[Cell], selected: Option<&str>, scale: f64) -> Option<Self> {
        const RING: f64 = 11.0;
        const OUTER: f64 = 15.0;
        const STEPS: u32 = 40;
        let mut lines: Vec<[f32; 4]> = Vec::new();
        let mut add = |new: Vec<[Point; 2]>| {
            let from = lines.len() as u32;
            lines.extend(new.iter().map(|[a, b]| [a.local()[0], a.local()[1], b.local()[0], b.local()[1]]));
            from..lines.len() as u32
        };
        let ring = |at: Point, radius: f64| {
            let rim = move |i: u32| {
                let (sin, cos) = (i as f64 * std::f64::consts::TAU / STEPS as f64).sin_cos();
                Point { x: at.x + sin * radius / scale, y: at.y + cos * radius / scale }
            };
            (0..STEPS).map(move |i| [rim(i), rim(i + 1)])
        };
        let mut marks: Vec<Mark> = cells
            .iter()
            .map(|cell| {
                let rings = cell.rotations.iter().flat_map(|r| {
                    // A second ring for a tornado signature.
                    let radii: &[f64] = if r.tornado { &[RING, OUTER] } else { &[RING] };
                    let outer = radii[radii.len() - 1];
                    // A line says whose it is.
                    let (dx, dy) = (cell.at.x - r.at.x, cell.at.y - r.at.y);
                    let apart = dx.hypot(dy) * scale;
                    let rim = Point { x: r.at.x + dx / apart * outer, y: r.at.y + dy / apart * outer };
                    radii.iter().flat_map(|&radius| ring(r.at, radius)).chain((apart > outer).then_some([rim, cell.at]))
                });
                Mark {
                    at: cell.at.local(),
                    selected: Some(cell.id.as_str()) == selected,
                    past: add(legs(cell.at, &cell.past).collect()),
                    ahead: add(legs(cell.at, &cell.ahead).flat_map(|leg| dashes(leg, scale)).collect()),
                    rings: add(rings.collect()),
                }
            })
            .collect();
        marks.sort_by_key(|m| m.selected);
        (!marks.is_empty()).then(|| Self { lines: buffer(device, cast_slice(&lines), BufferUsages::VERTEX), marks })
    }

    pub fn draw(&self, pass: &mut RenderPass<'_>, pen: &Pen<'_>, paint: &crate::theme::Paint, sites: &Buffer) {
        let (ink, halo) = (paint.ink, paint.halo);
        let mut stroke = |range: &Range<u32>, width: f32, [r, g, b]: [f32; 3], alpha: f32| {
            if !range.is_empty() {
                pen.pick(pass, &Stroke { width, color: [r, g, b, alpha], round: true });
                pass.set_vertex_buffer(0, self.lines.slice(..));
                pass.draw(0..4, range.clone());
            }
        };
        for m in &self.marks {
            let (width, strength) = if m.selected { (2.2, 1.0) } else { (1.4, 0.7) };
            stroke(&m.past, width + 2.0, halo, 0.5 * strength);
            stroke(&m.ahead, width + 2.4, halo, 0.8 * strength);
            stroke(&m.past, width, ink, 0.6 * strength);
            stroke(&m.ahead, width, ink, strength);
        }
        for m in &self.marks {
            stroke(&m.rings, 5.0, halo, 1.0);
            stroke(&m.rings, 2.4, paint.rotation, 1.0);
        }
        pass.set_vertex_buffer(0, sites.slice(..));
        let anchor = SITES[0].at.local();
        for m in &self.marks {
            // Open, so as not to be taken for a radar.
            let core = if m.selected { paint.measure } else { halo };
            let grow = if m.selected { 2.5 } else { 0.0 };
            for (width, color) in [(12.0, halo), (9.5, ink), (5.0, core)] {
                pen.dot(pass, m.at, anchor, width + grow, opaque(color));
            }
        }
    }
}

fn legs(from: Point, points: &[Point]) -> impl Iterator<Item = [Point; 2]> {
    std::iter::once(from).chain(points.iter().copied()).zip(points.iter().copied()).map(|(a, b)| [a, b])
}

/// A quarter of an hour of a forecast: dashes, and a tick across its end if there's room for one.
fn dashes([from, to]: [Point; 2], scale: f64) -> Vec<[Point; 2]> {
    const PERIOD: f64 = 8.0;
    const DASH: f64 = 0.5;
    const TICK: f64 = 4.0;
    const ROOM: f64 = 12.0;
    const MOST: f64 = 200.0;
    let (dx, dy) = (to.x - from.x, to.y - from.y);
    let length = dx.hypot(dy) * scale;
    let count = (length / PERIOD).round().clamp(1.0, MOST);
    let along = |t: f64| Point { x: from.x + dx * t, y: from.y + dy * t };
    let mut lines: Vec<[Point; 2]> = (0..count as usize).map(|i| [along(i as f64 / count), along((i as f64 + DASH) / count)]).collect();
    if length > ROOM {
        let (x, y) = (-dy / length * TICK, dx / length * TICK);
        lines.push([Point { x: to.x - x, y: to.y - y }, Point { x: to.x + x, y: to.y + y }]);
    }
    lines
}
