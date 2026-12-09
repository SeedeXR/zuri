// Generated from crates/zuri-import/src/compositor.wgsl by naga: do not edit (`ZURI_BLESS=1 cargo test -p zuri-import --test compositor` writes it).
Shader "Hidden/Zuri/Compositor"
{
    SubShader
    {
        Cull Off ZWrite Off ZTest Always
        HLSLINCLUDE
        #pragma target 4.5
        // (DXC: Unity's older compiler makes no Metal of a constant buffer that holds a struct. Metal
        // alone until the others are tried: elsewhere ZuriCompositor.Supported is false.)
        #pragma use_dxc
        #pragma only_renderers metal
struct Paint {
    float2 size;
    float y_down;
    int kind;
    float4 color;
    float4 inv0_;
    float4 inv1_;
    float4 ends;
    float2 image_size;
    float radius;
    float opacity;
    float4 slice_x;
    float4 slice_y;
    int row;
    int blend;
    uint first;
    float y_clip;
};

struct Run {
    float4 position : SV_Position;
    nointerpolation uint4 run : LOC0;
};

cbuffer paint : register(b0) { Paint paint; }
Texture2D<float4> alpha : register(t1);
Texture2D<float4> ramp : register(t2);
Texture2D<float4> image : register(t3);
Texture2D<float4> under : register(t5);
Texture2D<float4> runs : register(t6);

struct VertexOutput_vs {
    nointerpolation uint4 run : LOC0;
    float4 position : SV_Position;
};

struct FragmentInput_fs {
    nointerpolation uint4 run_1 : LOC0;
    float4 position_1 : SV_Position;
};

uint4 naga_f2u32(float4 value) {
    return uint4(clamp(value, 0.0, 4294967000.0));
}

uint4 bytes(float4 t_1)
{
    return naga_f2u32(((t_1 * 255.0) + (0.5).xxxx));
}

uint word(int x, int y)
{
    float4 _e5 = runs.Load(int3(int2(x, y), int(0)));
    const uint4 _e6 = bytes(_e5);
    return (((_e6.x | (_e6.y << 8u)) | (_e6.z << 16u)) | (_e6.w << 24u));
}

float lum(float3 c_1)
{
    return dot(c_1, float3(0.3, 0.59, 0.11));
}

float lowest(float3 c_2)
{
    return min(min(c_2.x, c_2.y), c_2.z);
}

float highest(float3 c_3)
{
    return max(max(c_3.x, c_3.y), c_3.z);
}

float3 set_lum(float3 c0_, float l)
{
    float3 c_4 = (float3)0;

    const float _e2 = lum(c0_);
    c_4 = (c0_ + ((l - _e2)).xxx);
    float3 _e7 = c_4;
    const float _e8 = lowest(_e7);
    float3 _e9 = c_4;
    const float _e10 = highest(_e9);
    if ((_e8 < 0.0)) {
        float3 _e13 = c_4;
        c_4 = ((l).xxx + (((_e13 - (l).xxx) * l) / ((l - _e8)).xxx));
    }
    if ((_e10 > 1.0)) {
        float3 _e24 = c_4;
        c_4 = ((l).xxx + (((_e24 - (l).xxx) * (1.0 - l)) / ((_e10 - l)).xxx));
    }
    float3 _e35 = c_4;
    return _e35;
}

float3 set_sat(float3 c_5, float s)
{
    const float _e2 = lowest(c_5);
    const float _e3 = highest(c_5);
    if ((_e3 > _e2)) {
        return (((c_5 - (_e2).xxx) * s) / ((_e3 - _e2)).xxx);
    }
    return (0.0).xxx;
}

float hard_light(float cb, float cs)
{
    if ((cs <= 0.5)) {
        return ((cb * 2.0) * cs);
    }
    return ((cb + ((2.0 * cs) - 1.0)) - (cb * ((2.0 * cs) - 1.0)));
}

float mixed(int blend, float cb_1, float cs_1)
{
    float g = (float)0;

    switch(blend) {
        case 1: {
            return (cb_1 * cs_1);
        }
        case 2: {
            return ((cb_1 + cs_1) - (cb_1 * cs_1));
        }
        case 3: {
            const float _e7 = hard_light(cs_1, cb_1);
            return _e7;
        }
        case 4: {
            return min(cb_1, cs_1);
        }
        case 5: {
            return max(cb_1, cs_1);
        }
        case 6: {
            if ((cb_1 == 0.0)) {
                return 0.0;
            }
            if ((cs_1 >= 1.0)) {
                return 1.0;
            }
            return min((cb_1 / (1.0 - cs_1)), 1.0);
        }
        case 7: {
            if ((cb_1 >= 1.0)) {
                return 1.0;
            }
            if ((cs_1 <= 0.0)) {
                return 0.0;
            }
            return (1.0 - min(((1.0 - cb_1) / cs_1), 1.0));
        }
        case 8: {
            const float _e34 = hard_light(cb_1, cs_1);
            return _e34;
        }
        case 9: {
            if ((cs_1 <= 0.5)) {
                return (cb_1 - (((1.0 - (2.0 * cs_1)) * cb_1) * (1.0 - cb_1)));
            }
            g = sqrt(cb_1);
            if ((cb_1 <= 0.25)) {
                g = (((((16.0 * cb_1) - 12.0) * cb_1) + 4.0) * cb_1);
            }
            float _e62 = g;
            return (cb_1 + (((2.0 * cs_1) - 1.0) * (_e62 - cb_1)));
        }
        case 10: {
            return abs((cb_1 - cs_1));
        }
        case 11: {
            return ((cb_1 + cs_1) - ((2.0 * cb_1) * cs_1));
        }
        default: {
            return cs_1;
        }
    }
}

float3 straight(float4 c_6)
{
    if ((c_6.w > 0.0)) {
        return min((c_6.xyz / (c_6.w).xxx), (1.0).xxx);
    }
    return (0.0).xxx;
}

float4 blended(int blend_1, float4 s_1, float4 d)
{
    float3 b = (float3)0;

    const float3 _e3 = straight(s_1);
    const float3 _e4 = straight(d);
    const float _e7 = mixed(blend_1, _e4.x, _e3.x);
    const float _e10 = mixed(blend_1, _e4.y, _e3.y);
    const float _e13 = mixed(blend_1, _e4.z, _e3.z);
    b = float3(_e7, _e10, _e13);
    switch(blend_1) {
        case 12: {
            const float _e16 = highest(_e4);
            const float _e17 = lowest(_e4);
            const float3 _e19 = set_sat(_e3, (_e16 - _e17));
            const float _e20 = lum(_e4);
            const float3 _e21 = set_lum(_e19, _e20);
            b = _e21;
            break;
        }
        case 13: {
            const float _e22 = highest(_e3);
            const float _e23 = lowest(_e3);
            const float3 _e25 = set_sat(_e4, (_e22 - _e23));
            const float _e26 = lum(_e4);
            const float3 _e27 = set_lum(_e25, _e26);
            b = _e27;
            break;
        }
        case 14: {
            const float _e28 = lum(_e4);
            const float3 _e29 = set_lum(_e3, _e28);
            b = _e29;
            break;
        }
        case 15: {
            const float _e30 = lum(_e3);
            const float3 _e31 = set_lum(_e4, _e30);
            b = _e31;
            break;
        }
        default: {
            break;
        }
    }
    float3 _e46 = b;
    return float4(clamp(((((1.0 - d.w) * s_1.xyz) + ((1.0 - s_1.w) * d.xyz)) + ((s_1.w * d.w) * _e46)), (0.0).xxx, (1.0).xxx), clamp(((s_1.w + d.w) - (s_1.w * d.w)), 0.0, 1.0));
}

float4 byte(int x_1, int y_1)
{
    float4 _e5 = image.Load(int3(int2(x_1, y_1), int(0)));
    return floor(((_e5 * 255.0) + (0.5).xxxx));
}

int2 naga_f2i32(float2 value) {
    return int2(clamp(value, -2147483600.0, 2147483500.0));
}

float4 sample_(float2 p)
{
    float2 _e3 = paint.image_size;
    float2 last = (_e3 - (1.0).xx);
    float2 xy = clamp((p - (0.5).xx), (0.0).xx, last);
    int2 i = naga_f2i32(floor(xy));
    int2 j = min(asint(asuint(i) + asuint((int(1)).xx)), naga_f2i32(last));
    float2 f = (xy - float2(i));
    const float4 _e24 = byte(i.x, i.y);
    const float4 _e27 = byte(j.x, i.y);
    const float4 _e30 = byte(i.x, i.y);
    float4 top = (_e24 + ((_e27 - _e30) * f.x));
    const float4 _e37 = byte(i.x, j.y);
    const float4 _e40 = byte(j.x, j.y);
    const float4 _e43 = byte(i.x, j.y);
    float4 bottom = (_e37 + ((_e40 - _e43) * f.x));
    return floor(((top + ((bottom - top) * f.y)) + (0.5).xxxx));
}

float stretch(float v, float3 s_2, float img)
{
    float fit = min((img / max((s_2.x + s_2.y), 1e-6)), 1.0);
    float a = (s_2.x * fit);
    float b_1 = (s_2.y * fit);
    float size = s_2.z;
    float k_1 = min((size / max((a + b_1), 1e-6)), 1.0);
    float da = (a * k_1);
    float db = (b_1 * k_1);
    if ((v < da)) {
        return min((v / k_1), (a - 0.5));
    }
    if ((v > (size - db))) {
        return max((img - ((size - v) / k_1)), ((img - b_1) + 0.5));
    }
    return min(max((a + (((v - da) * ((img - a) - b_1)) / max(((size - da) - db), 1e-6))), (a + 0.5)), ((img - b_1) - 0.5));
}

Run ConstructRun(float4 arg0, uint4 arg1) {
    Run ret = (Run)0;
    ret.position = arg0;
    ret.run = arg1;
    return ret;
}

VertexOutput_vs vs(uint k : SV_VertexID, uint n : SV_InstanceID)
{
    bool local = (bool)0;
    bool local_1 = (bool)0;
    bool local_2 = (bool)0;
    bool local_3 = (bool)0;

    uint _e4 = paint.first;
    uint at = (_e4 + n);
    int column = asint(asuint(int((at & 511u))) * asuint(int(4)));
    int line_ = int((at >> 9u));
    const uint _e14 = word(column, line_);
    const uint _e17 = word(asint(asuint(column) + asuint(int(1))), line_);
    const uint _e20 = word(asint(asuint(column) + asuint(int(2))), line_);
    const uint _e23 = word(asint(asuint(column) + asuint(int(3))), line_);
    uint4 run_2 = uint4(_e14, _e17, _e20, _e23);
    if (!((k == 1u))) {
        local = (k == 4u);
    } else {
        local = true;
    }
    bool _e33 = local;
    if (!(_e33)) {
        local_1 = (k == 5u);
    } else {
        local_1 = true;
    }
    bool right = local_1;
    if (!((k == 2u))) {
        local_2 = (k == 3u);
    } else {
        local_2 = true;
    }
    bool _e49 = local_2;
    if (!(_e49)) {
        local_3 = (k == 5u);
    } else {
        local_3 = true;
    }
    bool below = local_3;
    float x_2 = (right ? float(run_2.z) : float(run_2.y));
    float y_2 = (float(run_2.x) + (below ? 1.0 : 0.0));
    float _e71 = paint.size.x;
    float _e80 = paint.size.y;
    float _e88 = paint.y_clip;
    const Run run_3 = ConstructRun(float4((((x_2 / _e71) * 2.0) - 1.0), ((1.0 - ((y_2 / _e80) * 2.0)) * _e88), 0.0, 1.0), run_2);
    const VertexOutput_vs run_3_ = { run_3.run, run_3.position };
    return run_3_;
}

int naga_f2i32(float value) {
    return int(clamp(value, -2147483600.0, 2147483500.0));
}

float4 fs(FragmentInput_fs fragmentinput_fs) : SV_Target0
{
    Run r = { fragmentinput_fs.position_1, fragmentinput_fs.run_1 };
    float cover = (float)0;
    float2 q = (float2)0;
    float4 c = (float4)0;
    float t = (float)0;

    float2 frag = r.position.xy;
    float _e7 = paint.size.y;
    float _e13 = paint.y_down;
    float2 at_1 = float2(frag.x, ((_e13 != 0.0) ? frag.y : (_e7 - frag.y)));
    if (((r.run.w & 2147483648u) != 0u)) {
        cover = (float((r.run.w & 255u)) / 255.0);
    } else {
        int i_1 = asint(asuint(asint(asuint(int(r.run.w)) + asuint(naga_f2i32(at_1.x)))) - asuint(int(r.run.y)));
        float4 _e49 = alpha.Load(int3(int2((i_1 & int(2047)), (i_1 >> 11u)), int(0)));
        cover = _e49.x;
    }
    float4 _e53 = paint.inv0_;
    float4 _e60 = paint.inv1_;
    q = float2(dot(_e53.xyz, float3(at_1, 1.0)), dot(_e60.xyz, float3(at_1, 1.0)));
    float4 _e69 = paint.color;
    c = _e69;
    int _e73 = paint.kind;
    if ((_e73 == int(3))) {
        float _e79 = paint.slice_x.z;
        if ((_e79 > 0.0)) {
            float _e83 = q.x;
            float4 _e86 = paint.slice_x;
            float _e91 = paint.image_size.x;
            const float _e92 = stretch(_e83, _e86.xyz, _e91);
            float _e94 = q.y;
            float4 _e97 = paint.slice_y;
            float _e102 = paint.image_size.y;
            const float _e103 = stretch(_e94, _e97.xyz, _e102);
            q = float2(_e92, _e103);
        }
        float2 _e105 = q;
        const float4 _e106 = sample_(_e105);
        float _e109 = paint.opacity;
        float4 x_3 = ((_e106 * floor(((clamp(_e109, 0.0, 1.0) * 255.0) + 0.5))) + (128.0).xxxx);
        c = (floor(((x_3 + floor((x_3 / (256.0).xxxx))) / (256.0).xxxx)) / (255.0).xxxx);
    } else {
        int _e136 = paint.kind;
        if ((_e136 != int(0))) {
            float4 _e141 = paint.ends;
            float2 p0_ = _e141.xy;
            float4 _e145 = paint.ends;
            float2 g_1 = (_e145.zw - p0_);
            float2 _e148 = q;
            t = (dot((_e148 - p0_), g_1) / max(dot(g_1, g_1), 1e-12));
            int _e158 = paint.kind;
            if ((_e158 == int(2))) {
                float2 _e161 = q;
                float _e166 = paint.radius;
                t = (length((_e161 - p0_)) / max(_e166, 1e-6));
            }
            float _e170 = t;
            int i_2 = asint(asuint(naga_f2i32(((clamp(_e170, 0.0, 1.0) * 255.0) + 0.5))) * asuint(int(2)));
            int _e184 = paint.row;
            float4 _e187 = ramp.Load(int3(int2(i_2, _e184), int(0)));
            const uint4 _e188 = bytes(_e187);
            int _e194 = paint.row;
            float4 _e197 = ramp.Load(int3(int2(asint(asuint(i_2) + asuint(int(1))), _e194), int(0)));
            const uint4 _e198 = bytes(_e197);
            uint4 ramped = uint4((_e188.x | (_e188.y << 8u)), (_e188.z | (_e188.w << 8u)), (_e198.x | (_e198.y << 8u)), (_e198.z | (_e198.w << 8u)));
            uint d_1 = (uint(asint(asuint(asint(asuint(naga_f2i32(at_1.x)) * asuint(int(143)))) + asuint(asint(asuint(naga_f2i32(at_1.y)) * asuint(int(79)))))) & 255u);
            c = (float4(((ramped + (d_1).xxxx) >> (8u).xxxx)) / (255.0).xxxx);
        }
    }
    int _e243 = paint.blend;
    if ((_e243 == int(0))) {
        float4 _e246 = c;
        float _e247 = cover;
        return (_e246 * _e247);
    }
    float4 _e249 = c;
    float _e256 = cover;
    float4 x_4 = ((floor(((_e249 * 255.0) + (0.5).xxxx)) * floor(((_e256 * 255.0) + 0.5))) + (128.0).xxxx);
    int _e268 = paint.blend;
    float4 _e284 = under.Load(int3(naga_f2i32(frag), int(0)));
    const float4 _e285 = blended(_e268, (floor(((x_4 + floor((x_4 / (256.0).xxxx))) / (256.0).xxxx)) / (255.0).xxxx), _e284);
    return _e285;
}

        ENDHLSL
        Pass
        {
            Name "Over"
            Blend One OneMinusSrcAlpha
            HLSLPROGRAM
            #pragma vertex vs
            #pragma fragment fs
            ENDHLSL
        }
        Pass
        {
            Name "Blended"
            Blend Off
            HLSLPROGRAM
            #pragma vertex vs
            #pragma fragment fs
            ENDHLSL
        }
    }
}
