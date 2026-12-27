#pragma pack_matrix(row_major)

float _rune_asinh(float x) { return log(x + sqrt(x * x + 1.0)); }
float2 _rune_asinh(float2 x) { return log(x + sqrt(x * x + 1.0)); }
float3 _rune_asinh(float3 x) { return log(x + sqrt(x * x + 1.0)); }
float4 _rune_asinh(float4 x) { return log(x + sqrt(x * x + 1.0)); }
int _rune_div_int(int a, int b) { return a / (((b == (int)0) || ((a == (int)(-2147483647 - 1)) && (b == (int)(-1)))) ? (int)1 : b); }
uint _rune_div_uint(uint a, uint b) { return a / ((b == (uint)0u) ? (uint)1u : b); }
int2 _rune_div_int(int2 a, int2 b) { return a / (((b == (int2)0) || ((a == (int2)(-2147483647 - 1)) && (b == (int2)(-1)))) ? (int2)1 : b); }
uint2 _rune_div_uint(uint2 a, uint2 b) { return a / ((b == (uint2)0u) ? (uint2)1u : b); }
int3 _rune_div_int(int3 a, int3 b) { return a / (((b == (int3)0) || ((a == (int3)(-2147483647 - 1)) && (b == (int3)(-1)))) ? (int3)1 : b); }
uint3 _rune_div_uint(uint3 a, uint3 b) { return a / ((b == (uint3)0u) ? (uint3)1u : b); }
int4 _rune_div_int(int4 a, int4 b) { return a / (((b == (int4)0) || ((a == (int4)(-2147483647 - 1)) && (b == (int4)(-1)))) ? (int4)1 : b); }
uint4 _rune_div_uint(uint4 a, uint4 b) { return a / ((b == (uint4)0u) ? (uint4)1u : b); }

static const float TAU = 6.283185307;
static const float EARTH = 6371000.0;
static const float BEAM_EARTH = 8494666.667;
static const float4 RANGE_FOLDED = float4(0.184, 0.132, 0.28, 0.51);
static const float SAME_WAY = 3.0;

struct View {
    float2 center;
    float scale;
    float encoded;
    float4 slot;
    float2 target_size;
    float2 a;
    float4 b;
    float4 c;
    float4 d;
    float4 e;
    float4 ink;
};
View _ctor_View(float2 _a0, float _a1, float _a2, float4 _a3, float2 _a4, float2 _a5, float4 _a6, float4 _a7, float4 _a8, float4 _a9, float4 _a10) {
    View _r = (View)0;
    _r.center = _a0;
    _r.scale = _a1;
    _r.encoded = _a2;
    _r.slot = _a3;
    _r.target_size = _a4;
    _r.a = _a5;
    _r.b = _a6;
    _r.c = _a7;
    _r.d = _a8;
    _r.e = _a9;
    _r.ink = _a10;
    return _r;
}

struct Line {
    float4 position : SV_Position;
    float2 along : TEXCOORD0;
    nointerpolation float length : TEXCOORD1;
};
Line _ctor_Line(float4 _a0, float2 _a1, float _a2) {
    Line _r = (Line)0;
    _r.position = _a0;
    _r.along = _a1;
    _r.length = _a2;
    return _r;
}

cbuffer _U_view : register(b0, space0) { View view; };
Texture2D<uint4> codes : register(t0, space0);
Texture2D<float4> colors : register(t1, space0);
Texture2D<int4> folds : register(t2, space0);

float4 output(float4 c) {
    const float3 low = (c.rgb / 12.92);
    const float3 high = pow(((c.rgb + 0.055) / 1.055), ((float3)(2.4)));
    return float4((((view.encoded > 0.5)) ? (c.rgb) : ((((c.rgb <= ((float3)(0.04045)))) ? (low) : (high)))), c.a);
}

float2 polar(float2 px) {
    const float2 m = (view.center + (((px - view.slot.xy) - (view.slot.zw * 0.5)) / view.scale));
    const float lon = (m.x * TAU);
    const float y = ((-m.y) * TAU);
    const float grow = (y * (1.0 + ((y / 2.0) * (1.0 + ((y / 3.0) * (1.0 + ((y / 4.0) * (1.0 + (y / 5.0)))))))));
    const float t = view.b.z;
    const float lat = (2.0 * atan(((t * grow) / (1.0 + ((t * t) * (1.0 + grow))))));
    const float cos_lat = ((view.b.y * cos(lat)) - (view.b.x * sin(lat)));
    const float half_lon = sin((lon * 0.5));
    const float east = (cos_lat * sin(lon));
    const float north = (sin(lat) + ((((2.0 * view.b.x) * cos_lat) * half_lon) * half_lon));
    return float2((asin(min(length(float2(east, north)), 1.0)) * EARTH), frac(((atan2(east, north) / TAU) + 1.0)));
}

int around(int row, int rows) {
    return (((row < 0)) ? ((row + rows)) : ((((row >= rows)) ? ((row - rows)) : (row))));
}

int2 in_sheet(int place, int row, int col) {
    return int2((((place & 127) * 32) + (col & 31)), (((place >> ((7u) & 31u)) * 32) + (row & 31)));
}

uint cell_code(int row, int col) {
    const int entry = folds.Load(int3(int2((col >> ((5u) & 31u)), (row >> ((5u) & 31u))), (int)(0))).r;
    if ((entry < 256)) {
        return ((uint)(entry));
    }
    return codes.Load(int3(in_sheet((entry - 256), row, col), (int)(0))).r;
}

float2 bin_at(int row, int gate) {
    const int rows = ((int)(view.c.x));
    bool _rune_sc_0 = (gate < 0); if (!_rune_sc_0) { _rune_sc_0 = (gate >= ((int)(view.c.y))); }
    if (_rune_sc_0) {
        return ((float2)(0.0));
    }
    if ((view.c.w == 0.0)) {
        if (((row < 0) || (row >= rows))) {
            return ((float2)(0.0));
        }
        return ((float2)(((float)(cell_code(row, gate)))));
    }
    const int2 at = int2(gate, around(row, rows));
    const float code = ((float)(codes.Load(int3(at, (int)(0))).r));
    if ((view.d.z == 0.0)) {
        return ((float2)(code));
    }
    return float2(code, (code + (((float)(folds.Load(int3(at, (int)(0))).r)) * view.d.z)));
}

float storm_along(float bearing) {
    return ((view.e.z * sin((bearing * TAU))) + (view.e.w * cos((bearing * TAU))));
}

float4 color_of(float code, float bearing) {
    const float step = clamp((((code * view.e.x) + view.e.y) - storm_along(bearing)), 0.0, 255.0);
    const int low = ((int)(floor(step)));
    const float4 c = lerp(colors.Load(int3(int2(low, 0), (int)(0))), colors.Load(int3(int2(min((low + 1), 255), 0), (int)(0))), frac(step));
    return float4((c.rgb * c.a), c.a);
}

float4 curve(float t) {
    const float u = (1.0 - t);
    return float4(((((-0.5) * t) * u) * u), (1.0 + ((t * t) * ((1.5 * t) - 2.5))), (1.0 + ((u * u) * ((1.5 * u) - 2.5))), ((((-0.5) * u) * t) * t));
}

float4 codes_at(int2 at) {
    return ((float4)(uint4(codes.Load(int3(at, (int)(0))).r, codes.Load(int3((at + int2(1, 0)), (int)(0))).r, codes.Load(int3((at + int2(2, 0)), (int)(0))).r, codes.Load(int3((at + int2(3, 0)), (int)(0))).r)));
}

float4 folds_at(int2 at) {
    return ((float4)(int4(folds.Load(int3(at, (int)(0))).r, folds.Load(int3((at + int2(1, 0)), (int)(0))).r, folds.Load(int3((at + int2(2, 0)), (int)(0))).r, folds.Load(int3((at + int2(3, 0)), (int)(0))).r)));
}

float2x4 four_at(int row, int gate) {
    const int rows = ((int)(view.c.x));
    const bool packed = (view.c.w == 0.0);
    bool _rune_sc_0 = (gate < 0); if (!_rune_sc_0) { _rune_sc_0 = ((gate + 3) >= ((int)(view.c.y))); }
    if ((_rune_sc_0 || (packed && ((((gate & 31) > 28) || (row < 0)) || (row >= rows))))) {
        return transpose(float4x2(bin_at(row, gate), bin_at(row, (gate + 1)), bin_at(row, (gate + 2)), bin_at(row, (gate + 3))));
    }
    if (packed) {
        const int entry = folds.Load(int3(int2((gate >> ((5u) & 31u)), (row >> ((5u) & 31u))), (int)(0))).r;
        if ((entry < 256)) {
            return float2x4(((float4)(((float)(entry)))), ((float4)(((float)(entry)))));
        }
        const float4 raw = codes_at(in_sheet((entry - 256), row, gate));
        return float2x4(raw, raw);
    }
    const int2 at = int2(gate, around(row, rows));
    const float4 raw = codes_at(at);
    if ((view.d.z == 0.0)) {
        return float2x4(raw, raw);
    }
    return float2x4(raw, (raw + (folds_at(at) * view.d.z)));
}

float least(float4 of) {
    return min(min(of.x, of.y), min(of.z, of.w));
}

float4 sum_of(float2x4 bins, float4 weights, float2 reach, float split) {
    const float4 w = (((bins[0] >= ((float4)(2.0)))) ? (weights) : (((float4)(0.0))));
    const float4 past = (((bins[1] > ((float4)(split)))) ? (w) : (((float4)(0.0))));
    const float4 values = clamp(bins[1], ((float4)(reach.x)), ((float4)(reach.y)));
    return float4(dot(values, w), dot(w, ((float4)(1.0))), dot(values, past), dot(past, ((float4)(1.0))));
}

float4 flags(float2x4 bins) {
    return (((bins[0] == ((float4)(1.0)))) ? (((float4)(1.0))) : (((float4)(0.0))));
}

float4 blend(float row, float gate, float bearing) {
    if ((view.a.y == 0.0)) {
        const float2 nearest = bin_at(((int)(round(row))), ((int)(round(gate))));
        if ((nearest.x == 1.0)) {
            return (RANGE_FOLDED * view.d.w);
        }
        if ((nearest.x == 0.0)) {
            return ((float4)(0.0));
        }
        return color_of(nearest.y, bearing);
    }
    const int r = ((int)(floor(row)));
    const int g = ((int)(floor(gate)));
    const float2 f = frac(float2(gate, row));
    const float2x4 second = four_at(r, (g - 1));
    const float2x4 third = four_at((r + 1), (g - 1));
    const float4 beside = float4(second[0].yz, third[0].yz);
    const float4 values = float4(second[1].yz, third[1].yz);
    const float low = least((((beside >= ((float4)(2.0)))) ? (values) : (((float4)(1000000000.0)))));
    const float high = (-least((((beside >= ((float4)(2.0)))) ? ((-values)) : (((float4)(1000000000.0))))));
    bool _rune_sc_0 = (high < low); if (_rune_sc_0) { bool _rune_sc_1 = (view.d.w == 0.0); if (!_rune_sc_1) { _rune_sc_1 = all((beside != ((float4)(1.0)))); } _rune_sc_0 = _rune_sc_1; }
    if (_rune_sc_0) {
        return ((float4)(0.0));
    }
    const float calm = (((127.5 + storm_along(bearing)) - view.e.y) / view.e.x);
    const bool turns = ((low < calm) && (high > calm));
    const bool edge = ((high - low) > (view.a.y * ((turns) ? (1.0) : (SAME_WAY))));
    const float middle = ((turns) ? (calm) : (((low + high) * 0.5)));
    const float split = ((edge) ? (middle) : (1000000000.0));
    const float2 reach = float2((low - view.a.y), (high + view.a.y));
    const float4 across = curve(f.x);
    const float4 down = curve(f.y);
    const float2x4 first = four_at((r - 1), (g - 1));
    const float2x4 fourth = four_at((r + 2), (g - 1));
    const float4 sums = mul(down, float4x4(sum_of(first, across, reach, split), sum_of(second, across, reach, split), sum_of(third, across, reach, split), sum_of(fourth, across, reach, split)));
    const bool upper = (sums.w > (sums.y - sums.w));
    const float2 side = ((upper) ? (sums.zw) : ((sums.xy - sums.zw)));
    const float value = clamp((side.x / max(side.y, 0.001)), ((upper) ? (middle) : (low)), (((edge && (!upper))) ? (middle) : (high)));
    const float4 c = (((high >= low)) ? (color_of(value, bearing)) : (((float4)(0.0))));
    if ((view.d.w == 0.0)) {
        return (c * smoothstep(0.3, 0.7, sums.y));
    }
    const float4 flagged = mul(down, float4x4(flags(first), flags(second), flags(third), flags(fourth)));
    const float folded = dot(flagged, across);
    return (lerp(c, RANGE_FOLDED, smoothstep(0.4, 0.6, (folded / max((sums.y + folded), 0.001)))) * smoothstep(0.3, 0.7, (sums.y + folded)));
}

float4 echo(float2 px) {
    const float2 p = polar(px);
    const float arc = (p.x / BEAM_EARTH);
    const float slant = ((BEAM_EARTH * sin(arc)) / cos((view.b.w + arc)));
    return blend(((p.y * view.c.x) - 0.5), ((slant - view.c.z) / view.c.w), p.y);
}

float4 radar_fs(float4 at : SV_Position) : SV_Target0 {
    const float range = polar(at.xy).x;
    const float per_px = view.d.x;
    if ((range > (view.d.y + (2.0 * per_px)))) {
        discard;
    }
    float4 c = (float4)0;
    if ((per_px > (view.c.w * 1.5))) {
        c = ((((echo((at.xy + float2((-0.375), (-0.125)))) + echo((at.xy + float2(0.125, (-0.375))))) + echo((at.xy + float2(0.375, 0.125)))) + echo((at.xy + float2((-0.125), 0.375)))) * 0.25);
    } else {
        c = echo(at.xy);
    }
    c *= view.a.x;
    const float ring = (0.13 * clamp((1.0 - (abs((range - view.d.y)) / per_px)), 0.0, 1.0));
    c = ((c * (1.0 - ring)) + (float4(view.ink.rgb, 1.0) * ring));
    if ((c.a < 0.002)) {
        discard;
    }
    return output(float4((c.rgb / c.a), c.a));
}

