// The detailed ground: a tile's shapes and lines, photos, and the picture of roads drawn once and laid
// both under and over the radar.

struct View {
    // Where the tile's north-west corner is, in the target's pixels.
    origin: vec2<f32>,
    // Pixels to one of the tile's own steps.
    step: f32,
    // 1 when the target blends sRGB-encoded colours.
    encoded: f32,
    target_size: vec2<f32>,
    // A line's width in pixels, and 1 for round ends.
    line: vec2<f32>,
    color: vec4<f32>,
    // The part of the target to cover, as left, top, right and bottom.
    within: vec4<f32>,
    // The part of the photo that goes there.
    part: vec4<f32>,
    // How much of a photo's colour, light and opacity to keep.
    tone: vec4<f32>,
}
@group(0) @binding(0) var<uniform> view: View;

@group(1) @binding(0) var picture: texture_2d<f32>;
@group(1) @binding(1) var smoothly: sampler;

fn clip_space(px: vec2<f32>) -> vec4<f32> {
    let at = px / view.target_size * 2.0 - 1.0;
    return vec4<f32>(at.x, -at.y, 0.0, 1.0);
}

fn output(c: vec4<f32>) -> vec4<f32> {
    let low = c.rgb / 12.92;
    let high = pow((c.rgb + 0.055) / 1.055, vec3<f32>(2.4));
    return vec4<f32>(select(select(high, low, c.rgb <= vec3<f32>(0.04045)), c.rgb, view.encoded > 0.5), c.a);
}

fn place(p: vec2<i32>) -> vec2<f32> {
    return view.origin + vec2<f32>(p) * view.step;
}

@vertex
fn shape_vs(@location(0) p: vec2<i32>) -> @builtin(position) vec4<f32> {
    return clip_space(place(p));
}

@fragment
fn shape_fs() -> @location(0) vec4<f32> {
    return output(view.color);
}

struct Line {
    @builtin(position) position: vec4<f32>,
    @location(0) along: vec2<f32>,
    @location(1) @interpolate(flat) length: f32,
}

@vertex
fn line_vs(@builtin(vertex_index) i: u32, @location(0) s: vec4<i32>) -> Line {
    let a = place(s.xy);
    let b = place(s.zw);
    let length = distance(a, b);
    let dir = select(vec2<f32>(1.0, 0.0), (b - a) / max(length, 1e-6), length > 1e-6);
    let reach = view.line.x * 0.5 + 1.0;
    let ends = select(0.0, reach, view.line.y > 0.5);
    let corner = vec2<f32>(select(-ends, length + ends, (i & 1u) == 1u), select(-reach, reach, (i >> 1u) == 1u));
    return Line(clip_space(a + dir * corner.x + vec2<f32>(-dir.y, dir.x) * corner.y), corner, length);
}

@fragment
fn line_fs(in: Line) -> @location(0) vec4<f32> {
    let past = max(max(-in.along.x, in.along.x - in.length), 0.0);
    let away = length(vec2<f32>(past, in.along.y));
    let cover = clamp(view.line.x * 0.5 + 0.5 - away, 0.0, 1.0);
    return output(vec4<f32>(view.color.rgb, view.color.a * cover));
}

struct Corner {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

fn corner(i: u32) -> Corner {
    let at = vec2<f32>(f32(i & 1u), f32(i >> 1u));
    return Corner(clip_space(mix(view.within.xy, view.within.zw, at)), mix(view.part.xy, view.part.zw, at));
}

@vertex
fn flat_vs(@builtin(vertex_index) i: u32) -> Corner {
    return corner(i);
}

@fragment
fn flat_fs(in: Corner) -> @location(0) vec4<f32> {
    return output(view.color);
}

@vertex
fn photo_vs(@builtin(vertex_index) i: u32) -> Corner {
    return corner(i);
}

@fragment
fn photo_fs(in: Corner) -> @location(0) vec4<f32> {
    let c = textureSampleLevel(picture, smoothly, in.uv, 0.0);
    let grey = vec3<f32>(dot(c.rgb, vec3<f32>(0.299, 0.587, 0.114)));
    return output(vec4<f32>(mix(grey, c.rgb, view.tone.x) * view.tone.y, c.a * view.tone.z));
}

@vertex
fn roads_vs(@builtin(vertex_index) i: u32) -> Corner {
    return corner(i);
}

// The picture of roads was drawn at this very size, and is already multiplied by its opacity.
@fragment
fn roads_fs(in: Corner) -> @location(0) vec4<f32> {
    let c = textureLoad(picture, vec2<i32>(in.position.xy - view.within.xy), 0);
    if c.a < 0.004 { discard; }
    return output(vec4<f32>(c.rgb / c.a, c.a * view.tone.z));
}
