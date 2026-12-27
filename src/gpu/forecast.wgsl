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
    // Pressure or height: how strongly the lines at the second step and at the third show, added up, then how many of the grid's columns the
    // smoothed copy has one of. Temperature: freezing's place along the scale, then how strongly its line shows. In steps:
    // nought's place along the scale, then how many cells there are to a pixel.
    lines: vec2<f32>,
    // How far apart arrows are, and how far along them the slot's centre is.
    arrows: vec4<f32>,
    ink: vec4<f32>,
}
@group(0) @binding(0) var<uniform> view: View;

// 0 for no data, else 1 and up along the field's scale, with what falls in the top two bits.
@group(1) @binding(0) var codes: texture_2d<u32>;
// Colours along the scale: a row for no kind, then one for each.
@group(1) @binding(1) var colors: texture_2d<f32>;
// Where the wind blows from, in 256ths of a turn.
@group(1) @binding(2) var bearings: texture_2d<u32>;
// What lines follow, smoothed: pressure in hPa or height in decametres, and below 0 where there's none.
@group(1) @binding(3) var smoothed: texture_2d<f32>;

const TAU = 6.283185307;
const LAMBERT = 1u;
const WRAPS = 2u;
const SMOOTH = 4u;
const MANY = 8u;
const ARROWS = 16u;
const ISOBARS = 32u;
const FREEZING = 64u;
const STEPPED = 128u;
const HEIGHTS = 256u;
const VALUE = 16383u;
// The scale of pressure, in hPa.
const PRESSURES = vec2<f32>(850.0, 1100.0);
// For lines over light colours, and for halos.
const DARK = vec3<f32>(0.02, 0.03, 0.05);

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

// What four cells in a row weigh, for a place some way from the second to the third: Mitchell and Netravali's filter. It's
// rounder than straight lines between cells, which leave creases and diamonds, and sharper than a plain blur.
fn weights(t: f32) -> vec4<f32> {
    let far = vec2<f32>(1.0 + t, 2.0 - t);
    let near = vec2<f32>(t, 1.0 - t);
    let f = ((-7.0 / 3.0 * far + 12.0) * far - 20.0) * far + 32.0 / 3.0;
    let n = (7.0 * near - 12.0) * near * near + 16.0 / 3.0;
    return vec4<f32>(f.x, n.x, n.y, f.y) / 6.0;
}

// The same for colours in steps: Catmull and Rom's, as the live radar has it. It goes through every cell's own value, so that
// no step is lost from the middle of a storm or a thin line of them.
fn exact_weights(t: f32) -> vec4<f32> {
    let u = 1.0 - t;
    return vec4<f32>(-0.5 * t * u * u, 1.0 + t * t * (1.5 * t - 2.5), 1.0 + u * u * (1.5 * u - 2.5), -0.5 * u * t * t);
}

// A code's place along the scale, for smoothing. In steps nothing counts as less than nought: how far below that a dry cell
// is says nothing of the shower beside it, and would eat into its edge.
fn smoothable(code: u32) -> f32 {
    return max(read(code), select(0.0, view.lines.x, has(STEPPED)));
}

// The field at a place in the grid. Smoothed, it's a blend of the cells around, of the kind most of the nearest four have.
fn sample(cell: vec2<f32>) -> Sample {
    let nearest = code_at(vec2<i32>(round(cell)));
    // The edges of the data stay sharp: past them nothing is known.
    if cell.x < -1.0 || (nearest & VALUE) == 0u { return Sample(-1.0, 0u); }
    if !has(SMOOTH) { return Sample(read(nearest), nearest >> 14u); }
    let corner = vec2<i32>(floor(cell));
    let f = cell - floor(cell);
    var sum = 0.0;
    var weight = 0.0;
    var least = 1.0;
    var most = 0.0;
    var kinds = vec4<f32>(0.0);
    for (var i = 0; i < 4; i++) {
        let step = vec2<i32>(i & 1, i >> 1);
        let code = code_at(corner + step);
        if (code & VALUE) == 0u { continue; }
        let w = mix(1.0 - f.x, f.x, f32(step.x)) * mix(1.0 - f.y, f.y, f32(step.y));
        let along = smoothable(code);
        sum += along * w;
        weight += w;
        least = min(least, along);
        most = max(most, along);
        // Adding to `kinds[code >> 14u]` would have Direct3D unroll the loop.
        kinds += select(vec4<f32>(0.0), vec4<f32>(w), vec4<u32>(0u, 1u, 2u, 3u) == vec4<u32>(code >> 14u));
    }
    // Where nothing falls there's no kind to have, so any other cell's counts for more.
    var kind = 0u;
    if max(kinds.y, max(kinds.z, kinds.w)) > 0.0 {
        kind = select(select(3u, 2u, kinds.z >= kinds.w), 1u, kinds.y >= max(kinds.z, kinds.w));
    }
    let straight = sum / max(weight, 1e-6);
    // From far out the cells are too small for more to show.
    if has(MANY) { return Sample(straight, kind); }
    var across = weights(f.x);
    var down = weights(f.y);
    if has(STEPPED) {
        across = exact_weights(f.x);
        down = exact_weights(f.y);
    }
    var curved = 0.0;
    for (var row = 0; row < 4; row++) {
        for (var col = 0; col < 4; col++) {
            let code = code_at(corner + vec2<i32>(col - 1, row - 1));
            if (code & VALUE) == 0u { return Sample(straight, kind); }
            curved += smoothable(code) * across[col] * down[row];
        }
    }
    // Never more or less than the four nearest cells have.
    return Sample(clamp(curved, least, most), kind);
}

fn color_of(s: Sample) -> vec4<f32> {
    let size = textureDimensions(colors);
    let c = textureLoad(colors, vec2<i32>(i32(round(s.along * f32(size.x - 1u))), i32(s.kind)), 0);
    return vec4<f32>(c.rgb * c.a, c.a);
}

// The colour at a pixel, premultiplied, and nothing where there's no data.
fn color_at(px: vec2<f32>) -> vec4<f32> {
    let s = sample(cell_at(px));
    if s.along < 0.0 { return vec4<f32>(0.0); }
    return color_of(s);
}

// The mean colour of a pixel, from places all over it, so that small showers and thin lines never drop out between two pixels or
// flicker as the map moves. Far out it covers several cells, and then each counts for its own share.
fn mean_color(px: vec2<f32>) -> vec4<f32> {
    if !has(STEPPED) || view.lines.y < 1.5 {
        return (color_at(px + vec2<f32>(-0.375, -0.125)) + color_at(px + vec2<f32>(0.125, -0.375)) + color_at(px + vec2<f32>(0.375, 0.125)) + color_at(px + vec2<f32>(-0.125, 0.375))) * 0.25;
    }
    var sum = vec4<f32>(0.0);
    for (var i = 0; i < 16; i++) {
        sum += color_at(px + vec2<f32>(f32(i & 3), f32(i >> 2)) * 0.25 - 0.375);
    }
    return sum / 16.0;
}

// A smoothed pixel's colour in steps, where the field changes by `slope` across it. Each step's edge is as sharp as the screen
// can show without jagging.
fn step_color(s: Sample, slope: f32) -> vec4<f32> {
    var sum = vec4<f32>(0.0);
    for (var i = 0; i < 4; i++) {
        sum += color_of(Sample(clamp(s.along + slope * (f32(i) * 0.25 - 0.375), 0.0, 1.0), s.kind));
    }
    return sum * 0.25;
}

// Smoothed pressure or height at a place in the grid, then how fast it changes along columns and rows. A blend of 16 values that's as
// smooth as its slope is, so that lines have no corners.
fn pressure_at(cell: vec2<f32>) -> vec3<f32> {
    let size = vec2<i32>(textureDimensions(smoothed));
    let at = cell / view.lines.y;
    let corner = vec2<i32>(floor(at));
    let f = at - floor(at);
    let g = 1.0 - f;
    var near = array<vec2<f32>, 4>(g * g * g / 6.0, 2.0 / 3.0 - f * f * (1.0 - f * 0.5), 2.0 / 3.0 - g * g * (1.0 - g * 0.5), f * f * f / 6.0);
    var slope = array<vec2<f32>, 4>(-0.5 * g * g, f * (1.5 * f - 2.0), g * (2.0 - 1.5 * g), 0.5 * f * f);
    var all = vec3<f32>(0.0);
    for (var row = 0; row < 4; row++) {
        for (var col = 0; col < 4; col++) {
            var from = corner + vec2<i32>(col - 1, row - 1);
            from.y = clamp(from.y, 0, size.y - 1);
            if has(WRAPS) { from.x = (from.x + size.x) % size.x; } else { from.x = clamp(from.x, 0, size.x - 1); }
            let value = textureLoad(smoothed, from, 0).r;
            if value < 0.0 { return vec3<f32>(-1.0, 0.0, 0.0); }
            all += value * vec3<f32>(near[col].x * near[row].y, slope[col].x * near[row].y, near[col].x * slope[row].y);
        }
    }
    return vec3<f32>(all.x, all.yz / view.lines.y);
}

// How much of a pixel a line covers that's so many pixels off, and so many points to either side of its middle.
fn covered(away: f32, half_width: f32) -> f32 {
    return clamp(half_width * view.density + 0.5 - away, 0.0, 1.0);
}

// Lines at even steps of pressure or height, as `isobars.rs` has them, and finer ones between as the map comes closer. The
// colour is premultiplied.
fn isobars(px: vec2<f32>, cell: vec2<f32>) -> vec4<f32> {
    let at = pressure_at(cell);
    let right = cell_at(px + vec2<f32>(1.0, 0.0));
    let below = cell_at(px + vec2<f32>(0.0, 1.0));
    if at.x < 0.0 || right.x < -1.0 || below.x < -1.0 { return vec4<f32>(0.0); }
    var across = vec2<f32>(right.x, below.x) - cell.x;
    // Round the world the columns start over.
    if has(WRAPS) { across -= round(across / f32(textureDimensions(codes).x)) * f32(textureDimensions(codes).x); }
    let slope = length(across * at.y + (vec2<f32>(right.y, below.y) - cell.y) * at.z);
    var line = 0.0;
    var level = 0.0;
    let strengths = vec3<f32>(0.92, clamp(view.lines.x, 0.0, 1.0) * 0.62, clamp(view.lines.x - 1.0, 0.0, 1.0) * 0.45);
    let half_widths = vec3<f32>(0.75, 0.5, 0.4);
    var steps = select(vec3<f32>(4.0, 2.0, 1.0), vec3<f32>(6.0, 3.0, 1.0), has(HEIGHTS));
    var edge = 0.0;
    for (var i = 0; i < 3; i++) {
        let nearest = round(at.x / steps[i]) * steps[i];
        let away = abs(at.x - nearest) / max(slope, 1e-9);
        let there = covered(away, half_widths[i]) * strengths[i];
        edge = max(edge, covered(away, half_widths[i] + 1.1) * strengths[i]);
        if there > line {
            line = there;
            level = nearest;
        }
    }
    // Where it's flat a line would spread into a patch.
    let steep = smoothstep(0.0005, 0.003, length(at.yz) * view.lines.y);
    line *= steep;
    if has(HEIGHTS) {
        // The colours under these are of something else, so they're the map's own ink, with an edge that sets them off from any.
        let light = dot(view.ink.rgb, vec3<f32>(0.3, 0.59, 0.11)) > 0.5;
        let halo = edge * steep * 0.45;
        return over(vec4<f32>(view.ink.rgb * line, line), vec4<f32>(select(vec3<f32>(1.0), DARK, light) * halo, halo));
    }
    // Each line is dark or light to stand out from its own pressure's colour, so it's the same all along.
    let under = color_of(Sample((level - PRESSURES.x) / (PRESSURES.y - PRESSURES.x), 0u));
    return vec4<f32>(select(vec3<f32>(1.0), DARK, dot(under.rgb, vec3<f32>(0.3, 0.59, 0.11)) > 0.36) * line, line);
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
    let cell = cell_at(px);
    let here = sample(cell);
    let slope = length(vec2<f32>(dpdx(here.along), dpdy(here.along)));
    if here.along < 0.0 {
        let across = abs(fract((px.x + px.y + view.stripes.y) / view.stripes.x) - 0.5) * view.stripes.x / sqrt(2.0);
        let stripe = clamp(view.stripes.x * 0.07 + 0.5 - across, 0.0, 1.0);
        return output(vec4<f32>(view.ink.rgb, 0.05 + 0.13 * stripe));
    }
    var c = color_of(here);
    // Next to missing data the slope is off a cliff. A raw cell has none: its sides are the line.
    let sloped = has(SMOOTH) && slope > 0.0 && slope < 0.3;
    if has(MANY) || (has(STEPPED) && !has(SMOOTH)) {
        c = mean_color(px);
    } else if has(STEPPED) && sloped {
        c = step_color(here, slope);
    }
    if has(FREEZING) && sloped {
        let line = covered(abs(here.along - view.lines.x) / slope, 0.35) * view.lines.y;
        c = over(vec4<f32>(DARK * line, line), c);
    }
    if has(ISOBARS) { c = over(isobars(px, cell), c); }
    if has(ARROWS) {
        let a = arrow(px);
        // Dark on light and light on dark, whatever lies under it.
        c = over(vec4<f32>(DARK * a.y * 0.45, a.y * 0.45), c);
        c = over(vec4<f32>(vec3<f32>(a.x), a.x), c);
    }
    if c.a < 0.002 { discard; }
    return output(vec4<f32>(c.rgb / c.a, c.a));
}
