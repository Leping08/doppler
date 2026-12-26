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
    // How far apart the stripes are over dark ground, and how far along them the slot's centre is.
    stripes: vec2<f32>,
    spare: vec2<f32>,
    // The stripes' colour.
    ink: vec4<f32>,
}
var<immediate> view: View;

// Three sheets from each of two satellites: what the kind measures, infrared, and tints.
struct Placed {
    // One as a satellite sees it: the satellite's longitude, the angles at its north-west corner, and
    // pixels per radian. One laid out on the map: its north-west corner, from the vertices' origin, and
    // columns and rows per Mercator unit.
    places: array<vec4<f32>, 6>,
    // What each satellite's sheets are: 0 for none, 1 for a satellite's, 2 for the map's. Then how the
    // kind is drawn: 0 by its colours alone, 1 by sunlight, 2 as storm tops, 3 in true colour.
    kinds: vec4<f32>,
    // The way to the sun, on axes from the Earth's centre towards 0 east, 90 east and the north pole.
    sun: vec4<f32>,
}

// A code for each pixel: 0 for no data, 1 for too dark, and measurements from 2 up.
@group(0) @binding(0) var first_main: texture_2d<u32>;
@group(0) @binding(1) var first_tops: texture_2d<u32>;
@group(0) @binding(2) var first_tint: texture_2d<u32>;
@group(0) @binding(3) var second_main: texture_2d<u32>;
@group(0) @binding(4) var second_tops: texture_2d<u32>;
@group(0) @binding(5) var second_tint: texture_2d<u32>;
// A row for what the kind measures, one for infrared, and one that tints storm tops.
@group(0) @binding(6) var colors: texture_2d<f32>;
@group(0) @binding(7) var<uniform> placed: Placed;

const TAU = 6.283185307;
// The Earth's radius at the equator and the poles, and the satellites' distance from its centre, in
// equatorial radii.
const POLE = 0.9966471894;
const ORBIT = 6.6107327;
// The lowest a satellite may be in the sky, and where GOES-West takes over. As in `goes.rs`.
const LOWEST = 0.17;
const WEST_ENDS = vec2<f32>(0.058, 0.066);
const WEST_LON = -137.0;
// The sun's heights between which day gives way to night. As in `sunlight.rs`.
const DUSK = vec2<f32>(0.056, 0.13);
// The last code of light and of temperature, as in `kind.rs`.
const LAST_LIGHT = 255.0;
const LAST_COLD = 4095.0;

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

// Weights of four neighbours: Mitchell and Netravali's curve. It blurs so little that no detail is lost,
// and unlike sharper ones it leaves no blocks, rings or diamonds when a pixel is spread over many.
fn weights(t: f32) -> vec4<f32> {
    let u = 1.0 - t;
    let far = vec2<f32>(t, u) + 1.0;
    let near = vec2<f32>(t, u);
    let outer = ((-7.0 / 18.0 * far + 2.0) * far - 10.0 / 3.0) * far + 16.0 / 9.0;
    let inner = (7.0 / 6.0 * near - 2.0) * near * near + 8.0 / 9.0;
    return vec4<f32>(outer.x, inner.x, inner.y, outer.y);
}

// A sheet's two codes at a place in it, counted in its full pixels from its corner, from one of its sizes.
// Then what's there: 0 for no data, 1 for too dark, 2 for a measurement.
fn smooth_at(sheet: texture_2d<u32>, p: vec2<f32>, level: i32) -> vec3<f32> {
    let size = vec2<i32>(textureDimensions(sheet, level));
    let q = p / f32(1u << u32(level));
    // The edges of night and of the data stay sharp: past them nothing is known.
    let nearest = textureLoad(sheet, clamp(vec2<i32>(q), vec2<i32>(0), size - 1), level).rg;
    if nearest.r < 2u { return vec3<f32>(0.0, 0.0, f32(nearest.r)); }
    let corner = floor(q - 0.5);
    let f = q - 0.5 - corner;
    let across = weights(f.x);
    let down = weights(f.y);
    var sum = vec2<f32>(0.0);
    var weight = 0.0;
    for (var i = 0; i < 16; i++) {
        let step = vec2<i32>(i & 3, i >> 2);
        let near = textureLoad(sheet, clamp(vec2<i32>(corner) + step - 1, vec2<i32>(0), size - 1), level).rg;
        if near.r < 2u { continue; }
        let w = across[step.x] * down[step.y];
        sum += vec2<f32>(near) * w;
        weight += w;
    }
    if weight < 0.3 { return vec3<f32>(vec2<f32>(nearest), 2.0); }
    return vec3<f32>(max(sum / weight, vec2<f32>(2.0)), 2.0);
}

// The same, from the sizes that suit how many of its pixels go across one of the screen's.
fn sample(sheet: texture_2d<u32>, p: vec2<f32>, pixels: f32) -> vec3<f32> {
    if any(p < vec2<f32>(0.0)) || any(p >= vec2<f32>(textureDimensions(sheet))) { return vec3<f32>(0.0); }
    let level = clamp(log2(max(pixels, 1.0)), 0.0, f32(textureNumLevels(sheet)) - 1.0);
    let low = i32(level);
    let fine = smooth_at(sheet, p, low);
    if fract(level) < 0.02 || fine.z < 2.0 { return fine; }
    let coarse = smooth_at(sheet, p, low + 1);
    if coarse.z < 2.0 { return fine; }
    return mix(fine, coarse, fract(level));
}

// Where a place is in a satellite's sheet: pixels from its corner, and how many go across one of the
// screen's.
struct Spot {
    angles: vec2<f32>,
    // Radians, or Mercator units, across a pixel of the screen.
    wide: f32,
    kind: f32,
}

fn spot(kind: f32, place: vec4<f32>, m: vec2<f32>, lon: f32, lat: f32) -> Spot {
    if kind > 1.5 { return Spot(m, 1.0 / view.scale, kind); }
    let angles = seen(lon, lat, place.x);
    // A little north and a little east, a pixel away. The satellite sees the north from the side.
    let east = TAU / view.scale;
    let north = seen(lon, lat + east * cos(lat), place.x);
    let side = seen(lon + degrees(east), lat, place.x);
    let wide = sqrt(length(north.xy - angles.xy) * length(side.xy - angles.xy));
    return Spot(angles.xy, wide, select(0.0, kind, angles.z > LOWEST));
}

fn cell(spot: Spot, place: vec4<f32>) -> vec2<f32> {
    if spot.kind > 1.5 { return (spot.angles - place.xy) * place.zw; }
    return vec2<f32>(spot.angles.x - place.y, place.z - spot.angles.y) * place.w;
}

fn pixels(spot: Spot, place: vec4<f32>) -> f32 {
    return spot.wide * select(place.w, place.z, spot.kind > 1.5);
}

// What one satellite has at a place, as shares of the way along each scale. Below 0 is nothing there.
struct Found {
    // -1 for no data, and -0.5 for too dark.
    main: f32,
    tops: f32,
    tint: vec2<f32>,
}

fn nothing() -> Found {
    return Found(-1.0, -1.0, vec2<f32>(0.0));
}

fn share(code: f32, last: f32) -> f32 {
    return clamp((code - 2.0) / (last - 2.0), 0.0, 1.0);
}

fn read(main: texture_2d<u32>, tops: texture_2d<u32>, tint: texture_2d<u32>, first: i32, spot: Spot, day: f32) -> Found {
    var found = nothing();
    if spot.kind < 0.5 { return found; }
    let drawn = placed.kinds.z;
    let place = placed.places[first];
    let code = sample(main, cell(spot, place), pixels(spot, place));
    if code.z >= 2.0 { found.main = share(code.x, select(LAST_COLD, LAST_LIGHT, drawn > 0.5)); } else if code.z > 0.0 { found.main = -0.5; }
    if drawn > 2.5 && found.main >= 0.0 {
        let place = placed.places[first + 2];
        let code = sample(tint, cell(spot, place), pixels(spot, place));
        if code.z >= 2.0 { found.tint = ((code.xy - 2.0) / 126.5 - 1.0) * 1.6; }
    }
    if drawn > 1.5 && (drawn < 2.5 || day < 1.0) {
        let place = placed.places[first + 1];
        let code = sample(tops, cell(spot, place), pixels(spot, place));
        if code.z >= 2.0 { found.tops = share(code.x, LAST_COLD); }
    }
    return found;
}

// Between two satellites, a measurement wins over darkness, and that over nothing.
fn both(a: f32, b: f32, west: f32) -> f32 {
    if a >= 0.0 && b >= 0.0 { return mix(a, b, west); }
    return max(a, b);
}

fn color(row: i32, along: f32) -> vec4<f32> {
    let size = i32(textureDimensions(colors).x);
    let at = clamp(along, 0.0, 1.0) * f32(size - 1);
    let low = min(i32(at), size - 2);
    return mix(textureLoad(colors, vec2<i32>(low, row), 0), textureLoad(colors, vec2<i32>(low + 1, row), 0), at - f32(low));
}

// Radar owns the vivid colours, so a picture's are held to less.
fn quiet(c: vec3<f32>) -> vec3<f32> {
    const MOST = 0.27;
    let low = min(c.r, min(c.g, c.b));
    let high = max(c.r, max(c.g, c.b));
    let grey = dot(c, vec3<f32>(0.3, 0.59, 0.11));
    return grey + (c - grey) * min(1.0, MOST / max(high - low, 0.001));
}

fn true_color(red_share: f32, tint: vec2<f32>) -> vec4<f32> {
    // As in `kind.rs` and `goes.rs`.
    const MOST_ROOT = 1.1;
    const LITTLE = 0.02;
    let root = red_share * MOST_ROOT;
    let red = root * root;
    let green = max((red + LITTLE) * exp(tint.x) - LITTLE, 0.0);
    let blue = max((red + LITTLE) * exp(tint.y) - LITTLE, 0.0);
    let r = color(0, red_share);
    return vec4<f32>(quiet(vec3<f32>(r.r, color(0, sqrt(green) / MOST_ROOT).g, color(0, sqrt(blue) / MOST_ROOT).b)), r.a);
}

@fragment
fn clouds_fs(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let px = at.xy - view.slot.xy - view.slot.zw * 0.5;
    let m = view.center + px / view.scale;
    let lon = view.origin.x + m.x * 360.0;
    let lat = atan(sinh(view.origin.y - m.y * TAU));
    let drawn = placed.kinds.z;
    // How much of the picture is day's, where there's infrared for the night.
    let up = vec3<f32>(cos(lat) * cos(radians(lon)), cos(lat) * sin(radians(lon)), sin(lat));
    let day = select(1.0, smoothstep(DUSK.x, DUSK.y, dot(up, placed.sun.xyz)), drawn > 1.5);

    // Where only one satellite's picture shows, the other's isn't read.
    var west = 0.0;
    if placed.kinds.y > 0.5 { west = 1.0 - smoothstep(WEST_ENDS.x, WEST_ENDS.y, seen(lon, lat, WEST_LON).x); }
    var a = nothing();
    var b = nothing();
    if west < 1.0 { a = read(first_main, first_tops, first_tint, 0, spot(placed.kinds.x, placed.places[0], m, lon, lat), day); }
    if placed.kinds.y > 0.5 && (west > 0.0 || a.main < 0.0) {
        b = read(second_main, second_tops, second_tint, 3, spot(placed.kinds.y, placed.places[3], m, lon, lat), day);
        if west >= 1.0 && b.main < 0.0 { a = read(first_main, first_tops, first_tint, 0, spot(placed.kinds.x, placed.places[0], m, lon, lat), day); }
    }
    let main = both(a.main, b.main, west);
    let tops = both(a.tops, b.tops, west);
    if main < -0.75 && tops < 0.0 { discard; }

    var c = vec4<f32>(0.0);
    if main >= 0.0 {
        c = color(0, main);
        if drawn > 2.5 {
            let tint = mix(a.tint, b.tint, select(west, select(0.0, 1.0, a.main < 0.0), a.main < 0.0 || b.main < 0.0));
            c = true_color(main, tint);
        } else if drawn > 1.5 && tops >= 0.0 {
            // The colour says how cold a top is, and the light and shade on it are the sun's.
            let hue = color(2, tops);
            let light = dot(c.rgb, vec3<f32>(0.3, 0.59, 0.11));
            c = vec4<f32>(mix(c.rgb, hue.rgb * clamp(light * 1.25 - 0.06, 0.0, 1.0), hue.a), c.a);
        }
    }
    if drawn > 1.5 && tops >= 0.0 && (day < 1.0 || main < 0.0) {
        c = mix(color(1, tops), c, select(day, 0.0, main < 0.0));
    } else if main < 0.0 {
        let across = abs(fract((px.x + px.y + view.stripes.y) / view.stripes.x) - 0.5) * view.stripes.x / sqrt(2.0);
        let stripe = clamp(view.stripes.x * 0.07 + 0.5 - across, 0.0, 1.0);
        return output(vec4<f32>(view.ink.rgb, 0.05 + 0.13 * stripe));
    }
    if c.a < 0.004 { discard; }
    return output(c);
}
