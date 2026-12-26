// Satellite clouds. Each pixel on the screen is placed on the Earth, and then in the picture as the
// satellite took it, so the bend in the satellite's view is undone exactly, at any zoom.

struct View {
    // The camera's centre, from the vertices' origin, in Mercator units.
    center: vec2<f32>,
    // Pixels per Mercator unit.
    scale: f32,
    // 1 when the target blends sRGB-encoded colours.
    encoded: f32,
    slot: vec4<f32>,
    target_size: vec2<f32>,
    // The vertices' origin, as longitude in degrees and as Mercator latitude in radians.
    origin: vec2<f32>,
    // For each sheet. One as a satellite sees it: the satellite's longitude, the angles at its
    // north-west corner, and pixels per radian. One laid out on the map: the camera's centre from its
    // north-west corner, and columns and rows per Mercator unit.
    first: vec4<f32>,
    second: vec4<f32>,
    // What each sheet is: 0 for none, 1 for a satellite's, 2 for the map's. Then how far apart the
    // stripes are over dark ground, and how far along them the slot's centre is.
    kinds: vec4<f32>,
    // The stripes' colour.
    ink: vec4<f32>,
}
var<immediate> view: View;

// A code for each pixel: 0 for no data, 1 for too dark, and measurements from 2 up.
@group(0) @binding(0) var first_codes: texture_2d<u32>;
@group(0) @binding(1) var second_codes: texture_2d<u32>;
@group(0) @binding(2) var colors: texture_2d<f32>;

const TAU = 6.283185307;
// The Earth's radius at the equator and the poles, and the satellites' distance from its centre, in
// equatorial radii.
const POLE = 0.9966471894;
const ORBIT = 6.6107327;
// The lowest a satellite may be in the sky, and where GOES-West takes over. As in `goes.rs`.
const LOWEST = 0.17;
const WEST_ENDS = vec2<f32>(0.058, 0.066);
const WEST_LON = -137.0;

@vertex
fn clouds_vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let at = (view.slot.xy + view.slot.zw * vec2<f32>(f32(i & 1u), f32(i >> 1u))) / view.target_size * 2.0 - 1.0;
    return vec4<f32>(at.x, -at.y, 0.0, 1.0);
}

fn output(c: vec4<f32>) -> vec4<f32> {
    let low = c.rgb / 12.92;
    let high = pow((c.rgb + 0.055) / 1.055, vec3<f32>(2.4));
    return vec4<f32>(select(select(high, low, c.rgb <= vec3<f32>(0.04045)), c.rgb, view.encoded > 0.5), c.a);
}

// The angles east and north at which a satellite sees a place, and the sine of its height in the sky.
fn seen(lon: f32, lat: f32, above: f32) -> vec3<f32> {
    let east = radians(lon - above);
    let inner = atan(POLE * POLE * tan(lat));
    let radius = POLE / sqrt(1.0 - (1.0 - POLE * POLE) * cos(inner) * cos(inner));
    let x = ORBIT - radius * cos(inner) * cos(east);
    let y = radius * cos(inner) * sin(east);
    let z = radius * sin(inner);
    let away = sqrt(x * x + y * y + z * z);
    let up = (x * cos(lat) * cos(east) - y * cos(lat) * sin(east) - z * sin(lat)) / away;
    return vec3<f32>(asin(y / away), atan(z / x), up);
}

fn code(second: bool, at: vec2<i32>) -> u32 {
    if second { return textureLoad(second_codes, at, 0).r; }
    return textureLoad(first_codes, at, 0).r;
}

// Weights of four neighbours that keep edges crisp: a Catmull-Rom curve, which passes through every
// pixel's own value.
fn crisp(t: f32) -> vec4<f32> {
    let u = 1.0 - t;
    return vec4<f32>(-t * u * u, 2.0 - 5.0 * t * t + 3.0 * t * t * t, 2.0 - 5.0 * u * u + 3.0 * u * u * u, -u * t * t) * 0.5;
}

// A sheet's code at a place in it, counted in pixels from its corner. Below 0 where it has no data.
fn sample(second: bool, p: vec2<f32>) -> f32 {
    var size = vec2<i32>(textureDimensions(first_codes));
    if second { size = vec2<i32>(textureDimensions(second_codes)); }
    if any(p < vec2<f32>(0.0)) || any(p >= vec2<f32>(size)) { return -1.0; }
    // The edges of night and of the data stay sharp: past them nothing is known.
    let nearest = code(second, vec2<i32>(p));
    if nearest < 2u { return f32(nearest) * 2.0 - 1.0; }
    let corner = floor(p - 0.5);
    let f = p - 0.5 - corner;
    let across = crisp(f.x);
    let down = crisp(f.y);
    var sum = 0.0;
    var weight = 0.0;
    var low = 255.0;
    var high = 2.0;
    for (var i = 0; i < 16; i++) {
        let step = vec2<i32>(i & 3, i >> 2);
        let near = code(second, clamp(vec2<i32>(corner) + step - 1, vec2<i32>(0), size - 1));
        if near < 2u { continue; }
        let value = f32(near);
        let w = across[step.x] * down[step.y];
        sum += value * w;
        weight += w;
        if all(step >= vec2<i32>(1)) && all(step <= vec2<i32>(2)) {
            low = min(low, value);
            high = max(high, value);
        }
    }
    if weight < 0.5 { return f32(nearest); }
    // The curve can overshoot beside a sharp edge, which would invent colder tops.
    return clamp(sum / weight, low, high);
}

fn sheet(second: bool, kind: f32, place: vec4<f32>, px: vec2<f32>, lon: f32, lat: f32) -> f32 {
    if kind < 0.5 { return -1.0; }
    if kind > 1.5 { return sample(second, (place.xy + px / view.scale) * place.zw); }
    let angles = seen(lon, lat, place.x);
    if angles.z <= LOWEST { return -1.0; }
    return sample(second, vec2<f32>(angles.x - place.y, place.z - angles.y) * place.w);
}

// GOES-West's share at a place, where both satellites have data.
fn west(lon: f32, lat: f32) -> f32 {
    return 1.0 - smoothstep(WEST_ENDS.x, WEST_ENDS.y, seen(lon, lat, WEST_LON).x);
}

@fragment
fn clouds_fs(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let px = at.xy - view.slot.xy - view.slot.zw * 0.5;
    let m = view.center + px / view.scale;
    let lon = view.origin.x + m.x * 360.0;
    let lat = atan(sinh(view.origin.y - m.y * TAU));
    let a = sheet(false, view.kinds.x, view.first, px, lon, lat);
    let b = sheet(true, view.kinds.y, view.second, px, lon, lat);
    var value = max(a, b);
    if value < 0.0 { discard; }
    if a >= 2.0 && b >= 2.0 { value = mix(a, b, west(lon, lat)); }
    if value < 2.0 {
        let across = abs(fract((px.x + px.y + view.kinds.w) / view.kinds.z) - 0.5) * view.kinds.z / sqrt(2.0);
        let stripe = clamp(view.kinds.z * 0.07 + 0.5 - across, 0.0, 1.0);
        return output(vec4<f32>(view.ink.rgb, 0.05 + 0.13 * stripe));
    }
    let low = i32(floor(value));
    let c = mix(textureLoad(colors, vec2<i32>(low, 0), 0), textureLoad(colors, vec2<i32>(min(low + 1, 255), 0), 0), fract(value));
    if c.a < 0.004 { discard; }
    return output(c);
}
