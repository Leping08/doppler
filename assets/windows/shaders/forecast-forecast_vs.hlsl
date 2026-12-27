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

cbuffer _RuneSpecialConstants : register(b1, space0) { uint _rune_first_vertex; uint _rune_first_instance; uint _rune_special_other; };
cbuffer _U_view : register(b0, space0) { View view; };

float4 forecast_vs(uint i : SV_VertexID) : SV_Position {
    i += _rune_first_vertex;
    const float2 at = ((((view.slot.xy + (view.slot.zw * float2(((float)((i & 1u))), ((float)((i >> ((1u) & 31u))))))) / view.target_size) * 2.0) - 1.0);
    return float4(at.x, (-at.y), 0.0, 1.0);
}

