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
    float spare;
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
    _r.spare = _a8;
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

cbuffer _RuneSpecialConstants : register(b4, space0) { uint _rune_first_vertex; uint _rune_first_instance; uint _rune_special_other; };
cbuffer _U_view : register(b0, space0) { View view; };

float4 corner(uint i) {
    const float2 at = ((((view.slot.xy + (view.slot.zw * float2(((float)((i & 1u))), ((float)((i >> ((1u) & 31u))))))) / view.target_size) * 2.0) - 1.0);
    return float4(at.x, (-at.y), 0.0, 1.0);
}

float4 between_vs(uint i : SV_VertexID) : SV_Position {
    i += _rune_first_vertex;
    return corner(i);
}

