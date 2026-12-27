// The map: land, radar, then lines and dots. Every pass shares `view`, in the slot's pixels.

struct View {
    // The camera's centre: an offset from the vertices' origin, or from the radar site.
    center: vec2<f32>,
    // Pixels per Mercator unit.
    scale: f32,
    // 1 when the target blends sRGB-encoded colours.
    encoded: f32,
    slot: vec4<f32>,
    target_size: vec2<f32>,
    a: vec2<f32>,
    b: vec4<f32>,
    c: vec4<f32>,
    d: vec4<f32>,
    // For shapes and lines, xy is what `center` leaves out of the camera's centre.
    e: vec4<f32>,
    // The range ring's colour.
    ink: vec4<f32>,
}
@group(0) @binding(0) var<uniform> view: View;

const TAU = 6.283185307;
const EARTH = 6371000.0;
const BEAM_EARTH = 8494666.667;

fn clip_space(px: vec2<f32>) -> vec4<f32> {
    let at = px / view.target_size * 2.0 - 1.0;
    return vec4<f32>(at.x, -at.y, 0.0, 1.0);
}

fn place(p: vec2<f32>) -> vec2<f32> {
    return (p - view.center - view.e.xy) * view.scale + view.slot.xy + view.slot.zw * 0.5;
}

fn output(c: vec4<f32>) -> vec4<f32> {
    let low = c.rgb / 12.92;
    let high = pow((c.rgb + 0.055) / 1.055, vec3<f32>(2.4));
    return vec4<f32>(select(select(high, low, c.rgb <= vec3<f32>(0.04045)), c.rgb, view.encoded > 0.5), c.a);
}

// ---- filled shapes: b is the colour

@vertex
fn fill_vs(@location(0) p: vec2<f32>) -> @builtin(position) vec4<f32> {
    return clip_space(place(p));
}

@fragment
fn fill_fs() -> @location(0) vec4<f32> {
    return output(view.b);
}

// ---- lines and dots: a segment per instance; a.x is the width, a.y is 1 for round ends, 2 for a flame

struct Line {
    @builtin(position) position: vec4<f32>,
    @location(0) along: vec2<f32>,
    @location(1) @interpolate(flat) length: f32,
}

@vertex
fn line_vs(@builtin(vertex_index) i: u32, @location(0) s: vec4<f32>) -> Line {
    let a = place(s.xy);
    let b = place(s.zw);
    let length = distance(a, b);
    // A flame stands upright, even if its two ends come out a hair apart.
    let dir = select(vec2<f32>(1.0, 0.0), (b - a) / max(length, 1e-6), length > 1e-6 && view.a.y < 1.5);
    let reach = view.a.x * 0.5 + 1.0;
    let ends = select(0.0, reach, view.a.y > 0.5);
    let corner = vec2<f32>(select(-ends, length + ends, (i & 1u) == 1u), select(-reach, reach, (i >> 1u) == 1u));
    return Line(clip_space(a + dir * corner.x + vec2<f32>(-dir.y, dir.x) * corner.y), corner, length);
}

// How far a point is outside a flame of this half height: a circle that tapers to a tip.
fn flame(p: vec2<f32>, half: f32) -> f32 {
    let round = half * 0.64;
    let tip = half * 0.05;
    let tall = 2.0 * half - round - tip;
    let q = vec2<f32>(abs(p.x), half - round - p.y);
    let b = (round - tip) / tall;
    let a = sqrt(1.0 - b * b);
    let k = dot(q, vec2<f32>(-b, a));
    if k < 0.0 {
        return length(q) - round;
    }
    if k > a * tall {
        return length(q - vec2<f32>(0.0, tall)) - tip;
    }
    return dot(q, vec2<f32>(a, b)) - round;
}

@fragment
fn line_fs(in: Line) -> @location(0) vec4<f32> {
    if view.a.y > 1.5 {
        return output(vec4<f32>(view.b.rgb, view.b.a * clamp(0.5 - flame(in.along, view.a.x * 0.5), 0.0, 1.0)));
    }
    let past = max(max(-in.along.x, in.along.x - in.length), 0.0);
    let away = length(vec2<f32>(past, in.along.y));
    let cover = clamp(view.a.x * 0.5 + 0.5 - away, 0.0, 1.0);
    return output(vec4<f32>(view.b.rgb, view.b.a * cover));
}

// ---- radar
// a: opacity, then the widest step in codes to blend across, or 0 to show raw bins. For velocities it's the widest
// between inbound and outbound, and for the rest there's no limit. b: sin(lat), cos(lat), exp(mercator latitude), tilt in radians.
// c: rows, gates, first gate and gate length in metres. d.x: metres per pixel. d.y: range ring.
// d.z: codes per velocity fold, 0 to leave them wrapped. d.w: 1 where code 1 means range folded.
// e: colour steps per code, the step at code 0, then the storm motion in steps, east and north.

@group(1) @binding(0) var codes: texture_2d<u32>;
@group(1) @binding(1) var colors: texture_2d<f32>;
@group(1) @binding(2) var folds: texture_2d<i32>;

const RANGE_FOLDED = vec4<f32>(0.184, 0.132, 0.28, 0.51);

fn radar_corner(i: u32) -> vec4<f32> {
    return clip_space(view.slot.xy + view.slot.zw * vec2<f32>(f32(i & 1u), f32(i >> 1u)));
}

@vertex
fn radar_vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    return radar_corner(i);
}

// Distance along the ground in metres and bearing in turns, exact on the sphere and written with
// differences so 32-bit floats keep their precision near the site.
fn polar(px: vec2<f32>) -> vec2<f32> {
    let m = view.center + (px - view.slot.xy - view.slot.zw * 0.5) / view.scale;
    let lon = m.x * TAU;
    let y = -m.y * TAU;
    let grow = y * (1.0 + y / 2.0 * (1.0 + y / 3.0 * (1.0 + y / 4.0 * (1.0 + y / 5.0))));
    let t = view.b.z;
    let lat = 2.0 * atan(t * grow / (1.0 + t * t * (1.0 + grow)));
    let cos_lat = view.b.y * cos(lat) - view.b.x * sin(lat);
    let half_lon = sin(lon * 0.5);
    let east = cos_lat * sin(lon);
    let north = sin(lat) + 2.0 * view.b.x * cos_lat * half_lon * half_lon;
    return vec2<f32>(asin(min(length(vec2<f32>(east, north)), 1.0)) * EARTH, fract(atan2(east, north) / TAU + 1.0));
}

// A row just past either end, back round the circle. A remainder would be slow.
fn around(row: i32, rows: i32) -> i32 {
    return select(select(row, row - rows, row >= rows), row + rows, row < 0);
}

// A bin's raw code, then the code with its folds undone, which may lie outside 0..255.
fn bin_at(row: i32, gate: i32) -> vec2<f32> {
    let rows = i32(view.c.x);
    if gate < 0 || gate >= i32(view.c.y) { return vec2<f32>(0.0); }
    if view.c.w == 0.0 {
        if row < 0 || row >= rows { return vec2<f32>(0.0); }
        return vec2<f32>(f32(cell_code(row, gate)));
    }
    let at = vec2<i32>(gate, around(row, rows));
    let code = f32(textureLoad(codes, at, 0).r);
    if view.d.z == 0.0 { return vec2<f32>(code); }
    return vec2<f32>(code, code + f32(textureLoad(folds, at, 0).r) * view.d.z);
}

// A national grid's code. `folds` has an entry for each tile: the one code all of it has, or its place in the sheet of
// tiles, which is `codes`. As `mosaic.rs` packs them.
fn cell_code(row: i32, col: i32) -> u32 {
    let entry = textureLoad(folds, vec2<i32>(col >> 5u, row >> 5u), 0).r;
    if entry < 256 { return u32(entry); }
    return textureLoad(codes, in_sheet(entry - 256, row, col), 0).r;
}

fn in_sheet(place: i32, row: i32, col: i32) -> vec2<i32> {
    return vec2<i32>((place & 127) * 32 + (col & 31), (place >> 7u) * 32 + (row & 31));
}

// The storm's motion along a bearing in turns, in colour steps.
fn storm_along(bearing: f32) -> f32 {
    return view.e.z * sin(bearing * TAU) + view.e.w * cos(bearing * TAU);
}

// The colour of an unfolded code at a bearing in turns, premultiplied.
fn color_of(code: f32, bearing: f32) -> vec4<f32> {
    let step = clamp(code * view.e.x + view.e.y - storm_along(bearing), 0.0, 255.0);
    let low = i32(floor(step));
    let c = mix(textureLoad(colors, vec2<i32>(low, 0), 0), textureLoad(colors, vec2<i32>(min(low + 1, 255), 0), 0), fract(step));
    return vec4<f32>(c.rgb * c.a, c.a);
}

// Velocities the same way can differ by this many times as much as inbound and outbound can, and still blend. That's
// less than a wrap comes to.
const SAME_WAY = 3.0;

// How much each of four bins in a row counts for a place this far from the second to the third: a Catmull-Rom curve, which
// goes through every bin's own value.
fn curve(t: f32) -> vec4<f32> {
    let u = 1.0 - t;
    return vec4<f32>(-0.5 * t * u * u, 1.0 + t * t * (1.5 * t - 2.5), 1.0 + u * u * (1.5 * u - 2.5), -0.5 * u * t * t);
}

// Codes at four places in a row, read together: this is most of what smoothing costs.
fn codes_at(at: vec2<i32>) -> vec4<f32> {
    return vec4<f32>(vec4<u32>(
        textureLoad(codes, at, 0).r,
        textureLoad(codes, at + vec2<i32>(1, 0), 0).r,
        textureLoad(codes, at + vec2<i32>(2, 0), 0).r,
        textureLoad(codes, at + vec2<i32>(3, 0), 0).r,
    ));
}

fn folds_at(at: vec2<i32>) -> vec4<f32> {
    return vec4<f32>(vec4<i32>(
        textureLoad(folds, at, 0).r,
        textureLoad(folds, at + vec2<i32>(1, 0), 0).r,
        textureLoad(folds, at + vec2<i32>(2, 0), 0).r,
        textureLoad(folds, at + vec2<i32>(3, 0), 0).r,
    ));
}

// Four bins along a row: their raw codes, then those with their folds undone.
fn four_at(row: i32, gate: i32) -> mat2x4<f32> {
    let rows = i32(view.c.x);
    let packed = view.c.w == 0.0;
    // At the ends of a row, and where a packed grid's tiles meet, they come one by one.
    if gate < 0 || gate + 3 >= i32(view.c.y) || packed && ((gate & 31) > 28 || row < 0 || row >= rows) {
        return transpose(mat4x2<f32>(bin_at(row, gate), bin_at(row, gate + 1), bin_at(row, gate + 2), bin_at(row, gate + 3)));
    }
    if packed {
        let entry = textureLoad(folds, vec2<i32>(gate >> 5u, row >> 5u), 0).r;
        if entry < 256 { return mat2x4<f32>(vec4<f32>(f32(entry)), vec4<f32>(f32(entry))); }
        let raw = codes_at(in_sheet(entry - 256, row, gate));
        return mat2x4<f32>(raw, raw);
    }
    let at = vec2<i32>(gate, around(row, rows));
    let raw = codes_at(at);
    if view.d.z == 0.0 { return mat2x4<f32>(raw, raw); }
    return mat2x4<f32>(raw, raw + folds_at(at) * view.d.z);
}

fn least(of: vec4<f32>) -> f32 {
    return min(min(of.x, of.y), min(of.z, of.w));
}

// The echoes among four bins, as a weighted sum and its weight, then the same for only those past `split`.
fn sum_of(bins: mat2x4<f32>, weights: vec4<f32>, reach: vec2<f32>, split: f32) -> vec4<f32> {
    let w = select(vec4<f32>(0.0), weights, bins[0] >= vec4<f32>(2.0));
    let past = select(vec4<f32>(0.0), w, bins[1] > vec4<f32>(split));
    let values = clamp(bins[1], vec4<f32>(reach.x), vec4<f32>(reach.y));
    return vec4<f32>(dot(values, w), dot(w, vec4<f32>(1.0)), dot(values, past), dot(past, vec4<f32>(1.0)));
}

// Which of four bins are range folded.
fn flags(bins: mat2x4<f32>) -> vec4<f32> {
    return select(vec4<f32>(0.0), vec4<f32>(1.0), bins[0] == vec4<f32>(1.0));
}

// The colour at a place in the grid, counted from the first bin's centre, premultiplied.
fn blend(row: f32, gate: f32, bearing: f32) -> vec4<f32> {
    // Codes 0 and 1 are flags, below threshold and range folded, not values.
    if view.a.y == 0.0 {
        let nearest = bin_at(i32(round(row)), i32(round(gate)));
        if nearest.x == 1.0 { return RANGE_FOLDED * view.d.w; }
        if nearest.x == 0.0 { return vec4<f32>(0.0); }
        return color_of(nearest.y, bearing);
    }

    let r = i32(floor(row));
    let g = i32(floor(gate));
    let f = fract(vec2<f32>(gate, row));
    let second = four_at(r, g - 1);
    let third = four_at(r + 1, g - 1);
    // The four bins around, and how far their values reach.
    let beside = vec4<f32>(second[0].yz, third[0].yz);
    let values = vec4<f32>(second[1].yz, third[1].yz);
    let low = least(select(vec4<f32>(1e9), values, beside >= vec4<f32>(2.0)));
    let high = -least(select(vec4<f32>(1e9), -values, beside >= vec4<f32>(2.0)));
    if high < low && (view.d.w == 0.0 || all(beside != vec4<f32>(1.0))) { return vec4<f32>(0.0); }

    // Across an edge, only the bins on the side that counts for more go into the value.
    let calm = (127.5 + storm_along(bearing) - view.e.y) / view.e.x;
    let turns = low < calm && high > calm;
    let edge = high - low > view.a.y * select(SAME_WAY, 1.0, turns);
    let middle = select((low + high) * 0.5, calm, turns);
    let split = select(1e9, middle, edge);
    // One from beyond an edge further out would bend the curve.
    let reach = vec2<f32>(low - view.a.y, high + view.a.y);
    let across = curve(f.x);
    let down = curve(f.y);
    let first = four_at(r - 1, g - 1);
    let fourth = four_at(r + 2, g - 1);
    let sums = mat4x4<f32>(
        sum_of(first, across, reach, split),
        sum_of(second, across, reach, split),
        sum_of(third, across, reach, split),
        sum_of(fourth, across, reach, split),
    ) * down;

    let upper = sums.w > sums.y - sums.w;
    let side = select(sums.xy - sums.zw, sums.zw, upper);
    // Never past what's beside it.
    let value = clamp(side.x / max(side.y, 0.001), select(low, middle, upper), select(high, middle, edge && !upper));
    let c = select(vec4<f32>(0.0), color_of(value, bearing), high >= low);
    if view.d.w == 0.0 { return c * smoothstep(0.3, 0.7, sums.y); }
    let flagged = mat4x4<f32>(flags(first), flags(second), flags(third), flags(fourth)) * down;
    let folded = dot(flagged, across);
    return mix(c, RANGE_FOLDED, smoothstep(0.4, 0.6, folded / max(sums.y + folded, 0.001))) * smoothstep(0.3, 0.7, sums.y + folded);
}

fn echo(px: vec2<f32>) -> vec4<f32> {
    let p = polar(px);
    let arc = p.x / BEAM_EARTH;
    let slant = BEAM_EARTH * sin(arc) / cos(view.b.w + arc);
    return blend(p.y * view.c.x - 0.5, (slant - view.c.z) / view.c.w, p.y);
}

@fragment
fn radar_fs(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let range = polar(at.xy).x;
    let per_px = view.d.x;
    if range > view.d.y + 2.0 * per_px { discard; }
    var c: vec4<f32>;
    if per_px > view.c.w * 1.5 {
        c = (echo(at.xy + vec2<f32>(-0.375, -0.125)) + echo(at.xy + vec2<f32>(0.125, -0.375))
            + echo(at.xy + vec2<f32>(0.375, 0.125)) + echo(at.xy + vec2<f32>(-0.125, 0.375))) * 0.25;
    } else {
        c = echo(at.xy);
    }
    c *= view.a.x;
    let ring = 0.13 * clamp(1.0 - abs(range - view.d.y) / per_px, 0.0, 1.0);
    c = c * (1.0 - ring) + vec4<f32>(view.ink.rgb, 1.0) * ring;
    if c.a < 0.002 { discard; }
    return output(vec4<f32>(c.rgb / c.a, c.a));
}

// ---- the national picture: the radar pass with a latitude-longitude grid
// a, c.xy, d.zw, e: as for a radar. b: the vertices' origin, then the grid's north-west corner, as
// longitude and latitude in degrees. c.z: a cell in degrees. c.w: 0, which says the bins are packed. d.x: cells per
// pixel.

// The row and column at a pixel, counted from the first cell's centre.
fn cell_at(px: vec2<f32>) -> vec2<f32> {
    let m = view.center + (px - view.slot.xy - view.slot.zw * 0.5) / view.scale;
    let y = asinh(tan(radians(view.b.y))) - m.y * TAU;
    let lon = view.b.x + m.x * 360.0;
    let lat = degrees(atan(sinh(y)));
    return vec2<f32>(view.b.w - lat, lon - view.b.z) / view.c.z - 0.5;
}

fn in_grid(cell: vec2<f32>) -> bool {
    return all(cell >= vec2<f32>(0.0)) && all(cell <= view.c.xy - 1.0);
}

fn national(px: vec2<f32>) -> vec4<f32> {
    let cell = cell_at(px);
    if !in_grid(cell) { return vec4<f32>(0.0); }
    return blend(cell.x, cell.y, 0.0);
}

fn national_mean(px: vec2<f32>) -> vec4<f32> {
    if view.d.x <= 0.7 { return national(px); }
    return (national(px + vec2<f32>(-0.375, -0.125)) + national(px + vec2<f32>(0.125, -0.375))
        + national(px + vec2<f32>(0.375, 0.125)) + national(px + vec2<f32>(-0.125, 0.375))) * 0.25;
}

@vertex
fn national_vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    return radar_corner(i);
}

@fragment
fn national_fs(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let c = national_mean(at.xy) * view.a.x;
    if c.a < 0.002 { discard; }
    return output(vec4<f32>(c.rgb / c.a, c.a));
}

// ---- rainfall: the national pass, with stripes where there's no data
// As for the national picture, but codes are steps in the colour table, and d.yz are the stripes'
// spacing in pixels and how far along them the slot's centre is.

@vertex
fn rainfall_vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    return radar_corner(i);
}

@fragment
fn rainfall_fs(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let cell = cell_at(at.xy);
    let near = vec2<i32>(round(cell));
    if !in_grid(cell) || cell_code(near.x, near.y) == 0u {
        let from_centre = at.xy - view.slot.xy - view.slot.zw * 0.5;
        let across = abs(fract((from_centre.x + from_centre.y + view.d.z) / view.d.y) - 0.5) * view.d.y / sqrt(2.0);
        let stripe = clamp(view.d.y * 0.07 + 0.5 - across, 0.0, 1.0);
        return output(vec4<f32>(view.ink.rgb, 0.05 + 0.13 * stripe));
    }
    let c = national_mean(at.xy);
    if c.a < 0.002 { discard; }
    return output(vec4<f32>(c.rgb / c.a, c.a));
}

// ---- day and night, and the line between them
// a.x: pixels per point. b: sin and cos of the sun's declination, how far east of it the vertices'
// origin is in radians, and that origin's mercator latitude. c and ink: the washes over night and day.
// d and e: the line's colour where the sun is rising and where it's setting.

@vertex
fn sun_vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    return radar_corner(i);
}

@fragment
fn sun_fs(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    // As in `sun.rs`: where the sun's edge meets the horizon, and how far down full night is.
    const HORIZON = -0.833;
    const NIGHT = 18.0;
    let m = view.center + (at.xy - view.slot.xy - view.slot.zw * 0.5) / view.scale;
    let y = view.b.w - m.y * TAU;
    let past_noon = m.x * TAU + view.b.z;
    let up = degrees(asin(clamp(tanh(y) * view.b.x + view.b.y * cos(past_noon) / cosh(y), -1.0, 1.0)));
    let down = HORIZON - up;
    // Points past the line, on the night side.
    let past = down / max(length(vec2<f32>(dpdx(up), dpdy(up))), 1e-6) / view.a.x;
    let left = 1.0 - clamp(down / (NIGHT + HORIZON), 0.0, 1.0);
    let night = smoothstep(-1.0, 1.0, past) * (1.0 - 0.72 * left * left);
    let wash = mix(vec4<f32>(view.ink.rgb * view.ink.a, view.ink.a), vec4<f32>(view.c.rgb * view.c.a, view.c.a), night);
    let line = 0.62 * exp(-past * past / 2.2) + 0.26 * exp(-abs(past) / 9.0);
    let color = mix(view.d.rgb, view.e.rgb, smoothstep(-0.05, 0.05, sin(past_noon)));
    let c = wash * (1.0 - line) + vec4<f32>(color, 1.0) * line;
    if c.a < 0.002 { discard; }
    return output(vec4<f32>(c.rgb / c.a, c.a));
}
