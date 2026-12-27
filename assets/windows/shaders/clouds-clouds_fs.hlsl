#pragma pack_matrix(row_major)

uint2 _rune_tex_dims_2d(Texture2D<float4> t) { uint w, h; t.GetDimensions(w, h); return uint2(w, h); }
uint2 _rune_tex_dims_2d(TextureCube<float4> t) { uint w, h; t.GetDimensions(w, h); return uint2(w, h); }
uint2 _rune_tex_dims_2d(RWTexture2D<float4> t) { uint w, h; t.GetDimensions(w, h); return uint2(w, h); }
uint2 _rune_tex_dims_2d(Texture2DArray<float4> t) { uint w, h, n; t.GetDimensions(w, h, n); return uint2(w, h); }
uint2 _rune_tex_dims_2d(TextureCubeArray<float4> t) { uint w, h, n; t.GetDimensions(w, h, n); return uint2(w, h); }
uint2 _rune_tex_dims_2d(Texture2DMS<float4> t) { uint w, h, n; t.GetDimensions(w, h, n); return uint2(w, h); }
uint2 _rune_tex_dims_2d_lod(Texture2D<float4> t, uint l) { uint w, h, n; t.GetDimensions(l, w, h, n); return uint2(w, h); }
uint2 _rune_tex_dims_2d_lod(TextureCube<float4> t, uint l) { uint w, h, n; t.GetDimensions(l, w, h, n); return uint2(w, h); }
uint2 _rune_tex_dims_2d_lod(Texture2DArray<float4> t, uint l) { uint w, h, c, n; t.GetDimensions(l, w, h, c, n); return uint2(w, h); }
uint2 _rune_tex_dims_2d_lod(TextureCubeArray<float4> t, uint l) { uint w, h, c, n; t.GetDimensions(l, w, h, c, n); return uint2(w, h); }
uint3 _rune_tex_dims_3d(Texture3D<float4> t) { uint w, h, d; t.GetDimensions(w, h, d); return uint3(w, h, d); }
uint3 _rune_tex_dims_3d_lod(Texture3D<float4> t, uint l) { uint w, h, d, n; t.GetDimensions(l, w, h, d, n); return uint3(w, h, d); }
uint2 _rune_tex_dims_2d(Texture2D<uint4> t) { uint w, h; t.GetDimensions(w, h); return uint2(w, h); }
uint2 _rune_tex_dims_2d(TextureCube<uint4> t) { uint w, h; t.GetDimensions(w, h); return uint2(w, h); }
uint2 _rune_tex_dims_2d(RWTexture2D<uint4> t) { uint w, h; t.GetDimensions(w, h); return uint2(w, h); }
uint2 _rune_tex_dims_2d(Texture2DArray<uint4> t) { uint w, h, n; t.GetDimensions(w, h, n); return uint2(w, h); }
uint2 _rune_tex_dims_2d(TextureCubeArray<uint4> t) { uint w, h, n; t.GetDimensions(w, h, n); return uint2(w, h); }
uint2 _rune_tex_dims_2d(Texture2DMS<uint4> t) { uint w, h, n; t.GetDimensions(w, h, n); return uint2(w, h); }
uint2 _rune_tex_dims_2d_lod(Texture2D<uint4> t, uint l) { uint w, h, n; t.GetDimensions(l, w, h, n); return uint2(w, h); }
uint2 _rune_tex_dims_2d_lod(TextureCube<uint4> t, uint l) { uint w, h, n; t.GetDimensions(l, w, h, n); return uint2(w, h); }
uint2 _rune_tex_dims_2d_lod(Texture2DArray<uint4> t, uint l) { uint w, h, c, n; t.GetDimensions(l, w, h, c, n); return uint2(w, h); }
uint2 _rune_tex_dims_2d_lod(TextureCubeArray<uint4> t, uint l) { uint w, h, c, n; t.GetDimensions(l, w, h, c, n); return uint2(w, h); }
uint3 _rune_tex_dims_3d(Texture3D<uint4> t) { uint w, h, d; t.GetDimensions(w, h, d); return uint3(w, h, d); }
uint3 _rune_tex_dims_3d_lod(Texture3D<uint4> t, uint l) { uint w, h, d, n; t.GetDimensions(l, w, h, d, n); return uint3(w, h, d); }
uint2 _rune_tex_dims_2d(Texture2D<int4> t) { uint w, h; t.GetDimensions(w, h); return uint2(w, h); }
uint2 _rune_tex_dims_2d(TextureCube<int4> t) { uint w, h; t.GetDimensions(w, h); return uint2(w, h); }
uint2 _rune_tex_dims_2d(RWTexture2D<int4> t) { uint w, h; t.GetDimensions(w, h); return uint2(w, h); }
uint2 _rune_tex_dims_2d(Texture2DArray<int4> t) { uint w, h, n; t.GetDimensions(w, h, n); return uint2(w, h); }
uint2 _rune_tex_dims_2d(TextureCubeArray<int4> t) { uint w, h, n; t.GetDimensions(w, h, n); return uint2(w, h); }
uint2 _rune_tex_dims_2d(Texture2DMS<int4> t) { uint w, h, n; t.GetDimensions(w, h, n); return uint2(w, h); }
uint2 _rune_tex_dims_2d_lod(Texture2D<int4> t, uint l) { uint w, h, n; t.GetDimensions(l, w, h, n); return uint2(w, h); }
uint2 _rune_tex_dims_2d_lod(TextureCube<int4> t, uint l) { uint w, h, n; t.GetDimensions(l, w, h, n); return uint2(w, h); }
uint2 _rune_tex_dims_2d_lod(Texture2DArray<int4> t, uint l) { uint w, h, c, n; t.GetDimensions(l, w, h, c, n); return uint2(w, h); }
uint2 _rune_tex_dims_2d_lod(TextureCubeArray<int4> t, uint l) { uint w, h, c, n; t.GetDimensions(l, w, h, c, n); return uint2(w, h); }
uint3 _rune_tex_dims_3d(Texture3D<int4> t) { uint w, h, d; t.GetDimensions(w, h, d); return uint3(w, h, d); }
uint3 _rune_tex_dims_3d_lod(Texture3D<int4> t, uint l) { uint w, h, d, n; t.GetDimensions(l, w, h, d, n); return uint3(w, h, d); }
uint2 _rune_tex_dims_2d(Texture2D<float> t) { uint w, h; t.GetDimensions(w, h); return uint2(w, h); }
uint2 _rune_tex_dims_2d(TextureCube<float> t) { uint w, h; t.GetDimensions(w, h); return uint2(w, h); }
uint2 _rune_tex_dims_2d(RWTexture2D<float> t) { uint w, h; t.GetDimensions(w, h); return uint2(w, h); }
uint2 _rune_tex_dims_2d(Texture2DArray<float> t) { uint w, h, n; t.GetDimensions(w, h, n); return uint2(w, h); }
uint2 _rune_tex_dims_2d(TextureCubeArray<float> t) { uint w, h, n; t.GetDimensions(w, h, n); return uint2(w, h); }
uint2 _rune_tex_dims_2d(Texture2DMS<float> t) { uint w, h, n; t.GetDimensions(w, h, n); return uint2(w, h); }
uint2 _rune_tex_dims_2d_lod(Texture2D<float> t, uint l) { uint w, h, n; t.GetDimensions(l, w, h, n); return uint2(w, h); }
uint2 _rune_tex_dims_2d_lod(TextureCube<float> t, uint l) { uint w, h, n; t.GetDimensions(l, w, h, n); return uint2(w, h); }
uint2 _rune_tex_dims_2d_lod(Texture2DArray<float> t, uint l) { uint w, h, c, n; t.GetDimensions(l, w, h, c, n); return uint2(w, h); }
uint2 _rune_tex_dims_2d_lod(TextureCubeArray<float> t, uint l) { uint w, h, c, n; t.GetDimensions(l, w, h, c, n); return uint2(w, h); }
uint3 _rune_tex_dims_3d(Texture3D<float> t) { uint w, h, d; t.GetDimensions(w, h, d); return uint3(w, h, d); }
uint3 _rune_tex_dims_3d_lod(Texture3D<float> t, uint l) { uint w, h, d, n; t.GetDimensions(l, w, h, d, n); return uint3(w, h, d); }
uint _rune_tex_num_levels(Texture2D<float4> t) { uint w, h, n; t.GetDimensions(0u, w, h, n); return n; }
uint _rune_tex_num_levels(TextureCube<float4> t) { uint w, h, n; t.GetDimensions(0u, w, h, n); return n; }
uint _rune_tex_num_levels(Texture2DArray<float4> t) { uint w, h, c, n; t.GetDimensions(0u, w, h, c, n); return n; }
uint _rune_tex_num_levels(TextureCubeArray<float4> t) { uint w, h, c, n; t.GetDimensions(0u, w, h, c, n); return n; }
uint _rune_tex_num_levels(Texture3D<float4> t) { uint w, h, c, n; t.GetDimensions(0u, w, h, c, n); return n; }
uint _rune_tex_num_levels(Texture2D<uint4> t) { uint w, h, n; t.GetDimensions(0u, w, h, n); return n; }
uint _rune_tex_num_levels(TextureCube<uint4> t) { uint w, h, n; t.GetDimensions(0u, w, h, n); return n; }
uint _rune_tex_num_levels(Texture2DArray<uint4> t) { uint w, h, c, n; t.GetDimensions(0u, w, h, c, n); return n; }
uint _rune_tex_num_levels(TextureCubeArray<uint4> t) { uint w, h, c, n; t.GetDimensions(0u, w, h, c, n); return n; }
uint _rune_tex_num_levels(Texture3D<uint4> t) { uint w, h, c, n; t.GetDimensions(0u, w, h, c, n); return n; }
uint _rune_tex_num_levels(Texture2D<int4> t) { uint w, h, n; t.GetDimensions(0u, w, h, n); return n; }
uint _rune_tex_num_levels(TextureCube<int4> t) { uint w, h, n; t.GetDimensions(0u, w, h, n); return n; }
uint _rune_tex_num_levels(Texture2DArray<int4> t) { uint w, h, c, n; t.GetDimensions(0u, w, h, c, n); return n; }
uint _rune_tex_num_levels(TextureCubeArray<int4> t) { uint w, h, c, n; t.GetDimensions(0u, w, h, c, n); return n; }
uint _rune_tex_num_levels(Texture3D<int4> t) { uint w, h, c, n; t.GetDimensions(0u, w, h, c, n); return n; }
uint _rune_tex_num_levels(Texture2D<float> t) { uint w, h, n; t.GetDimensions(0u, w, h, n); return n; }
uint _rune_tex_num_levels(TextureCube<float> t) { uint w, h, n; t.GetDimensions(0u, w, h, n); return n; }
uint _rune_tex_num_levels(Texture2DArray<float> t) { uint w, h, c, n; t.GetDimensions(0u, w, h, c, n); return n; }
uint _rune_tex_num_levels(TextureCubeArray<float> t) { uint w, h, c, n; t.GetDimensions(0u, w, h, c, n); return n; }
uint _rune_tex_num_levels(Texture3D<float> t) { uint w, h, c, n; t.GetDimensions(0u, w, h, c, n); return n; }

int _rune_div_int(int a, int b) { return a / (((b == (int)0) || ((a == (int)(-2147483647 - 1)) && (b == (int)(-1)))) ? (int)1 : b); }
uint _rune_div_uint(uint a, uint b) { return a / ((b == (uint)0u) ? (uint)1u : b); }
int2 _rune_div_int(int2 a, int2 b) { return a / (((b == (int2)0) || ((a == (int2)(-2147483647 - 1)) && (b == (int2)(-1)))) ? (int2)1 : b); }
uint2 _rune_div_uint(uint2 a, uint2 b) { return a / ((b == (uint2)0u) ? (uint2)1u : b); }
int3 _rune_div_int(int3 a, int3 b) { return a / (((b == (int3)0) || ((a == (int3)(-2147483647 - 1)) && (b == (int3)(-1)))) ? (int3)1 : b); }
uint3 _rune_div_uint(uint3 a, uint3 b) { return a / ((b == (uint3)0u) ? (uint3)1u : b); }
int4 _rune_div_int(int4 a, int4 b) { return a / (((b == (int4)0) || ((a == (int4)(-2147483647 - 1)) && (b == (int4)(-1)))) ? (int4)1 : b); }
uint4 _rune_div_uint(uint4 a, uint4 b) { return a / ((b == (uint4)0u) ? (uint4)1u : b); }

static const float TAU = 6.283185307;
static const float POLE = 0.9966471894;
static const float ORBIT = 6.6107327;
static const float LOWEST = 0.17;
static const float2 WEST_ENDS = float2(0.058, 0.066);
static const float WEST_LON = (-137.0);
static const float2 DUSK = float2(0.056, 0.13);
static const float LOWEST_SUN = 0.052;
static const float2 FADES = float2(0.3, 0.7);
static const float LAST_LIGHT = 255.0;
static const float LAST_COLD = 4095.0;

struct View {
    float2 center;
    float scale;
    float encoded;
    float4 slot;
    float2 target_size;
    float2 origin;
    float2 stripes;
    float share;
    float solid;
    float4 ink;
};
View _ctor_View(float2 _a0, float _a1, float _a2, float4 _a3, float2 _a4, float2 _a5, float2 _a6, float _a7, float _a8, float4 _a9) {
    View _r = (View)0;
    _r.center = _a0;
    _r.scale = _a1;
    _r.encoded = _a2;
    _r.slot = _a3;
    _r.target_size = _a4;
    _r.origin = _a5;
    _r.stripes = _a6;
    _r.share = _a7;
    _r.solid = _a8;
    _r.ink = _a9;
    return _r;
}

struct Placed {
    float4 places[6];
    float4 kinds;
    float4 sun;
};

struct Flowing {
    float4 places[2];
    float4 sizes[2];
};

struct Spot {
    float2 angles;
    float wide;
    float kind;
};
Spot _ctor_Spot(float2 _a0, float _a1, float _a2) {
    Spot _r = (Spot)0;
    _r.angles = _a0;
    _r.wide = _a1;
    _r.kind = _a2;
    return _r;
}

struct Found {
    float main;
    float tops;
    float2 tint;
};
Found _ctor_Found(float _a0, float _a1, float2 _a2) {
    Found _r = (Found)0;
    _r.main = _a0;
    _r.tops = _a1;
    _r.tint = _a2;
    return _r;
}

struct Places {
    float4 main;
    float4 tops;
    float4 tint;
};
Places _ctor_Places(float4 _a0, float4 _a1, float4 _a2) {
    Places _r = (Places)0;
    _r.main = _a0;
    _r.tops = _a1;
    _r.tint = _a2;
    return _r;
}

struct Here {
    float2 px;
    float2 m;
    float lon;
    float lat;
    float3 up;
    float west;
};
Here _ctor_Here(float2 _a0, float2 _a1, float _a2, float _a3, float3 _a4, float _a5) {
    Here _r = (Here)0;
    _r.px = _a0;
    _r.m = _a1;
    _r.lon = _a2;
    _r.lat = _a3;
    _r.up = _a4;
    _r.west = _a5;
    return _r;
}

cbuffer _U_view : register(b0, space0) { View view; };
Texture2D<uint4> first_main : register(t0, space0);
Texture2D<uint4> first_tops : register(t1, space0);
Texture2D<uint4> first_tint : register(t2, space0);
Texture2D<uint4> second_main : register(t3, space0);
Texture2D<uint4> second_tops : register(t4, space0);
Texture2D<uint4> second_tint : register(t5, space0);
Texture2D<float4> colors : register(t6, space0);
cbuffer _U_placed : register(b1, space0) { Placed placed; };

float4 output(float4 c) {
    const float3 low = (c.rgb / 12.92);
    const float3 high = pow(((c.rgb + 0.055) / 1.055), ((float3)(2.4)));
    return float4((((view.encoded > 0.5)) ? (c.rgb) : ((((c.rgb <= ((float3)(0.04045)))) ? (low) : (high)))), c.a);
}

float3 seen(float lon, float lat, float above) {
    const float east = radians((lon - above));
    const float inner = atan(((POLE * POLE) * tan(lat)));
    const float radius = (POLE / sqrt((1.0 - (((1.0 - (POLE * POLE)) * cos(inner)) * cos(inner)))));
    const float x = (ORBIT - ((radius * cos(inner)) * cos(east)));
    const float y = ((radius * cos(inner)) * sin(east));
    const float z = (radius * sin(inner));
    const float away = sqrt((((x * x) + (y * y)) + (z * z)));
    const float up = (((((x * cos(lat)) * cos(east)) - ((y * cos(lat)) * sin(east))) - (z * sin(lat))) / away);
    return float3(asin((y / away)), atan((z / x)), up);
}

float4 weights(float t) {
    const float u = (1.0 - t);
    const float2 far = (float2(t, u) + 1.0);
    const float2 near = float2(t, u);
    const float2 outer = ((((((((-7.0) / 18.0) * far) + 2.0) * far) - (10.0 / 3.0)) * far) + (16.0 / 9.0));
    const float2 inner = ((((((7.0 / 6.0) * near) - 2.0) * near) * near) + (8.0 / 9.0));
    return float4(outer.x, inner.x, inner.y, outer.y);
}

float3 smooth_at(Texture2D<uint4> sheet, float2 p, int level) {
    const int2 size = ((int2)(_rune_tex_dims_2d_lod(sheet, (uint)(level))));
    const float2 q = (p / ((float)((1u << ((((uint)(level))) & 31u)))));
    const uint2 nearest = sheet.Load(int3(clamp(((int2)(q)), ((int2)(0)), (size - 1)), (int)(level))).rg;
    if ((nearest.r < 2u)) {
        return float3(0.0, 0.0, ((float)(nearest.r)));
    }
    const float2 corner = floor((q - 0.5));
    const float2 f = ((q - 0.5) - corner);
    const float4 across = weights(f.x);
    const float4 down = weights(f.y);
    float2 sum = ((float2)(0.0));
    float weight = 0.0;
    for (int i = 0; (i < 16); i++) {
        const int2 step = int2((i & 3), (i >> ((2) & 31u)));
        const uint2 near = sheet.Load(int3(clamp(((((int2)(corner)) + step) - 1), ((int2)(0)), (size - 1)), (int)(level))).rg;
        if ((near.r < 2u)) {
            continue;
        }
        const float w = (across[step.x] * down[step.y]);
        sum += (((float2)(near)) * w);
        weight += w;
    }
    if ((weight < 0.3)) {
        return float3(((float2)(nearest)), 2.0);
    }
    return float3(max((sum / weight), ((float2)(2.0))), 2.0);
}

float3 _r_sample(Texture2D<uint4> sheet, float2 p, float pixels) {
    bool _rune_sc_0 = any((p < ((float2)(0.0)))); if (!_rune_sc_0) { _rune_sc_0 = any((p >= ((float2)(_rune_tex_dims_2d(sheet))))); }
    if (_rune_sc_0) {
        return ((float3)(0.0));
    }
    const float level = clamp(log2(max(pixels, 1.0)), 0.0, (((float)(_rune_tex_num_levels(sheet))) - 1.0));
    const int low = ((int)(level));
    const float3 fine = smooth_at(sheet, p, low);
    if (((frac(level) < 0.02) || (fine.z < 2.0))) {
        return fine;
    }
    const float3 coarse = smooth_at(sheet, p, (low + 1));
    if ((coarse.z < 2.0)) {
        return fine;
    }
    return lerp(fine, coarse, frac(level));
}

Spot spot(float kind, float4 place, float2 m, float lon, float lat) {
    if ((kind > 1.5)) {
        return _ctor_Spot(m, (1.0 / view.scale), kind);
    }
    const float3 angles = seen(lon, lat, place.x);
    const float east = (TAU / view.scale);
    const float3 north = seen(lon, (lat + (east * cos(lat))), place.x);
    const float3 side = seen((lon + degrees(east)), lat, place.x);
    const float wide = sqrt((length((north.xy - angles.xy)) * length((side.xy - angles.xy))));
    return _ctor_Spot(angles.xy, wide, (((angles.z > LOWEST)) ? (kind) : (0.0)));
}

float2 cell(Spot spot, float4 place) {
    if ((spot.kind > 1.5)) {
        return ((spot.angles - place.xy) * place.zw);
    }
    return (float2((spot.angles.x - place.y), (place.z - spot.angles.y)) * place.w);
}

float pixels(Spot spot, float4 place) {
    return (spot.wide * (((spot.kind > 1.5)) ? (place.z) : (place.w)));
}

Found nothing() {
    return _ctor_Found((-1.0), (-1.0), ((float2)(0.0)));
}

bool has_tops(float day) {
    return ((placed.kinds.z > 1.5) && ((placed.kinds.z < 2.5) || (day < 1.0)));
}

float share(float code, float last) {
    return clamp(((code - 2.0) / (last - 2.0)), 0.0, 1.0);
}

Found read(Texture2D<uint4> main, Texture2D<uint4> tops, Texture2D<uint4> tint, Places places, Spot spot, float day) {
    Found found = nothing();
    if ((spot.kind < 0.5)) {
        return found;
    }
    const float drawn = placed.kinds.z;
    const float4 place = places.main;
    const float3 code = _r_sample(main, cell(spot, place), pixels(spot, place));
    if ((code.z >= 2.0)) {
        found.main = share(code.x, (((drawn > 0.5)) ? (LAST_LIGHT) : (LAST_COLD)));
    } else {
        if ((code.z > 0.0)) {
            found.main = (-0.5);
        }
    }
    if (((drawn > 2.5) && (found.main >= 0.0))) {
        const float4 _rune_loc_place_0 = places.tint;
        const float3 _rune_loc_code_1 = _r_sample(tint, cell(spot, _rune_loc_place_0), pixels(spot, _rune_loc_place_0));
        if ((_rune_loc_code_1.z >= 2.0)) {
            found.tint = ((((_rune_loc_code_1.xy - 2.0) / 126.5) - 1.0) * 1.6);
        }
    }
    if (has_tops(day)) {
        const float4 _rune_loc_place_2 = places.tops;
        const float3 _rune_loc_code_3 = _r_sample(tops, cell(spot, _rune_loc_place_2), pixels(spot, _rune_loc_place_2));
        if ((_rune_loc_code_3.z >= 2.0)) {
            found.tops = share(_rune_loc_code_3.x, LAST_COLD);
        }
    }
    return found;
}

float both(float a, float b, float west) {
    if (((a >= 0.0) && (b >= 0.0))) {
        return lerp(a, b, west);
    }
    return max(a, b);
}

float4 color(int row, float along) {
    const int size = ((int)(_rune_tex_dims_2d(colors).x));
    const float at = (clamp(along, 0.0, 1.0) * ((float)((size - 1))));
    const int low = min(((int)(at)), (size - 2));
    return lerp(colors.Load(int3(int2(low, row), (int)(0))), colors.Load(int3(int2((low + 1), row), (int)(0))), (at - ((float)(low))));
}

float3 quiet(float3 c) {
    const float MOST = 0.27;
    const float low = min(c.r, min(c.g, c.b));
    const float high = max(c.r, max(c.g, c.b));
    const float grey = dot(c, float3(0.3, 0.59, 0.11));
    return (grey + ((c - grey) * min(1.0, (MOST / max((high - low), 0.001)))));
}

float4 true_color(float red_share, float2 tint) {
    const float MOST_ROOT = 1.1;
    const float LITTLE = 0.02;
    const float root = (red_share * MOST_ROOT);
    const float red = (root * root);
    const float green = max((((red + LITTLE) * exp(tint.x)) - LITTLE), 0.0);
    const float blue = max((((red + LITTLE) * exp(tint.y)) - LITTLE), 0.0);
    const float4 r = color(0, red_share);
    return float4(quiet(float3(r.r, color(0, (sqrt(green) / MOST_ROOT)).g, color(0, (sqrt(blue) / MOST_ROOT)).b)), r.a);
}

Here placed_at(float4 at) {
    Here here = (Here)0;
    here.px = ((at.xy - view.slot.xy) - (view.slot.zw * 0.5));
    here.m = (view.center + (here.px / view.scale));
    here.lon = (view.origin.x + (here.m.x * 360.0));
    here.lat = atan(sinh((view.origin.y - (here.m.y * TAU))));
    here.up = float3((cos(here.lat) * cos(radians(here.lon))), (cos(here.lat) * sin(radians(here.lon))), sin(here.lat));
    here.west = 0.0;
    if ((placed.kinds.y > 0.5)) {
        here.west = (1.0 - smoothstep(WEST_ENDS.x, WEST_ENDS.y, seen(here.lon, here.lat, WEST_LON).x));
    }
    return here;
}

float day_at(float sun) {
    return (((placed.kinds.z > 1.5)) ? (smoothstep(DUSK.x, DUSK.y, sun)) : (1.0));
}

Places first_places() {
    return _ctor_Places(placed.places[0], placed.places[1], placed.places[2]);
}

Places second_places() {
    return _ctor_Places(placed.places[3], placed.places[4], placed.places[5]);
}

Found read_first(Here here, float day) {
    return read(first_main, first_tops, first_tint, first_places(), spot(placed.kinds.x, placed.places[0], here.m, here.lon, here.lat), day);
}

Found read_second(Here here, float day) {
    return read(second_main, second_tops, second_tint, second_places(), spot(placed.kinds.y, placed.places[3], here.m, here.lon, here.lat), day);
}

float4 painted(Here here, Found a, Found b, float day) {
    const float drawn = placed.kinds.z;
    const float west = here.west;
    const float main = both(a.main, b.main, west);
    const float tops = both(a.tops, b.tops, west);
    if (((main < (-0.75)) && (tops < 0.0))) {
        discard;
    }
    float4 c = ((float4)(0.0));
    if ((main >= 0.0)) {
        c = color(0, main);
        if ((drawn > 2.5)) {
            const float2 tint = lerp(a.tint, b.tint, ((((a.main < 0.0) || (b.main < 0.0))) ? ((((a.main < 0.0)) ? (1.0) : (0.0))) : (west)));
            c = true_color(main, tint);
        } else {
            if (((drawn > 1.5) && (tops >= 0.0))) {
                const float4 hue = color(2, tops);
                const float light = dot(c.rgb, float3(0.3, 0.59, 0.11));
                c = float4(lerp(c.rgb, (hue.rgb * clamp(((light * 1.25) - 0.06), 0.0, 1.0)), hue.a), c.a);
            }
        }
    }
    if ((((drawn > 1.5) && (tops >= 0.0)) && ((day < 1.0) || (main < 0.0)))) {
        c = lerp(color(1, tops), c, (((main < 0.0)) ? (0.0) : (day)));
    } else {
        if ((main < 0.0)) {
            const float across = ((abs((frac((((here.px.x + here.px.y) + view.stripes.y) / view.stripes.x)) - 0.5)) * view.stripes.x) / sqrt(2.0));
            const float stripe = clamp((((view.stripes.x * 0.07) + 0.5) - across), 0.0, 1.0);
            return output(float4(view.ink.rgb, (0.05 + (0.13 * stripe))));
        }
    }
    if ((c.a < 0.004)) {
        discard;
    }
    return output(float4(c.rgb, (c.a * view.solid)));
}

float4 clouds_fs(float4 at : SV_Position) : SV_Target0 {
    const Here here = placed_at(at);
    const float day = day_at(dot(here.up, placed.sun.xyz));
    Found a = nothing();
    Found b = nothing();
    if ((here.west < 1.0)) {
        a = read_first(here, day);
    }
    if (((placed.kinds.y > 0.5) && ((here.west > 0.0) || (a.main < 0.0)))) {
        b = read_second(here, day);
        if (((here.west >= 1.0) && (b.main < 0.0))) {
            a = read_first(here, day);
        }
    }
    return painted(here, a, b, day);
}

