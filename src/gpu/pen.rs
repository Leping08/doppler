//! What lines, dots and fills are drawn with.

use super::*;

/// How one kind of line is drawn. Widths are in points.
pub struct Stroke {
    pub width: f32,
    pub color: [f32; 4],
    pub round: bool,
}

pub fn line(width: f32, [r, g, b]: [f32; 3], alpha: f32) -> Stroke {
    Stroke { width, color: [r, g, b, alpha], round: false }
}

pub fn opaque([r, g, b]: [f32; 3]) -> [f32; 4] {
    [r, g, b, 1.0]
}

/// Sets up strokes for the line pipeline.
pub struct Pen<'a> {
    pub pipelines: &'a Pipelines,
    pub views: &'a Views,
    pub base: View,
    /// Pixels per point.
    pub density: f32,
}

impl Pen<'_> {
    pub fn pick(&self, pass: &mut RenderPass<'_>, stroke: &Stroke) {
        pass.set_pipeline(&self.pipelines.line);
        let view = View { a: [stroke.width * self.density, stroke.round as u32 as f32], b: stroke.color, ..self.base };
        self.views.tell(pass, &view);
    }

    /// Strokes some of a buffer's segments, if there are any.
    pub fn trace(&self, pass: &mut RenderPass<'_>, segments: &Buffer, range: &Range<u32>, stroke: &Stroke) {
        if range.is_empty() {
            return;
        }
        self.pick(pass, stroke);
        pass.set_vertex_buffer(0, segments.slice(..));
        pass.draw(0..4, range.clone());
    }

    /// Sets up a flame this wide and tall for each instance, whose ends are in one place.
    pub fn flame(&self, pass: &mut RenderPass<'_>, width: f32, color: [f32; 4]) {
        pass.set_pipeline(&self.pipelines.line);
        self.views.tell(pass, &View { a: [width * self.density, 2.0], b: color, ..self.base });
    }

    /// A dot at `at`, drawn by shifting the camera so that `anchor`, the first instance in the
    /// bound buffer, lands there.
    pub fn dot(&self, pass: &mut RenderPass<'_>, at: [f32; 2], anchor: [f32; 2], width: f32, color: [f32; 4]) {
        // What the shift comes to goes in the small part of the centre, which keeps it exact close up.
        let [x, y, z, w] = self.base.e;
        let small = [self.base.center[0] - at[0] + x, self.base.center[1] - at[1] + y, z, w];
        Pen { pipelines: self.pipelines, views: self.views, base: View { center: anchor, e: small, ..self.base }, density: self.density }
            .pick(pass, &Stroke { width, color, round: true });
        pass.draw(0..4, 0..1);
    }

    pub fn fill(&self, pass: &mut RenderPass<'_>, color: [f32; 4]) {
        pass.set_pipeline(&self.pipelines.fill);
        self.views.tell(pass, &View { b: color, ..self.base });
    }
}
