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

float4 sun_fs(float4 at : SV_Position) : SV_Target0 {
    const float HORIZON = (-0.833);
    const float NIGHT = 18.0;
    const float2 m = (view.center + (((at.xy - view.slot.xy) - (view.slot.zw * 0.5)) / view.scale));
    const float y = (view.b.w - (m.y * TAU));
    const float past_noon = ((m.x * TAU) + view.b.z);
    const float up = degrees(asin(clamp(((tanh(y) * view.b.x) + ((view.b.y * cos(past_noon)) / cosh(y))), (-1.0), 1.0)));
    const float down = (HORIZON - up);
    const float past = ((down / max(length(float2(ddx(up), ddy(up))), 0.000001)) / view.a.x);
    const float left = (1.0 - clamp((down / (NIGHT + HORIZON)), 0.0, 1.0));
    const float night = (smoothstep((-1.0), 1.0, past) * (1.0 - ((0.72 * left) * left)));
    const float4 wash = lerp(float4((view.ink.rgb * view.ink.a), view.ink.a), float4((view.c.rgb * view.c.a), view.c.a), night);
    const float _r_line = ((0.62 * exp((((-past) * past) / 2.2))) + (0.26 * exp(((-abs(past)) / 9.0))));
    const float3 color = lerp(view.d.rgb, view.e.rgb, smoothstep((-0.05), 0.05, sin(past_noon)));
    const float4 c = ((wash * (1.0 - _r_line)) + (float4(color, 1.0) * _r_line));
    if ((c.a < 0.002)) {
        discard;
    }
    return output(float4((c.rgb / c.a), c.a));
}

