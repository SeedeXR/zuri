// Generated from crates/zuri-import/src/compositor.wgsl by naga: do not edit (`ZURI_BLESS=1 cargo test -p zuri-import --test compositor` writes it).
Shader "Hidden/Zuri/Compositor"
{
    SubShader
    {
        Cull Off ZWrite Off ZTest Always
        HLSLINCLUDE
        #pragma target 4.5
        // (Metal alone until the others are tried: elsewhere ZuriCompositor.Supported is false.)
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

cbuffer ZuriPaint : register(b0) { float4 paint[9]; }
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

Paint ConstructPaint(float2 arg0, float arg1, int arg2, float4 arg3, float4 arg4, float4 arg5, float4 arg6, float2 arg7, float arg8, float arg9, float4 arg10, float4 arg11, int arg12, int arg13, uint arg14, float arg15) {
    Paint ret = (Paint)0;
    ret.size = arg0;
    ret.y_down = arg1;
    ret.kind = arg2;
    ret.color = arg3;
    ret.inv0_ = arg4;
    ret.inv1_ = arg5;
    ret.ends = arg6;
    ret.image_size = arg7;
    ret.radius = arg8;
    ret.opacity = arg9;
    ret.slice_x = arg10;
    ret.slice_y = arg11;
    ret.row = arg12;
    ret.blend = arg13;
    ret.first = arg14;
    ret.y_clip = arg15;
    return ret;
}

int naga_f2i32(float value) {
    return int(clamp(value, -2147483600.0, 2147483500.0));
}

uint naga_f2u32(float value) {
    return uint(clamp(value, 0.0, 4294967000.0));
}

Paint unpack()
{
    float4 w[9] = paint;
    const Paint paint_1 = ConstructPaint(w[0].xy, w[0].z, naga_f2i32(w[0].w), w[1], w[2], w[3], w[4], w[5].xy, w[5].z, w[5].w, w[6], w[7], naga_f2i32(w[8].x), naga_f2i32(w[8].y), naga_f2u32(w[8].z), w[8].w);
    return paint_1;
}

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

float4 sample_(float2 p, float2 size)
{
    float2 last = (size - (1.0).xx);
    float2 xy = clamp((p - (0.5).xx), (0.0).xx, last);
    int2 i = naga_f2i32(floor(xy));
    int2 j = min(asint(asuint(i) + asuint((int(1)).xx)), naga_f2i32(last));
    float2 f = (xy - float2(i));
    const float4 _e22 = byte(i.x, i.y);
    const float4 _e25 = byte(j.x, i.y);
    const float4 _e28 = byte(i.x, i.y);
    float4 top = (_e22 + ((_e25 - _e28) * f.x));
    const float4 _e35 = byte(i.x, j.y);
    const float4 _e38 = byte(j.x, j.y);
    const float4 _e41 = byte(i.x, j.y);
    float4 bottom = (_e35 + ((_e38 - _e41) * f.x));
    return floor(((top + ((bottom - top) * f.y)) + (0.5).xxxx));
}

float stretch(float v, float3 s_2, float img)
{
    float fit = min((img / max((s_2.x + s_2.y), 1e-6)), 1.0);
    float a = (s_2.x * fit);
    float b_1 = (s_2.y * fit);
    float size_1 = s_2.z;
    float k_1 = min((size_1 / max((a + b_1), 1e-6)), 1.0);
    float da = (a * k_1);
    float db = (b_1 * k_1);
    if ((v < da)) {
        return min((v / k_1), (a - 0.5));
    }
    if ((v > (size_1 - db))) {
        return max((img - ((size_1 - v) / k_1)), ((img - b_1) + 0.5));
    }
    return min(max((a + (((v - da) * ((img - a) - b_1)) / max(((size_1 - da) - db), 1e-6))), (a + 0.5)), ((img - b_1) - 0.5));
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

    const Paint _e2 = unpack();
    uint at = (_e2.first + n);
    int column = asint(asuint(int((at & 511u))) * asuint(int(4)));
    int line_ = int((at >> 9u));
    const uint _e13 = word(column, line_);
    const uint _e16 = word(asint(asuint(column) + asuint(int(1))), line_);
    const uint _e19 = word(asint(asuint(column) + asuint(int(2))), line_);
    const uint _e22 = word(asint(asuint(column) + asuint(int(3))), line_);
    uint4 run_2 = uint4(_e13, _e16, _e19, _e22);
    if (!((k == 1u))) {
        local = (k == 4u);
    } else {
        local = true;
    }
    bool _e32 = local;
    if (!(_e32)) {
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
    bool _e48 = local_2;
    if (!(_e48)) {
        local_3 = (k == 5u);
    } else {
        local_3 = true;
    }
    bool below = local_3;
    float x_2 = (right ? float(run_2.z) : float(run_2.y));
    float y_2 = (float(run_2.x) + (below ? 1.0 : 0.0));
    const Run run_3 = ConstructRun(float4((((x_2 / _e2.size.x) * 2.0) - 1.0), ((1.0 - ((y_2 / _e2.size.y) * 2.0)) * _e2.y_clip), 0.0, 1.0), run_2);
    const VertexOutput_vs run_3_ = { run_3.run, run_3.position };
    return run_3_;
}

float4 fs(FragmentInput_fs fragmentinput_fs) : SV_Target0
{
    Run r = { fragmentinput_fs.position_1, fragmentinput_fs.run_1 };
    float cover = (float)0;
    float2 q = (float2)0;
    float4 c = (float4)0;
    float t = (float)0;

    const Paint _e1 = unpack();
    float2 frag = r.position.xy;
    float2 at_1 = float2(frag.x, ((_e1.y_down != 0.0) ? frag.y : (_e1.size.y - frag.y)));
    if (((r.run.w & 2147483648u) != 0u)) {
        cover = (float((r.run.w & 255u)) / 255.0);
    } else {
        int i_1 = asint(asuint(asint(asuint(int(r.run.w)) + asuint(naga_f2i32(at_1.x)))) - asuint(int(r.run.y)));
        float4 _e46 = alpha.Load(int3(int2((i_1 & int(2047)), (i_1 >> 11u)), int(0)));
        cover = _e46.x;
    }
    q = float2(dot(_e1.inv0_.xyz, float3(at_1, 1.0)), dot(_e1.inv1_.xyz, float3(at_1, 1.0)));
    c = _e1.color;
    if ((_e1.kind == int(3))) {
        if ((_e1.slice_x.z > 0.0)) {
            float _e70 = q.x;
            const float _e75 = stretch(_e70, _e1.slice_x.xyz, _e1.image_size.x);
            float _e77 = q.y;
            const float _e82 = stretch(_e77, _e1.slice_y.xyz, _e1.image_size.y);
            q = float2(_e75, _e82);
        }
        float2 _e84 = q;
        const float4 _e86 = sample_(_e84, _e1.image_size);
        float4 x_3 = ((_e86 * floor(((clamp(_e1.opacity, 0.0, 1.0) * 255.0) + 0.5))) + (128.0).xxxx);
        c = (floor(((x_3 + floor((x_3 / (256.0).xxxx))) / (256.0).xxxx)) / (255.0).xxxx);
    } else {
        if ((_e1.kind != int(0))) {
            float2 p0_ = _e1.ends.xy;
            float2 g_1 = (_e1.ends.zw - p0_);
            float2 _e120 = q;
            t = (dot((_e120 - p0_), g_1) / max(dot(g_1, g_1), 1e-12));
            if ((_e1.kind == int(2))) {
                float2 _e131 = q;
                t = (length((_e131 - p0_)) / max(_e1.radius, 1e-6));
            }
            float _e138 = t;
            int i_2 = asint(asuint(naga_f2i32(((clamp(_e138, 0.0, 1.0) * 255.0) + 0.5))) * asuint(int(2)));
            float4 _e153 = ramp.Load(int3(int2(i_2, _e1.row), int(0)));
            const uint4 _e154 = bytes(_e153);
            float4 _e161 = ramp.Load(int3(int2(asint(asuint(i_2) + asuint(int(1))), _e1.row), int(0)));
            const uint4 _e162 = bytes(_e161);
            uint4 ramped = uint4((_e154.x | (_e154.y << 8u)), (_e154.z | (_e154.w << 8u)), (_e162.x | (_e162.y << 8u)), (_e162.z | (_e162.w << 8u)));
            uint d_1 = (uint(asint(asuint(asint(asuint(naga_f2i32(at_1.x)) * asuint(int(143)))) + asuint(asint(asuint(naga_f2i32(at_1.y)) * asuint(int(79)))))) & 255u);
            c = (float4(((ramped + (d_1).xxxx) >> (8u).xxxx)) / (255.0).xxxx);
        }
    }
    if ((_e1.blend == int(0))) {
        float4 _e208 = c;
        float _e209 = cover;
        return (_e208 * _e209);
    }
    float4 _e211 = c;
    float _e218 = cover;
    float4 x_4 = ((floor(((_e211 * 255.0) + (0.5).xxxx)) * floor(((_e218 * 255.0) + 0.5))) + (128.0).xxxx);
    float4 _e244 = under.Load(int3(naga_f2i32(frag), int(0)));
    const float4 _e245 = blended(_e1.blend, (floor(((x_4 + floor((x_4 / (256.0).xxxx))) / (256.0).xxxx)) / (255.0).xxxx), _e244);
    return _e245;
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
