// A weather model's field. Each pixel is placed on the earth and then in the model's own grid, as `grid.rs` does it.

struct View {
    // The camera's centre, from the vertices' origin, in Mercator units.
    center: vec2<f32>,
    // Pixels per Mercator unit.
    scale: f32,
    // 1 when the target blends sRGB-encoded colours.
    encoded: f32,
    slot: vec4<f32>,
    target_size: vec2<f32>,
    flags: u32,
    // Pixels per point.
    density: f32,
    // Latitude and longitude: the first cell's, then the steps between cells, in degrees. Lambert: columns and rows from
    // the pole to the equator, then the pole's column and row.
    grid: vec4<f32>,
    // Lambert's cone and the longitude that runs straight up. Then the vertices' origin, as longitude in degrees and as
    // Mercator latitude in radians.
    more: vec4<f32>,
    // How far apart the stripes over missing data are, and how far along them the slot's centre is.
    stripes: vec2<f32>,
    // Isobars from the bottom of the scale to the top, and how many there are below it.
    isobars: vec2<f32>,
    // How far apart arrows are, and how far along them the slot's centre is.
    arrows: vec4<f32>,
    ink: vec4<f32>,
}
var<immediate> view: View;

// 0 for no data, else 1 and up along the field's scale, with what falls in the top two bits.
@group(0) @binding(0) var codes: texture_2d<u32>;
// Colours along the scale: a row for no kind, then one for each.
@group(0) @binding(1) var colors: texture_2d<f32>;
// Where the wind blows from, in 256ths of a turn.
@group(0) @binding(2) var bearings: texture_2d<u32>;

const TAU = 6.283185307;
const LAMBERT = 1u;
const WRAPS = 2u;
const SMOOTH = 4u;
const MANY = 8u;
const ARROWS = 16u;
const ISOBARS = 32u;
const VALUE = 16383u;

fn has(flag: u32) -> bool {
    return (view.flags & flag) != 0u;
}

@vertex
fn forecast_vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let at = (view.slot.xy + view.slot.zw * vec2<f32>(f32(i & 1u), f32(i >> 1u))) / view.target_size * 2.0 - 1.0;
    return vec4<f32>(at.x, -at.y, 0.0, 1.0);
}

fn output(c: vec4<f32>) -> vec4<f32> {
    let low = c.rgb / 12.92;
    let high = pow((c.rgb + 0.055) / 1.055, vec3<f32>(2.4));
    return vec4<f32>(select(select(high, low, c.rgb <= vec3<f32>(0.04045)), c.rgb, view.encoded > 0.5), c.a);
}

// `c` over `under`, both premultiplied.
fn over(c: vec4<f32>, under: vec4<f32>) -> vec4<f32> {
    return c + under * (1.0 - c.a);
}

// The column and row at a pixel counted from the slot's centre, where whole numbers are cells' centres. Off the grid, a
// column below -1.
fn cell_at(px: vec2<f32>) -> vec2<f32> {
    const OUTSIDE = vec2<f32>(-9.0);
    let size = vec2<f32>(textureDimensions(codes));
    let m = view.center + px / view.scale;
    let lon = view.more.z + m.x * 360.0;
    let y = view.more.w - m.y * TAU;
    var at: vec2<f32>;
    if has(LAMBERT) {
        // Off the far side of the world the cone would come round again.
        let turn = lon - view.more.y;
        let near = turn - 360.0 * floor((turn + 180.0) / 360.0);
        let around = radians(near) * view.more.x;
        // The tangent of the angle halfway to the pole is just this in Mercator's terms.
        let out = exp(-view.more.x * y);
        at = view.grid.zw + view.grid.xy * out * vec2<f32>(sin(around), -cos(around));
    } else {
        let lat = degrees(atan(sinh(y)));
        let way = sign(view.grid.w);
        let step = abs(view.grid.w);
        let from = (lon - view.grid.y) * way + step * 0.5;
        at = vec2<f32>((from - 360.0 * floor(from / 360.0)) / step - 0.5, (lat - view.grid.x) / view.grid.z);
    }
    if any(at < vec2<f32>(-0.5)) || at.y >= size.y - 0.5 { return OUTSIDE; }
    if at.x >= size.x - 0.5 && !has(WRAPS) { return OUTSIDE; }
    return at;
}

fn code_at(cell: vec2<i32>) -> u32 {
    let size = vec2<i32>(textureDimensions(codes));
    var at = vec2<i32>(cell.x, clamp(cell.y, 0, size.y - 1));
    if has(WRAPS) { at.x = (at.x + size.x) % size.x; } else { at.x = clamp(at.x, 0, size.x - 1); }
    return textureLoad(codes, at, 0).r;
}

struct Sample {
    // From 0 to 1 along the scale, and below 0 for no data.
    along: f32,
    kind: u32,
}

fn read(code: u32) -> f32 {
    return (f32(code & VALUE) - 1.0) / f32(VALUE - 1u);
}

// The field at a place in the grid. Smoothed, it's a blend of the four cells around, of the kind most of them have.
fn sample(cell: vec2<f32>) -> Sample {
    let nearest = code_at(vec2<i32>(round(cell)));
    // The edges of the data stay sharp: past them nothing is known.
    if cell.x < -1.0 || (nearest & VALUE) == 0u { return Sample(-1.0, 0u); }
    if !has(SMOOTH) { return Sample(read(nearest), nearest >> 14u); }
    let corner = floor(cell);
    let f = cell - corner;
    var sum = 0.0;
    var weight = 0.0;
    var kinds = vec4<f32>(0.0);
    for (var i = 0; i < 4; i++) {
        let step = vec2<i32>(i & 1, i >> 1);
        let code = code_at(vec2<i32>(corner) + step);
        if (code & VALUE) == 0u { continue; }
        let w = mix(1.0 - f.x, f.x, f32(step.x)) * mix(1.0 - f.y, f.y, f32(step.y));
        sum += read(code) * w;
        weight += w;
        kinds[code >> 14u] += w;
    }
    // Where nothing falls there's no kind to have, so any other cell's counts for more.
    var kind = 0u;
    if max(kinds.y, max(kinds.z, kinds.w)) > 0.0 {
        kind = select(select(3u, 2u, kinds.z >= kinds.w), 1u, kinds.y >= max(kinds.z, kinds.w));
    }
    return Sample(sum / max(weight, 1e-6), kind);
}

fn color_of(s: Sample) -> vec4<f32> {
    let size = textureDimensions(colors);
    let c = textureLoad(colors, vec2<i32>(i32(round(s.along * f32(size.x - 1u))), i32(s.kind)), 0);
    return vec4<f32>(c.rgb * c.a, c.a);
}

// The colour at a pixel, premultiplied. Its alpha is below 0 where there's no data.
fn color_at(px: vec2<f32>) -> vec4<f32> {
    let s = sample(cell_at(px));
    if s.along < 0.0 { return vec4<f32>(0.0, 0.0, 0.0, -1.0); }
    return color_of(s);
}

// A line for every step of pressure, as thick at any zoom.
fn isobar(px: vec2<f32>) -> f32 {
    let step = view.density;
    let here = sample(cell_at(px)).along;
    let right = sample(cell_at(px + vec2<f32>(step, 0.0))).along;
    let below = sample(cell_at(px + vec2<f32>(0.0, step))).along;
    if min(here, min(right, below)) < 0.0 { return 0.0; }
    let slope = length(vec2<f32>(right - here, below - here)) * view.isobars.x;
    let at = here * view.isobars.x + view.isobars.y;
    // In points, from the nearest line.
    let away = abs(fract(at + 0.5) - 0.5) / max(slope, 1e-5);
    return clamp((1.1 - away) * view.density, 0.0, 1.0) * smoothstep(0.0, 0.0004, slope);
}

// How far a point is from a line between two others.
fn from_line(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>) -> f32 {
    let along = clamp(dot(p - a, b - a) / dot(b - a, b - a), 0.0, 1.0);
    return distance(p, a + (b - a) * along);
}

// An arrow the way the wind blows at each of the points of an even lattice. x is the arrow and y its halo.
fn arrow(px: vec2<f32>) -> vec2<f32> {
    let spacing = view.arrows.x;
    let along = view.arrows.yz;
    let middle = (floor((px + along) / spacing) + 0.5) * spacing - along;
    let cell = cell_at(middle);
    let code = code_at(vec2<i32>(round(cell)));
    if cell.x < -1.0 || (code & VALUE) == 0u { return vec2<f32>(0.0); }
    let size = vec2<i32>(textureDimensions(codes));
    var at = vec2<i32>(round(cell));
    at.x = at.x % size.x;
    // Clockwise from north, where it blows from. The map has north up everywhere.
    let from = f32(textureLoad(bearings, at, 0).r) / 256.0 * TAU;
    let ahead = vec2<f32>(-sin(from), cos(from));
    // In points, along the arrow and across it.
    let p = (px - middle) / view.density;
    let q = vec2<f32>(dot(p, ahead), abs(dot(p, vec2<f32>(-ahead.y, ahead.x))));
    const HALF = 8.0;
    let away = min(from_line(q, vec2<f32>(-HALF, 0.0), vec2<f32>(HALF, 0.0)), from_line(q, vec2<f32>(HALF - 4.5, 3.6), vec2<f32>(HALF, 0.0)));
    return clamp((vec2<f32>(0.75, 1.9) - away) * view.density + 0.5, vec2<f32>(0.0), vec2<f32>(1.0));
}

@fragment
fn forecast_fs(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let px = at.xy - view.slot.xy - view.slot.zw * 0.5;
    var c = color_at(px);
    if c.a < 0.0 {
        let across = abs(fract((px.x + px.y + view.stripes.y) / view.stripes.x) - 0.5) * view.stripes.x / sqrt(2.0);
        let stripe = clamp(view.stripes.x * 0.07 + 0.5 - across, 0.0, 1.0);
        return output(vec4<f32>(view.ink.rgb, 0.05 + 0.13 * stripe));
    }
    if has(MANY) {
        c = (max(color_at(px + vec2<f32>(-0.375, -0.125)), vec4<f32>(0.0)) + max(color_at(px + vec2<f32>(0.125, -0.375)), vec4<f32>(0.0))
            + max(color_at(px + vec2<f32>(0.375, 0.125)), vec4<f32>(0.0)) + max(color_at(px + vec2<f32>(-0.125, 0.375)), vec4<f32>(0.0))) * 0.25;
    }
    if has(ISOBARS) {
        let line = isobar(px) * 0.8;
        c = over(vec4<f32>(view.ink.rgb * line, line), c);
    }
    if has(ARROWS) {
        let a = arrow(px);
        // Dark on light and light on dark, whatever lies under it.
        c = over(vec4<f32>(vec3<f32>(0.02, 0.03, 0.05) * a.y * 0.45, a.y * 0.45), c);
        c = over(vec4<f32>(vec3<f32>(a.x), a.x), c);
    }
    if c.a < 0.002 { discard; }
    return output(vec4<f32>(c.rgb / c.a, c.a));
}
