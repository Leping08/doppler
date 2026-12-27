//! The warnings that aren't of tornadoes, severe thunderstorms or flash floods, drawn calmly: thin outlines, and a tint
//! under every echo where one is in force now. Where one is still to come has only the outline.
//!
//! The ground was worked out as the list was read, so this only hands it to the graphics card, once for each list.

use super::*;
use crate::alerts::Drawn;
use crate::areas::Area;

pub struct Others {
    of: Arc<Vec<Drawn>>,
    grounds: Vec<Ground>,
    /// The one whose details are open.
    chosen: Option<(Arc<Area>, Ground)>,
}

struct Ground {
    fill: Buffer,
    corners: u32,
    outline: Buffer,
    edges: u32,
}

impl Ground {
    fn new(device: &Device, area: &Area) -> Self {
        Self {
            fill: buffer(device, cast_slice(&area.fill), BufferUsages::VERTEX),
            corners: area.fill.len() as u32,
            outline: buffer(device, cast_slice(&area.edges), BufferUsages::VERTEX),
            edges: area.edges.len() as u32,
        }
    }

    fn tint(&self, pass: &mut RenderPass<'_>, pen: &Pen<'_>, [r, g, b]: [f32; 3], alpha: f32) {
        pen.fill(pass, [r, g, b, alpha]);
        pass.set_vertex_buffer(0, self.fill.slice(..));
        pass.draw(0..self.corners, 0..1);
    }

    fn trace(&self, pass: &mut RenderPass<'_>, pen: &Pen<'_>, stroke: &Stroke) {
        pen.pick(pass, stroke);
        pass.set_vertex_buffer(0, self.outline.slice(..));
        pass.draw(0..4, 0..self.edges);
    }
}

impl Others {
    /// Keeps what was made before for as long as it's of the same warnings.
    pub fn prepare(before: Option<Self>, device: &Device, of: &Arc<Vec<Drawn>>, chosen: Option<&Arc<Area>>) -> Option<Self> {
        let (grounds, last) = before.map_or((None, None), |b| (Arc::ptr_eq(&b.of, of).then_some(b.grounds), b.chosen));
        Some(Self {
            of: of.clone(),
            grounds: grounds.unwrap_or_else(|| of.iter().map(|d| Ground::new(device, &d.area)).collect()),
            chosen: chosen.map(|area| last.filter(|l| Arc::ptr_eq(&l.0, area)).unwrap_or_else(|| (area.clone(), Ground::new(device, area)))),
        })
    }

    /// Those on the map, the most pressing last so that it's on top.
    fn shown<'a>(&'a self, scene: &'a Scene<'_>) -> impl Iterator<Item = (&'a Drawn, &'a Ground)> {
        self.of.iter().zip(&self.grounds).zip(scene.others).rev().filter(|(_, on)| **on).map(|(drawn, _)| drawn)
    }

    /// It goes under every echo, so that none changes colour.
    pub fn draw_ground(&self, pass: &mut RenderPass<'_>, pen: &Pen<'_>, scene: &Scene<'_>) {
        for (drawn, ground) in self.shown(scene).filter(|(drawn, _)| !drawn.ahead) {
            ground.tint(pass, pen, color(scene, drawn.kind), 0.08);
        }
        if let Some(((_, ground), kind)) = self.chosen.as_ref().zip(scene.other) {
            ground.tint(pass, pen, color(scene, kind), 0.12);
        }
    }

    pub fn draw_edges(&self, pass: &mut RenderPass<'_>, pen: &Pen<'_>, scene: &Scene<'_>, halo: [f32; 3]) {
        for (drawn, ground) in self.shown(scene) {
            let strength = if drawn.ahead || scene.ahead { 0.6 } else { 0.95 };
            ground.trace(pass, pen, &line(2.8, halo, 0.5 * strength));
            ground.trace(pass, pen, &line(1.2, color(scene, drawn.kind), strength));
        }
        if let Some(((_, ground), kind)) = self.chosen.as_ref().zip(scene.other) {
            ground.trace(pass, pen, &Stroke { width: 4.4, color: opaque(halo), round: true });
            ground.trace(pass, pen, &Stroke { width: 2.4, color: opaque(color(scene, kind)), round: true });
        }
    }
}

fn color(scene: &Scene<'_>, kind: Kind) -> [f32; 3] {
    scene.theme.warning(kind).map(|c| c as f32 / 255.0)
}
