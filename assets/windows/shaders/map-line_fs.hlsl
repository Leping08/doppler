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

float4 output(float4 c) {
    const float3 low = (c.rgb / 12.92);
    const float3 high = pow(((c.rgb + 0.055) / 1.055), ((float3)(2.4)));
    return float4((((view.encoded > 0.5)) ? (c.rgb) : ((((c.rgb <= ((float3)(0.04045)))) ? (low) : (high)))), c.a);
}

float flame(float2 p, float _r_half) {
    const float round = (_r_half * 0.64);
    const float tip = (_r_half * 0.05);
    const float tall = (((2.0 * _r_half) - round) - tip);
    const float2 q = float2(abs(p.x), ((_r_half - round) - p.y));
    const float b = ((round - tip) / tall);
    const float a = sqrt((1.0 - (b * b)));
    const float k = dot(q, float2((-b), a));
    if ((k < 0.0)) {
        return (length(q) - round);
    }
    if ((k > (a * tall))) {
        return (length((q - float2(0.0, tall))) - tip);
    }
    return (dot(q, float2(a, b)) - round);
}

float4 line_fs(Line _r_in) : SV_Target0 {
    if ((view.a.y > 1.5)) {
        return output(float4(view.b.rgb, (view.b.a * clamp((0.5 - flame(_r_in.along, (view.a.x * 0.5))), 0.0, 1.0))));
    }
    const float past = max(max((-_r_in.along.x), (_r_in.along.x - _r_in.length)), 0.0);
    const float away = length(float2(past, _r_in.along.y));
    const float cover = clamp((((view.a.x * 0.5) + 0.5) - away), 0.0, 1.0);
    return output(float4(view.b.rgb, (view.b.a * cover)));
}

