//! Hurricanes: the cone their centre may stay in, the track through it, where they have been, and the coasts under a
//! watch or warning. `ui::hurricanes` puts the marks on the track.
//!
//! It's all made once for each advisory, so panning and zooming only draw it again.

use super::*;
use crate::hurricanes::{Coast, Hurricane, Strength};

pub struct Hurricanes {
    of: Arc<Vec<Hurricane>>,
    vertices: Buffer,
    segments: Buffer,
    storms: Vec<Drawn>,
}

/// Where each part of a storm is in the buffers.
struct Drawn {
    inside: Range<u32>,
    edge: Range<u32>,
    past: Range<u32>,
    ahead: Range<u32>,
    coasts: Vec<(Coast, Range<u32>)>,
    /// Where it was, together for each strength.
    was: Vec<(Strength, Range<u32>)>,
}

impl Hurricanes {
    pub fn new(device: &Device, storms: &Arc<Vec<Hurricane>>) -> Self {
        let (mut vertices, mut segments) = (Vec::<[f32; 2]>::new(), Vec::<[f32; 4]>::new());
        let mut add = |lines: &mut dyn Iterator<Item = [Point; 2]>| {
            let from = segments.len() as u32;
            segments.extend(lines.map(|[a, b]| [a.local()[0], a.local()[1], b.local()[0], b.local()[1]]));
            from..segments.len() as u32
        };
        let along = |points: &[Point]| points.windows(2).map(|w| [w[0], w[1]]).collect::<Vec<_>>();
        let drawn = |storm: &Hurricane| {
            let from = vertices.len() as u32;
            let (cone, coasts) = storm.forecast.as_ref().map_or((&[][..], &[][..]), |f| (&f.cone, &f.coasts));
            vertices.extend(storm.forecast.iter().flat_map(|f| &f.inside).filter_map(|&i| cone.get(i as usize)).map(|p| p.local()));
            let mut trail: Vec<_> = storm.trail().collect();
            let past: Vec<Point> = trail.iter().map(|w| w.at).chain([storm.at]).collect();
            let ahead: Vec<Point> = std::iter::once(storm.at).chain(storm.ahead().iter().map(|p| p.at)).collect();
            trail.sort_by_key(|w| Strength::of(w.wind));
            Drawn {
                inside: from..vertices.len() as u32,
                edge: add(&mut cone.iter().zip(cone.iter().cycle().skip(1)).map(|(a, b)| [*a, *b])),
                past: add(&mut along(&past).into_iter()),
                ahead: add(&mut along(&ahead).into_iter()),
                // A single island is one point.
                coasts: coasts
                    .iter()
                    .map(|(coast, line)| (*coast, add(&mut if line.len() == 1 { vec![[line[0]; 2]] } else { along(line) }.into_iter())))
                    .collect(),
                was: trail
                    .chunk_by(|a, b| Strength::of(a.wind) == Strength::of(b.wind))
                    .map(|some| (Strength::of(some[0].wind), add(&mut some.iter().map(|w| [w.at; 2]))))
                    .collect(),
            }
        };
        let storms_drawn = storms.iter().map(drawn).collect();
        Self {
            of: storms.clone(),
            vertices: buffer(device, cast_slice(&vertices), BufferUsages::VERTEX),
            segments: buffer(device, cast_slice(&segments), BufferUsages::VERTEX),
            storms: storms_drawn,
        }
    }

    pub fn is_of(&self, storms: &Arc<Vec<Hurricane>>) -> bool {
        Arc::ptr_eq(&self.of, storms)
    }

    /// Tints the cones. It goes under every echo, so that none changes colour.
    pub fn draw_cones(&self, pass: &mut RenderPass<'_>, pen: &Pen<'_>, [r, g, b]: [f32; 3]) {
        pen.fill(pass, [r, g, b, 0.1]);
        pass.set_vertex_buffer(0, self.vertices.slice(..));
        for storm in &self.storms {
            pass.draw(storm.inside.clone(), 0..1);
        }
    }

    pub fn draw(&self, pass: &mut RenderPass<'_>, pen: &Pen<'_>, paint: &crate::theme::Paint, selected: Option<&str>) {
        drew("hurricanes");
        let (ink, halo) = (paint.ink, paint.halo);
        let mut stroke = |range: &Range<u32>, width: f32, [r, g, b]: [f32; 3], alpha: f32| {
            if !range.is_empty() {
                pen.pick(pass, &Stroke { width, color: [r, g, b, alpha], round: true });
                pass.set_vertex_buffer(0, self.segments.slice(..));
                pass.draw(0..4, range.clone());
            }
        };
        let full = |color: [u8; 3]| color.map(|c| c as f32 / 255.0);
        for (coast, line) in self.storms.iter().flat_map(|s| &s.coasts) {
            // A watch is wider, so that it shows either side of a warning on the same coast.
            let width = if coast.is_watch() { 8.0 } else { 4.0 };
            stroke(line, width + 1.6, halo, 0.9);
            stroke(line, width, full(coast.color()), 1.0);
        }
        for (storm, drawn) in self.of.iter().zip(&self.storms) {
            let more = if Some(storm.id.as_str()) == selected { 0.8 } else { 0.0 };
            stroke(&drawn.edge, 3.0 + more, halo, 0.5);
            stroke(&drawn.edge, 1.2 + more, ink, 0.75);
            stroke(&drawn.past, 3.2 + more, halo, 0.5);
            stroke(&drawn.past, 1.3 + more, ink, 0.5);
            for (_, spots) in &drawn.was {
                stroke(spots, 6.0, halo, 0.8);
            }
            for (strength, spots) in &drawn.was {
                stroke(spots, 4.0, full(strength.color()), 1.0);
            }
            stroke(&drawn.ahead, 4.6 + more, halo, 0.85);
            stroke(&drawn.ahead, 2.2 + more, ink, 1.0);
        }
    }
}
