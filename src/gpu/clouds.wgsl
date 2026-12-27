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
    // How far along the way to the next picture it is.
    share: f32,
    // How solid the clouds are, up to 1.
    solid: f32,
    // The stripes' colour.
    ink: vec4<f32>,
}
@group(0) @binding(0) var<uniform> view: View;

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
@group(1) @binding(0) var first_main: texture_2d<u32>;
@group(1) @binding(1) var first_tops: texture_2d<u32>;
@group(1) @binding(2) var first_tint: texture_2d<u32>;
@group(1) @binding(3) var second_main: texture_2d<u32>;
@group(1) @binding(4) var second_tops: texture_2d<u32>;
@group(1) @binding(5) var second_tint: texture_2d<u32>;
// A row for what the kind measures, one for infrared, and one that tints storm tops.
@group(1) @binding(6) var colors: texture_2d<f32>;
@group(1) @binding(7) var<uniform> placed: Placed;

// The next picture, in the same order, where the clouds are on their way to it.
@group(2) @binding(0) var next_first_main: texture_2d<u32>;
@group(2) @binding(1) var next_first_tops: texture_2d<u32>;
@group(2) @binding(2) var next_first_tint: texture_2d<u32>;
@group(2) @binding(3) var next_second_main: texture_2d<u32>;
@group(2) @binding(4) var next_second_tops: texture_2d<u32>;
@group(2) @binding(5) var next_second_tint: texture_2d<u32>;
@group(2) @binding(7) var<uniform> next_placed: Placed;

// How far each satellite's clouds went by then, on the axes its places have, and where that was measured.
struct Flowing {
    places: array<vec4<f32>, 2>,
    sizes: array<vec4<f32>, 2>,
}
@group(3) @binding(0) var first_moved: texture_2d<f32>;
@group(3) @binding(1) var second_moved: texture_2d<f32>;
@group(3) @binding(2) var<uniform> flowing: Flowing;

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
const LOWEST_SUN = 0.052;
// How far along the way one picture starts to give way to the next, and is gone. As in `satellite.rs`.
const FADES = vec2<f32>(0.3, 0.7);
// The last code of light and of temperature, as in `kind.rs`.
const LAST_LIGHT = 255.0;
const LAST_COLD = 4095.0;

fn corner(i: u32) -> vec4<f32> {
    let at = (view.slot.xy + view.slot.zw * vec2<f32>(f32(i & 1u), f32(i >> 1u))) / view.target_size * 2.0 - 1.0;
    return vec4<f32>(at.x, -at.y, 0.0, 1.0);
}

@vertex
fn clouds_vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    return corner(i);
}

@vertex
fn between_vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    return corner(i);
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

// The kind shows how cold the tops are here.
fn has_tops(day: f32) -> bool {
    return placed.kinds.z > 1.5 && (placed.kinds.z < 2.5 || day < 1.0);
}

fn share(code: f32, last: f32) -> f32 {
    return clamp((code - 2.0) / (last - 2.0), 0.0, 1.0);
}

// Where a satellite's three pictures lie. An array would do, but Direct3D's functions can't return one.
struct Places {
    main: vec4<f32>,
    tops: vec4<f32>,
    tint: vec4<f32>,
}

fn read(main: texture_2d<u32>, tops: texture_2d<u32>, tint: texture_2d<u32>, places: Places, spot: Spot, day: f32) -> Found {
    var found = nothing();
    if spot.kind < 0.5 { return found; }
    let drawn = placed.kinds.z;
    let place = places.main;
    let code = sample(main, cell(spot, place), pixels(spot, place));
    if code.z >= 2.0 { found.main = share(code.x, select(LAST_COLD, LAST_LIGHT, drawn > 0.5)); } else if code.z > 0.0 { found.main = -0.5; }
    if drawn > 2.5 && found.main >= 0.0 {
        let place = places.tint;
        let code = sample(tint, cell(spot, place), pixels(spot, place));
        if code.z >= 2.0 { found.tint = ((code.xy - 2.0) / 126.5 - 1.0) * 1.6; }
    }
    if has_tops(day) {
        let place = places.tops;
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

// A place on the screen.
struct Here {
    // From the slot's centre, in pixels, and from the vertices' origin, in Mercator units.
    px: vec2<f32>,
    m: vec2<f32>,
    lon: f32,
    lat: f32,
    // The way up, on the sun's axes.
    up: vec3<f32>,
    // GOES-West's share.
    west: f32,
}

fn placed_at(at: vec4<f32>) -> Here {
    var here: Here;
    here.px = at.xy - view.slot.xy - view.slot.zw * 0.5;
    here.m = view.center + here.px / view.scale;
    here.lon = view.origin.x + here.m.x * 360.0;
    here.lat = atan(sinh(view.origin.y - here.m.y * TAU));
    here.up = vec3<f32>(cos(here.lat) * cos(radians(here.lon)), cos(here.lat) * sin(radians(here.lon)), sin(here.lat));
    here.west = 0.0;
    if placed.kinds.y > 0.5 { here.west = 1.0 - smoothstep(WEST_ENDS.x, WEST_ENDS.y, seen(here.lon, here.lat, WEST_LON).x); }
    return here;
}

// How much of the picture is day's under a sun of some height, where there's infrared for the night.
fn day_at(sun: f32) -> f32 {
    return select(1.0, smoothstep(DUSK.x, DUSK.y, sun), placed.kinds.z > 1.5);
}

fn first_places() -> Places { return Places(placed.places[0], placed.places[1], placed.places[2]); }
fn second_places() -> Places { return Places(placed.places[3], placed.places[4], placed.places[5]); }
fn next_first_places() -> Places { return Places(next_placed.places[0], next_placed.places[1], next_placed.places[2]); }
fn next_second_places() -> Places { return Places(next_placed.places[3], next_placed.places[4], next_placed.places[5]); }

@fragment
fn clouds_fs(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let here = placed_at(at);
    let day = day_at(dot(here.up, placed.sun.xyz));
    // Where only one satellite's picture shows, the other's isn't read.
    var a = nothing();
    var b = nothing();
    if here.west < 1.0 { a = read_first(here, day); }
    if placed.kinds.y > 0.5 && (here.west > 0.0 || a.main < 0.0) {
        b = read_second(here, day);
        if here.west >= 1.0 && b.main < 0.0 { a = read_first(here, day); }
    }
    return painted(here, a, b, day);
}

fn read_first(here: Here, day: f32) -> Found {
    return read(first_main, first_tops, first_tint, first_places(), spot(placed.kinds.x, placed.places[0], here.m, here.lon, here.lat), day);
}

fn read_second(here: Here, day: f32) -> Found {
    return read(second_main, second_tops, second_tint, second_places(), spot(placed.kinds.y, placed.places[3], here.m, here.lon, here.lat), day);
}

// The clouds on their way from one picture to the next. Each is carried along with their movement, the first from where they
// were and the next back from where they'll be, and one gives way to the other.
@fragment
fn between_fs(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let here = placed_at(at);
    // Day and night move on as well.
    let suns = vec2<f32>(dot(here.up, placed.sun.xyz), dot(here.up, next_placed.sun.xyz));
    let sun = mix(suns.x, suns.y, view.share);
    let day = day_at(sun);
    var a = nothing();
    var b = nothing();
    if here.west < 1.0 { a = first_between(here, suns, day); }
    if placed.kinds.y > 0.5 && (here.west > 0.0 || a.main < 0.0) {
        b = second_between(here, suns, day);
        if here.west >= 1.0 && b.main < 0.0 { a = first_between(here, suns, day); }
    }
    if placed.kinds.z > 0.5 && sun < LOWEST_SUN {
        // One of the two may still have light here, or have it already.
        a.main = min(a.main, -0.5);
        b.main = min(b.main, -0.5);
    }
    return painted(here, a, b, day);
}

fn first_between(here: Here, suns: vec2<f32>, day: f32) -> Found {
    let place = spot(placed.kinds.x, placed.places[0], here.m, here.lon, here.lat);
    let moved = movement(first_moved, place, flowing.places[0], flowing.sizes[0].xy);
    let then = shifted(place, moved * -view.share);
    let soon = shifted(place, moved * (1.0 - view.share));
    // Where one of them has all there is to show, the other isn't read.
    if view.share <= FADES.x {
        let from = read(first_main, first_tops, first_tint, first_places(), then, day);
        if is_whole(from, day) { return from; }
        return faded(from, read(next_first_main, next_first_tops, next_first_tint, next_first_places(), soon, day), suns);
    }
    let to = read(next_first_main, next_first_tops, next_first_tint, next_first_places(), soon, day);
    if view.share >= FADES.y && is_whole(to, day) { return to; }
    return faded(read(first_main, first_tops, first_tint, first_places(), then, day), to, suns);
}

fn second_between(here: Here, suns: vec2<f32>, day: f32) -> Found {
    let place = spot(placed.kinds.y, placed.places[3], here.m, here.lon, here.lat);
    let moved = movement(second_moved, place, flowing.places[1], flowing.sizes[1].xy);
    let then = shifted(place, moved * -view.share);
    let soon = shifted(place, moved * (1.0 - view.share));
    // Where one of them has all there is to show, the other isn't read.
    if view.share <= FADES.x {
        let from = read(second_main, second_tops, second_tint, second_places(), then, day);
        if is_whole(from, day) { return from; }
        return faded(from, read(next_second_main, next_second_tops, next_second_tint, next_second_places(), soon, day), suns);
    }
    let to = read(next_second_main, next_second_tops, next_second_tint, next_second_places(), soon, day);
    if view.share >= FADES.y && is_whole(to, day) { return to; }
    return faded(read(second_main, second_tops, second_tint, second_places(), then, day), to, suns);
}

// It has everything that's drawn at a place.
fn is_whole(found: Found, day: f32) -> bool {
    return found.main >= 0.0 && (found.tops >= 0.0 || !has_tops(day));
}

fn shifted(spot: Spot, by: vec2<f32>) -> Spot {
    return Spot(spot.angles + by, spot.wide, spot.kind);
}

// How far the clouds at a spot go from one picture to the next, blended between the four nearest places it's known for.
fn movement(moved: texture_2d<f32>, spot: Spot, place: vec4<f32>, size: vec2<f32>) -> vec2<f32> {
    let count = vec2<i32>(textureDimensions(moved));
    let at = clamp(cell(spot, place) / size * vec2<f32>(count) - 0.5, vec2<f32>(0.0), vec2<f32>(count - 1));
    let low = vec2<i32>(at);
    let high = min(low + 1, count - 1);
    let f = fract(at);
    let top = mix(textureLoad(moved, low, 0).xy, textureLoad(moved, vec2<i32>(high.x, low.y), 0).xy, f.x);
    let bottom = mix(textureLoad(moved, vec2<i32>(low.x, high.y), 0).xy, textureLoad(moved, high, 0).xy, f.x);
    return mix(top, bottom, f.y);
}

// One picture giving way to the next. What only one of them has, it gives alone.
fn faded(from: Found, to: Found, suns: vec2<f32>) -> Found {
    var found = from;
    // Sunlight at the edge of night comes in and goes out softly.
    var light = vec2<f32>(1.0);
    if placed.kinds.z > 0.5 { light = smoothstep(vec2<f32>(LOWEST_SUN), vec2<f32>(LOWEST_SUN + 0.03), suns) + 0.001; }
    let share = smoothstep(FADES.x, FADES.y, view.share);
    let weights = light * vec2<f32>(1.0 - share, share);
    var next = weights.y / (weights.x + weights.y);
    if from.main < 0.0 || to.main < 0.0 { next = select(0.0, 1.0, to.main > from.main); }
    found.main = mix(from.main, to.main, next);
    found.tint = mix(from.tint, to.tint, next);
    if from.tops < 0.0 || to.tops < 0.0 { found.tops = max(from.tops, to.tops); } else { found.tops = mix(from.tops, to.tops, share); }
    return found;
}

fn painted(here: Here, a: Found, b: Found, day: f32) -> vec4<f32> {
    let drawn = placed.kinds.z;
    let west = here.west;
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
        let across = abs(fract((here.px.x + here.px.y + view.stripes.y) / view.stripes.x) - 0.5) * view.stripes.x / sqrt(2.0);
        let stripe = clamp(view.stripes.x * 0.07 + 0.5 - across, 0.0, 1.0);
        return output(vec4<f32>(view.ink.rgb, 0.05 + 0.13 * stripe));
    }
    if c.a < 0.004 { discard; }
    return output(vec4<f32>(c.rgb, c.a * view.solid));
}
