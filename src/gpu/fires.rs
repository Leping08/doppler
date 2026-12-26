//! Wildfires: the ground each has burned, under the radar, and its outline and mark over it.

use super::*;
use crate::fires::{Burned, Fire};
use crate::theme::Paint;

/// How wide a mark is, in points, by its fire's size in acres, largest first.
const WIDTHS: [(f64, f32); 3] = [(10_000.0, 21.0), (1000.0, 17.0), (0.0, 14.0)];

pub struct Fires {
    list: Arc<Vec<Fire>>,
    burned: Arc<Vec<Burned>>,
    /// One for each fire, in the list's order.
    marks: Buffer,
    vertices: Buffer,
    segments: Buffer,
    areas: Vec<Area>,
}

/// Where one burned area is, and its part of the buffers.
struct Area {
    corners: [[f32; 2]; 2],
    fill: Range<u32>,
    edges: Range<u32>,
}

impl Fires {
    fn new(device: &Device, list: &Arc<Vec<Fire>>, burned: &Arc<Vec<Burned>>) -> Self {
        let marks: Vec<[f32; 4]> = list.iter().map(|fire| fire.at.local()).map(|[x, y]| [x, y, x, y]).collect();
        let (mut vertices, mut segments, mut areas) = (Vec::<[f32; 2]>::new(), Vec::<[f32; 4]>::new(), Vec::new());
        for area in burned.iter() {
            let (v, s) = (vertices.len() as u32, segments.len() as u32);
            vertices.extend(&area.fill);
            segments.extend(&area.edges);
            let (fill, edges) = (v..vertices.len() as u32, s..segments.len() as u32);
            areas.push(Area { corners: area.bounds.map(Point::local), fill, edges });
        }
        Self {
            list: list.clone(),
            burned: burned.clone(),
            marks: buffer(device, cast_slice(&marks), BufferUsages::VERTEX),
            vertices: buffer(device, cast_slice(&vertices), BufferUsages::VERTEX),
            segments: buffer(device, cast_slice(&segments), BufferUsages::VERTEX),
            areas,
        }
    }

    /// The buffers for what's on show. They're only made again when that changes.
    pub fn prepare(held: Option<Self>, device: &Device, fires: Option<&crate::fires::Fires>) -> Option<Self> {
        let fires = fires?;
        let same = |held: &Self| Arc::ptr_eq(&held.list, &fires.list) && Arc::ptr_eq(&held.burned, &fires.burned);
        Some(held.filter(same).unwrap_or_else(|| Self::new(device, &fires.list, &fires.burned)))
    }

    /// The burned areas in view that are more than a speck.
    fn in_view(&self, base: View) -> impl Iterator<Item = &Area> {
        const LEAST_PX: f32 = 5.0;
        let half = [base.slot[2] / base.scale / 2.0, base.slot[3] / base.scale / 2.0];
        self.areas.iter().filter(move |area| {
            let [least, most] = area.corners;
            let sees = |i: usize| most[i] >= base.center[i] - half[i] && least[i] <= base.center[i] + half[i];
            sees(0) && sees(1) && (0..2).any(|i| (most[i] - least[i]) * base.scale > LEAST_PX)
        })
    }

    /// Under every echo and forecast, so that none changes colour.
    pub fn draw_ground(&self, pass: &mut RenderPass<'_>, pen: &Pen<'_>, paint: &Paint) {
        let [r, g, b] = paint.fire;
        pen.fill(pass, [r, g, b, 0.3]);
        pass.set_vertex_buffer(0, self.vertices.slice(..));
        for area in self.in_view(pen.base) {
            pass.draw(area.fill.clone(), 0..1);
        }
    }

    /// Over the radar, which would hide something this small, but thin. The marks shown are the first `count`.
    pub fn draw_marks(&self, pass: &mut RenderPass<'_>, pen: &Pen<'_>, paint: &Paint, count: usize, selected: Option<&str>) {
        pass.set_vertex_buffer(0, self.segments.slice(..));
        for (width, [r, g, b], alpha) in [(3.0, paint.halo, 0.55), (1.2, paint.fire, 0.95)] {
            pen.pick(pass, &line(width, [r, g, b], alpha));
            for area in self.in_view(pen.base) {
                pass.draw(0..4, area.edges.clone());
            }
        }
        pass.set_vertex_buffer(0, self.marks.slice(..));
        let mut flames = |width: f32, core: [f32; 3], range: Range<u32>| {
            for (width, color) in [(width + 4.5, paint.halo), (width, paint.fire), (width * 0.45, core)] {
                pen.flame(pass, width, opaque(color));
                pass.draw(0..4, range.clone());
            }
        };
        // Those of at least so many acres, which come first in the list.
        let larger = |acres: f64| self.list[..count].partition_point(|fire| fire.size.acres().unwrap_or(0.0) >= acres) as u32;
        // The largest last, so that they're on top.
        for (i, (least, width)) in WIDTHS.into_iter().enumerate().rev() {
            flames(width, paint.fire_core, i.checked_sub(1).map_or(0, |i| larger(WIDTHS[i].0))..larger(least));
        }
        if let Some(i) = selected.and_then(|id| self.list.iter().position(|fire| fire.id == id)) {
            flames(24.0, [1.0, 1.0, 1.0], i as u32..i as u32 + 1);
        }
    }
}
