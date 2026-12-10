// Generated from crates/zuri-import/src/model.wgsl by naga: do not edit (`ZURI_BLESS=1 cargo test -p zuri-import --test compositor` writes it).
Shader "Hidden/Zuri/Model"
{
    SubShader
    {
        Cull Off ZWrite On ZTest Less Blend Off
        Pass
        {
            HLSLPROGRAM
            #pragma vertex unity_vs
            #pragma fragment fs
            #pragma target 4.5
            // (Metal alone until the others are tried, as the compositor's.)
            #pragma only_renderers metal
            #include "HLSLSupport.cginc"
struct Corner {
    float4 position : SV_Position;
    float4 color : LOC0;
    float2 uv : LOC1;
    float w : LOC2;
};

float4 model[1];
Texture2D<float4> corners : register(t1);
Texture2D<float4> picture : register(t2);

struct VertexOutput_vs {
    float4 color_1 : LOC0;
    float2 uv_1 : LOC1;
    float w : LOC2;
    float4 position : SV_Position;
};

struct FragmentInput_fs {
    float4 color_2 : LOC0;
    float2 uv_2 : LOC1;
    float w_1 : LOC2;
    float4 position_1 : SV_Position;
};

float4 texel(uint i)
{
    float4 _e10 = corners.Load(int3(int2(int((i & 1023u)), int((i >> 10u))), int(0)));
    return _e10;
}

int naga_mod(int lhs, int rhs) {
    int divisor = ((lhs == int(-2147483647 - 1) & rhs == -1) | (rhs == 0)) ? 1 : rhs;
    return lhs - (lhs / divisor) * divisor;
}

float4 pixel(int x, int y, int2 size)
{
    int2 at = int2(naga_mod(asint(asuint(x) + asuint(size.x)), size.x), naga_mod(asint(asuint(y) + asuint(size.y)), size.y));
    float4 _e14 = picture.Load(int3(at, int(0)));
    return (_e14 * 255.0);
}

int2 naga_f2i32(float2 value) {
    return int2(clamp(value, -2147483600.0, 2147483500.0));
}

uint2 NagaDimensions2D(Texture2D<float4> tex)
{
    uint4 ret;
    tex.GetDimensions(0, ret.x, ret.y, ret.z);
    return ret.xy;
}

float4 sample_(float2 uv)
{
    int2 size_1 = int2(NagaDimensions2D(picture));
    float2 p = ((frac(uv) * float2(size_1)) - (0.5).xx);
    int2 i_1 = naga_f2i32(floor(p));
    float2 f = (p - floor(p));
    const float4 _e16 = pixel(i_1.x, i_1.y, size_1);
    const float4 _e29 = pixel(asint(asuint(i_1.x) + asuint(int(1))), i_1.y, size_1);
    const float4 _e41 = pixel(i_1.x, asint(asuint(i_1.y) + asuint(int(1))), size_1);
    const float4 _e55 = pixel(asint(asuint(i_1.x) + asuint(int(1))), asint(asuint(i_1.y) + asuint(int(1))), size_1);
    float4 s = (((((_e16 * (1.0 - f.x)) * (1.0 - f.y)) + ((_e29 * f.x) * (1.0 - f.y))) + ((_e41 * (1.0 - f.x)) * f.y)) + ((_e55 * f.x) * f.y));
    if ((s.w > 0.0)) {
        return float4(((s.xyz * 255.0) / (s.w).xxx), s.w);
    }
    return (0.0).xxxx;
}

VertexOutput_vs vs(uint k : SV_VertexID)
{
    Corner c = (Corner)0;

    const float4 _e4 = texel((k * 3u));
    float _e11 = model[0].w;
    c.position = float4(_e4.x, (_e4.y * _e11), _e4.z, _e4.w);
    const float4 _e21 = texel(((k * 3u) + 1u));
    c.color = (_e21 * _e4.w);
    const float4 _e29 = texel(((k * 3u) + 2u));
    c.uv = _e29.xy;
    c.w = _e4.w;
    Corner _e33 = c;
    const Corner corner = _e33;
    const VertexOutput_vs corner_1 = { corner.color, corner.uv, corner.w, corner.position };
    return corner_1;
}

float4 fs(FragmentInput_fs fragmentinput_fs) : SV_Target0
{
    Corner c_1 = { fragmentinput_fs.position_1, fragmentinput_fs.color_2, fragmentinput_fs.uv_2, fragmentinput_fs.w_1 };
    float4 color = (float4)0;

    color = ((c_1.color / (c_1.w).xxxx) * 255.0);
    float _e11 = model[0].z;
    if ((_e11 > 0.0)) {
        float4 _e14 = color;
        const float4 _e16 = sample_(c_1.uv);
        color = ((_e14 * _e16) / (255.0).xxxx);
    }
    float4 _e21 = color;
    float4 b = (floor((_e21 + (0.5).xxxx)) / (255.0).xxxx);
    return float4((b.xyz * b.w), b.w);
}

// (Unity turns the depth test and clear for a reversed depth, Metal's and D3D's, not a shader's
// z: turned here, so the nearer corner is kept. `UNITY_REVERSED_Z` is HLSLSupport's.)
VertexOutput_vs unity_vs(uint k : SV_VertexID)
{
    VertexOutput_vs o = vs(k);
#if UNITY_REVERSED_Z
    o.position.z = o.position.w - o.position.z;
#endif
    return o;
}
            ENDHLSL
        }
    }
}
