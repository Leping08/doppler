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

float _rune_sign(float x) { return (float)sign(x); }
float2 _rune_sign(float2 x) { return (float2)sign(x); }
float3 _rune_sign(float3 x) { return (float3)sign(x); }
float4 _rune_sign(float4 x) { return (float4)sign(x); }
int _rune_sign(int x) { return sign(x); }
int2 _rune_sign(int2 x) { return sign(x); }
int3 _rune_sign(int3 x) { return sign(x); }
int4 _rune_sign(int4 x) { return sign(x); }

int _rune_div_int(int a, int b) { return a / (((b == (int)0) || ((a == (int)(-2147483647 - 1)) && (b == (int)(-1)))) ? (int)1 : b); }
uint _rune_div_uint(uint a, uint b) { return a / ((b == (uint)0u) ? (uint)1u : b); }
int _rune_mod_int(int a, int b) { return a % (((b == (int)0) || ((a == (int)(-2147483647 - 1)) && (b == (int)(-1)))) ? (int)1 : b); }
uint _rune_mod_uint(uint a, uint b) { return a % ((b == (uint)0u) ? (uint)1u : b); }
int2 _rune_div_int(int2 a, int2 b) { return a / (((b == (int2)0) || ((a == (int2)(-2147483647 - 1)) && (b == (int2)(-1)))) ? (int2)1 : b); }
uint2 _rune_div_uint(uint2 a, uint2 b) { return a / ((b == (uint2)0u) ? (uint2)1u : b); }
int2 _rune_mod_int(int2 a, int2 b) { return a % (((b == (int2)0) || ((a == (int2)(-2147483647 - 1)) && (b == (int2)(-1)))) ? (int2)1 : b); }
uint2 _rune_mod_uint(uint2 a, uint2 b) { return a % ((b == (uint2)0u) ? (uint2)1u : b); }
int3 _rune_div_int(int3 a, int3 b) { return a / (((b == (int3)0) || ((a == (int3)(-2147483647 - 1)) && (b == (int3)(-1)))) ? (int3)1 : b); }
uint3 _rune_div_uint(uint3 a, uint3 b) { return a / ((b == (uint3)0u) ? (uint3)1u : b); }
int3 _rune_mod_int(int3 a, int3 b) { return a % (((b == (int3)0) || ((a == (int3)(-2147483647 - 1)) && (b == (int3)(-1)))) ? (int3)1 : b); }
uint3 _rune_mod_uint(uint3 a, uint3 b) { return a % ((b == (uint3)0u) ? (uint3)1u : b); }
int4 _rune_div_int(int4 a, int4 b) { return a / (((b == (int4)0) || ((a == (int4)(-2147483647 - 1)) && (b == (int4)(-1)))) ? (int4)1 : b); }
uint4 _rune_div_uint(uint4 a, uint4 b) { return a / ((b == (uint4)0u) ? (uint4)1u : b); }
int4 _rune_mod_int(int4 a, int4 b) { return a % (((b == (int4)0) || ((a == (int4)(-2147483647 - 1)) && (b == (int4)(-1)))) ? (int4)1 : b); }
uint4 _rune_mod_uint(uint4 a, uint4 b) { return a % ((b == (uint4)0u) ? (uint4)1u : b); }

static const float TAU = 6.283185307;
static const uint LAMBERT = 1u;
static const uint WRAPS = 2u;
static const uint SMOOTH = 4u;
static const uint MANY = 8u;
static const uint ARROWS = 16u;
static const uint ISOBARS = 32u;
static const uint FREEZING = 64u;
static const uint STEPPED = 128u;
static const uint HEIGHTS = 256u;
static const uint VALUE = 16383u;
static const float2 PRESSURES = float2(850.0, 1100.0);
static const float3 DARK = float3(0.02, 0.03, 0.05);

struct View {
    float2 center;
    float scale;
    float encoded;
    float4 slot;
    float2 target_size;
    uint flags;
    float density;
    float4 grid;
    float4 more;
    float2 stripes;
    float2 lines;
    float4 arrows;
    float4 ink;
};
View _ctor_View(float2 _a0, float _a1, float _a2, float4 _a3, float2 _a4, uint _a5, float _a6, float4 _a7, float4 _a8, float2 _a9, float2 _a10, float4 _a11, float4 _a12) {
    View _r = (View)0;
    _r.center = _a0;
    _r.scale = _a1;
    _r.encoded = _a2;
    _r.slot = _a3;
    _r.target_size = _a4;
    _r.flags = _a5;
    _r.density = _a6;
    _r.grid = _a7;
    _r.more = _a8;
    _r.stripes = _a9;
    _r.lines = _a10;
    _r.arrows = _a11;
    _r.ink = _a12;
    return _r;
}

struct Sample {
    float along;
    uint kind;
};
Sample _ctor_Sample(float _a0, uint _a1) {
    Sample _r = (Sample)0;
    _r.along = _a0;
    _r.kind = _a1;
    return _r;
}

cbuffer _U_view : register(b0, space0) { View view; };
Texture2D<uint4> codes : register(t0, space0);
Texture2D<float4> colors : register(t1, space0);
Texture2D<uint4> bearings : register(t2, space0);
Texture2D<float4> smoothed : register(t3, space0);

bool has(uint flag) {
    return ((view.flags & flag) != 0u);
}

float4 output(float4 c) {
    const float3 low = (c.rgb / 12.92);
    const float3 high = pow(((c.rgb + 0.055) / 1.055), ((float3)(2.4)));
    return float4((((view.encoded > 0.5)) ? (c.rgb) : ((((c.rgb <= ((float3)(0.04045)))) ? (low) : (high)))), c.a);
}

float4 over(float4 c, float4 under) {
    return (c + (under * (1.0 - c.a)));
}

float2 cell_at(float2 px) {
    const float2 OUTSIDE = ((float2)((-9.0)));
    const float2 size = ((float2)(_rune_tex_dims_2d(codes)));
    const float2 m = (view.center + (px / view.scale));
    const float lon = (view.more.z + (m.x * 360.0));
    const float y = (view.more.w - (m.y * TAU));
    float2 at = (float2)0;
    if (has(LAMBERT)) {
        const float turn = (lon - view.more.y);
        const float near = (turn - (360.0 * floor(((turn + 180.0) / 360.0))));
        const float around = (radians(near) * view.more.x);
        const float _r_out = exp(((-view.more.x) * y));
        at = (view.grid.zw + ((view.grid.xy * _r_out) * float2(sin(around), (-cos(around)))));
    } else {
        const float lat = degrees(atan(sinh(y)));
        const float way = _rune_sign(view.grid.w);
        const float step = abs(view.grid.w);
        const float from = (((lon - view.grid.y) * way) + (step * 0.5));
        at = float2((((from - (360.0 * floor((from / 360.0)))) / step) - 0.5), ((lat - view.grid.x) / view.grid.z));
    }
    if ((any((at < ((float2)((-0.5))))) || (at.y >= (size.y - 0.5)))) {
        return OUTSIDE;
    }
    bool _rune_sc_0 = (at.x >= (size.x - 0.5)); if (_rune_sc_0) { _rune_sc_0 = (!has(WRAPS)); }
    if (_rune_sc_0) {
        return OUTSIDE;
    }
    return at;
}

uint code_at(int2 cell) {
    const int2 size = ((int2)(_rune_tex_dims_2d(codes)));
    int2 at = int2(cell.x, clamp(cell.y, 0, (size.y - 1)));
    if (has(WRAPS)) {
        at.x = _rune_mod_int((at.x + size.x), size.x);
    } else {
        at.x = clamp(at.x, 0, (size.x - 1));
    }
    return codes.Load(int3(at, (int)(0))).r;
}

float read(uint code) {
    return ((((float)((code & VALUE))) - 1.0) / ((float)((VALUE - 1u))));
}

float4 weights(float t) {
    const float2 far = float2((1.0 + t), (2.0 - t));
    const float2 near = float2(t, (1.0 - t));
    const float2 f = ((((((((-7.0) / 3.0) * far) + 12.0) * far) - 20.0) * far) + (32.0 / 3.0));
    const float2 n = (((((7.0 * near) - 12.0) * near) * near) + (16.0 / 3.0));
    return (float4(f.x, n.x, n.y, f.y) / 6.0);
}

float4 exact_weights(float t) {
    const float u = (1.0 - t);
    return float4(((((-0.5) * t) * u) * u), (1.0 + ((t * t) * ((1.5 * t) - 2.5))), (1.0 + ((u * u) * ((1.5 * u) - 2.5))), ((((-0.5) * u) * t) * t));
}

float smoothable(uint code) {
    return max(read(code), ((has(STEPPED)) ? (view.lines.x) : (0.0)));
}

Sample _r_sample(float2 cell) {
    const uint nearest = code_at(((int2)(round(cell))));
    if (((cell.x < (-1.0)) || ((nearest & VALUE) == 0u))) {
        return _ctor_Sample((-1.0), 0u);
    }
    if ((!has(SMOOTH))) {
        return _ctor_Sample(read(nearest), (nearest >> ((14u) & 31u)));
    }
    const int2 corner = ((int2)(floor(cell)));
    const float2 f = (cell - floor(cell));
    float sum = 0.0;
    float weight = 0.0;
    float least = 1.0;
    float most = 0.0;
    float4 kinds = ((float4)(0.0));
    for (int i = 0; (i < 4); i++) {
        const int2 step = int2((i & 1), (i >> ((1) & 31u)));
        const uint code = code_at((corner + step));
        if (((code & VALUE) == 0u)) {
            continue;
        }
        const float w = (lerp((1.0 - f.x), f.x, ((float)(step.x))) * lerp((1.0 - f.y), f.y, ((float)(step.y))));
        const float along = smoothable(code);
        sum += (along * w);
        weight += w;
        least = min(least, along);
        most = max(most, along);
        kinds += (((uint4(0u, 1u, 2u, 3u) == ((uint4)((code >> ((14u) & 31u)))))) ? (((float4)(w))) : (((float4)(0.0))));
    }
    uint kind = 0u;
    if ((max(kinds.y, max(kinds.z, kinds.w)) > 0.0)) {
        kind = (((kinds.y >= max(kinds.z, kinds.w))) ? (1u) : ((((kinds.z >= kinds.w)) ? (2u) : (3u))));
    }
    const float straight = (sum / max(weight, 0.000001));
    if (has(MANY)) {
        return _ctor_Sample(straight, kind);
    }
    float4 across = weights(f.x);
    float4 down = weights(f.y);
    if (has(STEPPED)) {
        across = exact_weights(f.x);
        down = exact_weights(f.y);
    }
    float curved = 0.0;
    for (int row = 0; (row < 4); row++) {
        for (int col = 0; (col < 4); col++) {
            const uint code = code_at((corner + int2((col - 1), (row - 1))));
            if (((code & VALUE) == 0u)) {
                return _ctor_Sample(straight, kind);
            }
            curved += ((smoothable(code) * across[col]) * down[row]);
        }
    }
    return _ctor_Sample(clamp(curved, least, most), kind);
}

float4 color_of(Sample s) {
    const uint2 size = _rune_tex_dims_2d(colors);
    const float4 c = colors.Load(int3(int2(((int)(round((s.along * ((float)((size.x - 1u))))))), ((int)(s.kind))), (int)(0)));
    return float4((c.rgb * c.a), c.a);
}

float4 color_at(float2 px) {
    const Sample s = _r_sample(cell_at(px));
    if ((s.along < 0.0)) {
        return ((float4)(0.0));
    }
    return color_of(s);
}

float4 mean_color(float2 px) {
    if (((!has(STEPPED)) || (view.lines.y < 1.5))) {
        return ((((color_at((px + float2((-0.375), (-0.125)))) + color_at((px + float2(0.125, (-0.375))))) + color_at((px + float2(0.375, 0.125)))) + color_at((px + float2((-0.125), 0.375)))) * 0.25);
    }
    float4 sum = ((float4)(0.0));
    for (int i = 0; (i < 16); i++) {
        sum += color_at(((px + (float2(((float)((i & 3))), ((float)((i >> ((2) & 31u))))) * 0.25)) - 0.375));
    }
    return (sum / 16.0);
}

float4 step_color(Sample s, float slope) {
    float4 sum = ((float4)(0.0));
    for (int i = 0; (i < 4); i++) {
        sum += color_of(_ctor_Sample(clamp((s.along + (slope * ((((float)(i)) * 0.25) - 0.375))), 0.0, 1.0), s.kind));
    }
    return (sum * 0.25);
}

float3 pressure_at(float2 cell) {
    const int2 size = ((int2)(_rune_tex_dims_2d(smoothed)));
    const float2 at = (cell / view.lines.y);
    const int2 corner = ((int2)(floor(at)));
    const float2 f = (at - floor(at));
    const float2 g = (1.0 - f);
    float2 near[4] = { (((g * g) * g) / 6.0), ((2.0 / 3.0) - ((f * f) * (1.0 - (f * 0.5)))), ((2.0 / 3.0) - ((g * g) * (1.0 - (g * 0.5)))), (((f * f) * f) / 6.0) };
    float2 slope[4] = { (((-0.5) * g) * g), (f * ((1.5 * f) - 2.0)), (g * (2.0 - (1.5 * g))), ((0.5 * f) * f) };
    float3 all = ((float3)(0.0));
    for (int row = 0; (row < 4); row++) {
        for (int col = 0; (col < 4); col++) {
            int2 from = (corner + int2((col - 1), (row - 1)));
            from.y = clamp(from.y, 0, (size.y - 1));
            if (has(WRAPS)) {
                from.x = _rune_mod_int((from.x + size.x), size.x);
            } else {
                from.x = clamp(from.x, 0, (size.x - 1));
            }
            const float value = smoothed.Load(int3(from, (int)(0))).r;
            if ((value < 0.0)) {
                return float3((-1.0), 0.0, 0.0);
            }
            all += (value * float3((near[col].x * near[row].y), (slope[col].x * near[row].y), (near[col].x * slope[row].y)));
        }
    }
    return float3(all.x, (all.yz / view.lines.y));
}

float covered(float away, float half_width) {
    return clamp((((half_width * view.density) + 0.5) - away), 0.0, 1.0);
}

float4 isobars(float2 px, float2 cell) {
    const float3 at = pressure_at(cell);
    const float2 right = cell_at((px + float2(1.0, 0.0)));
    const float2 below = cell_at((px + float2(0.0, 1.0)));
    if ((((at.x < 0.0) || (right.x < (-1.0))) || (below.x < (-1.0)))) {
        return ((float4)(0.0));
    }
    float2 across = (float2(right.x, below.x) - cell.x);
    if (has(WRAPS)) {
        across -= (round((across / ((float)(_rune_tex_dims_2d(codes).x)))) * ((float)(_rune_tex_dims_2d(codes).x)));
    }
    const float slope = length(((across * at.y) + ((float2(right.y, below.y) - cell.y) * at.z)));
    float _r_line = 0.0;
    float level = 0.0;
    const float3 strengths = float3(0.92, (clamp(view.lines.x, 0.0, 1.0) * 0.62), (clamp((view.lines.x - 1.0), 0.0, 1.0) * 0.45));
    const float3 half_widths = float3(0.75, 0.5, 0.4);
    float3 steps = ((has(HEIGHTS)) ? (float3(6.0, 3.0, 1.0)) : (float3(4.0, 2.0, 1.0)));
    float edge = 0.0;
    for (int i = 0; (i < 3); i++) {
        const float nearest = (round((at.x / steps[i])) * steps[i]);
        const float away = (abs((at.x - nearest)) / max(slope, 0.000000001));
        const float there = (covered(away, half_widths[i]) * strengths[i]);
        edge = max(edge, (covered(away, (half_widths[i] + 1.1)) * strengths[i]));
        if ((there > _r_line)) {
            _r_line = there;
            level = nearest;
        }
    }
    const float steep = smoothstep(0.0005, 0.003, (length(at.yz) * view.lines.y));
    _r_line *= steep;
    if (has(HEIGHTS)) {
        const bool light = (dot(view.ink.rgb, float3(0.3, 0.59, 0.11)) > 0.5);
        const float halo = ((edge * steep) * 0.45);
        return over(float4((view.ink.rgb * _r_line), _r_line), float4((((light) ? (DARK) : (((float3)(1.0)))) * halo), halo));
    }
    const float4 under = color_of(_ctor_Sample(((level - PRESSURES.x) / (PRESSURES.y - PRESSURES.x)), 0u));
    return float4(((((dot(under.rgb, float3(0.3, 0.59, 0.11)) > 0.36)) ? (DARK) : (((float3)(1.0)))) * _r_line), _r_line);
}

float from_line(float2 p, float2 a, float2 b) {
    const float along = clamp((dot((p - a), (b - a)) / dot((b - a), (b - a))), 0.0, 1.0);
    return distance(p, (a + ((b - a) * along)));
}

float2 arrow(float2 px) {
    const float spacing = view.arrows.x;
    const float2 along = view.arrows.yz;
    const float2 middle = (((floor(((px + along) / spacing)) + 0.5) * spacing) - along);
    const float2 cell = cell_at(middle);
    const uint code = code_at(((int2)(round(cell))));
    if (((cell.x < (-1.0)) || ((code & VALUE) == 0u))) {
        return ((float2)(0.0));
    }
    const int2 size = ((int2)(_rune_tex_dims_2d(codes)));
    int2 at = ((int2)(round(cell)));
    at.x = _rune_mod_int(at.x, size.x);
    const float from = ((((float)(bearings.Load(int3(at, (int)(0))).r)) / 256.0) * TAU);
    const float2 ahead = float2((-sin(from)), cos(from));
    const float2 p = ((px - middle) / view.density);
    const float2 q = float2(dot(p, ahead), abs(dot(p, float2((-ahead.y), ahead.x))));
    const float HALF = 8.0;
    const float away = min(from_line(q, float2((-HALF), 0.0), float2(HALF, 0.0)), from_line(q, float2((HALF - 4.5), 3.6), float2(HALF, 0.0)));
    return clamp((((float2(0.75, 1.9) - away) * view.density) + 0.5), ((float2)(0.0)), ((float2)(1.0)));
}

float4 forecast_fs(float4 at : SV_Position) : SV_Target0 {
    const float2 px = ((at.xy - view.slot.xy) - (view.slot.zw * 0.5));
    const float2 cell = cell_at(px);
    const Sample here = _r_sample(cell);
    const float slope = length(float2(ddx(here.along), ddy(here.along)));
    if ((here.along < 0.0)) {
        const float across = ((abs((frac((((px.x + px.y) + view.stripes.y) / view.stripes.x)) - 0.5)) * view.stripes.x) / sqrt(2.0));
        const float stripe = clamp((((view.stripes.x * 0.07) + 0.5) - across), 0.0, 1.0);
        return output(float4(view.ink.rgb, (0.05 + (0.13 * stripe))));
    }
    float4 c = color_of(here);
    const bool sloped = ((has(SMOOTH) && (slope > 0.0)) && (slope < 0.3));
    bool _rune_sc_0 = has(MANY); if (!_rune_sc_0) { bool _rune_sc_1 = has(STEPPED); if (_rune_sc_1) { _rune_sc_1 = (!has(SMOOTH)); } _rune_sc_0 = _rune_sc_1; }
    if (_rune_sc_0) {
        c = mean_color(px);
    } else {
        if ((has(STEPPED) && sloped)) {
            c = step_color(here, slope);
        }
    }
    if ((has(FREEZING) && sloped)) {
        const float _r_line = (covered((abs((here.along - view.lines.x)) / slope), 0.35) * view.lines.y);
        c = over(float4((DARK * _r_line), _r_line), c);
    }
    if (has(ISOBARS)) {
        c = over(isobars(px, cell), c);
    }
    if (has(ARROWS)) {
        const float2 a = arrow(px);
        c = over(float4(((DARK * a.y) * 0.45), (a.y * 0.45)), c);
        c = over(float4(((float3)(a.x)), a.x), c);
    }
    if ((c.a < 0.002)) {
        discard;
    }
    return output(float4((c.rgb / c.a), c.a));
}

