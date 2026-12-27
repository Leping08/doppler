//! Night and twilight over the land, and the line where the sun is rising or setting. The shader works
//! out how high the sun is at each pixel, so the line follows the clock with nothing to rebuild.

use super::*;
use crate::sun::Sun;

pub fn draw(pass: &mut RenderPass<'_>, pipeline: &RenderPipeline, views: &Views, sun: Sun, scene: &Scene<'_>, base: View) {
    let paint = scene.theme.paint();
    let (sin, cos) = sun.declination.sin_cos();
    let [red, green, blue] = paint.sunrise;
    let view = View {
        a: [scene.density, 0.0],
        b: [sin as f32, cos as f32, (ORIGIN.lon() - sun.lon).to_radians() as f32, ORIGIN.lat().to_radians().tan().asinh() as f32],
        c: paint.night,
        d: [red, green, blue, 1.0],
        e: opaque(paint.sunset),
        ink: paint.day,
        ..base
    };
    pass.set_pipeline(pipeline);
    drew("night");
    views.tell(pass, &view);
    pass.draw(0..4, 0..1);
}
