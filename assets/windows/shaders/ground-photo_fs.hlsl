#pragma pack_matrix(row_major)

int _rune_div_int(int a, int b) { return a / (((b == (int)0) || ((a == (int)(-2147483647 - 1)) && (b == (int)(-1)))) ? (int)1 : b); }
uint _rune_div_uint(uint a, uint b) { return a / ((b == (uint)0u) ? (uint)1u : b); }
int2 _rune_div_int(int2 a, int2 b) { return a / (((b == (int2)0) || ((a == (int2)(-2147483647 - 1)) && (b == (int2)(-1)))) ? (int2)1 : b); }
uint2 _rune_div_uint(uint2 a, uint2 b) { return a / ((b == (uint2)0u) ? (uint2)1u : b); }
int3 _rune_div_int(int3 a, int3 b) { return a / (((b == (int3)0) || ((a == (int3)(-2147483647 - 1)) && (b == (int3)(-1)))) ? (int3)1 : b); }
uint3 _rune_div_uint(uint3 a, uint3 b) { return a / ((b == (uint3)0u) ? (uint3)1u : b); }
int4 _rune_div_int(int4 a, int4 b) { return a / (((b == (int4)0) || ((a == (int4)(-2147483647 - 1)) && (b == (int4)(-1)))) ? (int4)1 : b); }
uint4 _rune_div_uint(uint4 a, uint4 b) { return a / ((b == (uint4)0u) ? (uint4)1u : b); }

struct View {
    float2 origin;
    float step;
    float encoded;
    float2 target_size;
    float2 _r_line;
    float4 color;
    float4 within;
    float4 part;
    float4 tone;
};
View _ctor_View(float2 _a0, float _a1, float _a2, float2 _a3, float2 _a4, float4 _a5, float4 _a6, float4 _a7, float4 _a8) {
    View _r = (View)0;
    _r.origin = _a0;
    _r.step = _a1;
    _r.encoded = _a2;
    _r.target_size = _a3;
    _r._r_line = _a4;
    _r.color = _a5;
    _r.within = _a6;
    _r.part = _a7;
    _r.tone = _a8;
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

struct Corner {
    float4 position : SV_Position;
    float2 uv : TEXCOORD0;
};
Corner _ctor_Corner(float4 _a0, float2 _a1) {
    Corner _r = (Corner)0;
    _r.position = _a0;
    _r.uv = _a1;
    return _r;
}

SamplerState _SamplerHeap[2048] : register(s0, space0);
StructuredBuffer<uint> _SamplerIdx_1 : register(t1, space0);
cbuffer _U_view : register(b0, space0) { View view; };
Texture2D<float4> picture : register(t0, space0);
#define smoothly _SamplerHeap[_SamplerIdx_1[0]]

float4 output(float4 c) {
    const float3 low = (c.rgb / 12.92);
    const float3 high = pow(((c.rgb + 0.055) / 1.055), ((float3)(2.4)));
    return float4((((view.encoded > 0.5)) ? (c.rgb) : ((((c.rgb <= ((float3)(0.04045)))) ? (low) : (high)))), c.a);
}

float4 photo_fs(Corner _r_in) : SV_Target0 {
    const float4 c = picture.SampleLevel(smoothly, _r_in.uv, 0.0);
    const float3 grey = ((float3)(dot(c.rgb, float3(0.299, 0.587, 0.114))));
    return output(float4((lerp(grey, c.rgb, view.tone.x) * view.tone.y), (c.a * view.tone.z)));
}

