// Generated from crates/zuri-import/src/compositor.wgsl by naga: do not edit (`ZURI_BLESS=1 cargo test -p zuri-import --test compositor` writes it).

export const SAMPLERS = ["_group_0_binding_1_fs", "_group_0_binding_2_fs", "_group_0_binding_3_fs", "_group_0_binding_5_fs"];

export const BLOCKS = ["Paint_block_0Vertex", "Paint_block_0Fragment"];

export const VERTEX = `#version 300 es

precision highp float;
precision highp int;

struct Paint {
    vec2 size;
    float y_down;
    int kind;
    vec4 color;
    vec4 inv0_;
    vec4 inv1_;
    vec4 ends;
    vec2 image_size;
    float radius;
    float opacity;
    vec4 slice_x;
    vec4 slice_y;
    int row;
    int blend;
    ivec2 _pad;
};
struct Run {
    vec4 position;
    uvec4 run;
};
layout(std140) uniform Paint_block_0Vertex { Paint _group_0_binding_0_vs; };

layout(location = 0) in uvec4 _p2vs_location0;
flat out uvec4 _vs2fs_location0;

float lum(vec3 c_1) {
    return dot(c_1, vec3(0.3, 0.59, 0.11));
}

float lowest(vec3 c_2) {
    return min(min(c_2.x, c_2.y), c_2.z);
}

float highest(vec3 c_3) {
    return max(max(c_3.x, c_3.y), c_3.z);
}

vec3 set_lum(vec3 c0_, float l) {
    vec3 c_4 = vec3(0.0);
    float _e2 = lum(c0_);
    c_4 = (c0_ + vec3((l - _e2)));
    vec3 _e7 = c_4;
    float _e8 = lowest(_e7);
    vec3 _e9 = c_4;
    float _e10 = highest(_e9);
    if ((_e8 < 0.0)) {
        vec3 _e13 = c_4;
        c_4 = (vec3(l) + (((_e13 - vec3(l)) * l) / vec3((l - _e8))));
    }
    if ((_e10 > 1.0)) {
        vec3 _e24 = c_4;
        c_4 = (vec3(l) + (((_e24 - vec3(l)) * (1.0 - l)) / vec3((_e10 - l))));
    }
    vec3 _e35 = c_4;
    return _e35;
}

vec3 set_sat(vec3 c_5, float s) {
    float _e2 = lowest(c_5);
    float _e3 = highest(c_5);
    if ((_e3 > _e2)) {
        return (((c_5 - vec3(_e2)) * s) / vec3((_e3 - _e2)));
    }
    return vec3(0.0);
}

float hard_light(float cb, float cs) {
    if ((cs <= 0.5)) {
        return ((cb * 2.0) * cs);
    }
    return ((cb + ((2.0 * cs) - 1.0)) - (cb * ((2.0 * cs) - 1.0)));
}

float mixed(int blend, float cb_1, float cs_1) {
    float g = 0.0;
    switch(blend) {
        case 1: {
            return (cb_1 * cs_1);
        }
        case 2: {
            return ((cb_1 + cs_1) - (cb_1 * cs_1));
        }
        case 3: {
            float _e7 = hard_light(cs_1, cb_1);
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
            float _e34 = hard_light(cb_1, cs_1);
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

vec3 straight(vec4 c_6) {
    if ((c_6.w > 0.0)) {
        return min((c_6.xyz / vec3(c_6.w)), vec3(1.0));
    }
    return vec3(0.0);
}

vec4 blended(int blend_1, vec4 s_1, vec4 d) {
    vec3 b = vec3(0.0);
    vec3 _e3 = straight(s_1);
    vec3 _e4 = straight(d);
    float _e7 = mixed(blend_1, _e4.x, _e3.x);
    float _e10 = mixed(blend_1, _e4.y, _e3.y);
    float _e13 = mixed(blend_1, _e4.z, _e3.z);
    b = vec3(_e7, _e10, _e13);
    switch(blend_1) {
        case 12: {
            float _e16 = highest(_e4);
            float _e17 = lowest(_e4);
            vec3 _e19 = set_sat(_e3, (_e16 - _e17));
            float _e20 = lum(_e4);
            vec3 _e21 = set_lum(_e19, _e20);
            b = _e21;
            break;
        }
        case 13: {
            float _e22 = highest(_e3);
            float _e23 = lowest(_e3);
            vec3 _e25 = set_sat(_e4, (_e22 - _e23));
            float _e26 = lum(_e4);
            vec3 _e27 = set_lum(_e25, _e26);
            b = _e27;
            break;
        }
        case 14: {
            float _e28 = lum(_e4);
            vec3 _e29 = set_lum(_e3, _e28);
            b = _e29;
            break;
        }
        case 15: {
            float _e30 = lum(_e3);
            vec3 _e31 = set_lum(_e4, _e30);
            b = _e31;
            break;
        }
        default: {
            break;
        }
    }
    vec3 _e46 = b;
    return vec4(clamp(((((1.0 - d.w) * s_1.xyz) + ((1.0 - s_1.w) * d.xyz)) + ((s_1.w * d.w) * _e46)), vec3(0.0), vec3(1.0)), clamp(((s_1.w + d.w) - (s_1.w * d.w)), 0.0, 1.0));
}

float stretch(float v, vec3 s_2, float img) {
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

void main() {
    uint k = uint(gl_VertexID);
    uvec4 run = _p2vs_location0;
    bool local = false;
    bool local_1 = false;
    bool local_2 = false;
    bool local_3 = false;
    if (!((k == 1u))) {
        local = (k == 4u);
    } else {
        local = true;
    }
    bool _e10 = local;
    if (!(_e10)) {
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
    bool _e26 = local_2;
    if (!(_e26)) {
        local_3 = (k == 5u);
    } else {
        local_3 = true;
    }
    bool below = local_3;
    float x = (right ? float(run.z) : float(run.y));
    float y = (float(run.x) + (below ? 1.0 : 0.0));
    float _e48 = _group_0_binding_0_vs.size.x;
    float _e57 = _group_0_binding_0_vs.size.y;
    Run _tmp_return = Run(vec4((((x / _e48) * 2.0) - 1.0), (1.0 - ((y / _e57) * 2.0)), 0.0, 1.0), run);
    gl_Position = _tmp_return.position;
    _vs2fs_location0 = _tmp_return.run;
    return;
}

`;

export const FRAGMENT = `#version 300 es

precision highp float;
precision highp int;

struct Paint {
    vec2 size;
    float y_down;
    int kind;
    vec4 color;
    vec4 inv0_;
    vec4 inv1_;
    vec4 ends;
    vec2 image_size;
    float radius;
    float opacity;
    vec4 slice_x;
    vec4 slice_y;
    int row;
    int blend;
    ivec2 _pad;
};
struct Run {
    vec4 position;
    uvec4 run;
};
layout(std140) uniform Paint_block_0Fragment { Paint _group_0_binding_0_fs; };

uniform highp sampler2D _group_0_binding_1_fs;

uniform highp usampler2D _group_0_binding_2_fs;

uniform highp sampler2D _group_0_binding_3_fs;

uniform highp sampler2D _group_0_binding_5_fs;

flat in uvec4 _vs2fs_location0;
layout(location = 0) out vec4 _fs2p_location0;

float lum(vec3 c_1) {
    return dot(c_1, vec3(0.3, 0.59, 0.11));
}

float lowest(vec3 c_2) {
    return min(min(c_2.x, c_2.y), c_2.z);
}

float highest(vec3 c_3) {
    return max(max(c_3.x, c_3.y), c_3.z);
}

vec3 set_lum(vec3 c0_, float l) {
    vec3 c_4 = vec3(0.0);
    float _e2 = lum(c0_);
    c_4 = (c0_ + vec3((l - _e2)));
    vec3 _e7 = c_4;
    float _e8 = lowest(_e7);
    vec3 _e9 = c_4;
    float _e10 = highest(_e9);
    if ((_e8 < 0.0)) {
        vec3 _e13 = c_4;
        c_4 = (vec3(l) + (((_e13 - vec3(l)) * l) / vec3((l - _e8))));
    }
    if ((_e10 > 1.0)) {
        vec3 _e24 = c_4;
        c_4 = (vec3(l) + (((_e24 - vec3(l)) * (1.0 - l)) / vec3((_e10 - l))));
    }
    vec3 _e35 = c_4;
    return _e35;
}

vec3 set_sat(vec3 c_5, float s) {
    float _e2 = lowest(c_5);
    float _e3 = highest(c_5);
    if ((_e3 > _e2)) {
        return (((c_5 - vec3(_e2)) * s) / vec3((_e3 - _e2)));
    }
    return vec3(0.0);
}

float hard_light(float cb, float cs) {
    if ((cs <= 0.5)) {
        return ((cb * 2.0) * cs);
    }
    return ((cb + ((2.0 * cs) - 1.0)) - (cb * ((2.0 * cs) - 1.0)));
}

float mixed(int blend, float cb_1, float cs_1) {
    float g = 0.0;
    switch(blend) {
        case 1: {
            return (cb_1 * cs_1);
        }
        case 2: {
            return ((cb_1 + cs_1) - (cb_1 * cs_1));
        }
        case 3: {
            float _e7 = hard_light(cs_1, cb_1);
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
            float _e34 = hard_light(cb_1, cs_1);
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

vec3 straight(vec4 c_6) {
    if ((c_6.w > 0.0)) {
        return min((c_6.xyz / vec3(c_6.w)), vec3(1.0));
    }
    return vec3(0.0);
}

vec4 blended(int blend_1, vec4 s_1, vec4 d) {
    vec3 b = vec3(0.0);
    vec3 _e3 = straight(s_1);
    vec3 _e4 = straight(d);
    float _e7 = mixed(blend_1, _e4.x, _e3.x);
    float _e10 = mixed(blend_1, _e4.y, _e3.y);
    float _e13 = mixed(blend_1, _e4.z, _e3.z);
    b = vec3(_e7, _e10, _e13);
    switch(blend_1) {
        case 12: {
            float _e16 = highest(_e4);
            float _e17 = lowest(_e4);
            vec3 _e19 = set_sat(_e3, (_e16 - _e17));
            float _e20 = lum(_e4);
            vec3 _e21 = set_lum(_e19, _e20);
            b = _e21;
            break;
        }
        case 13: {
            float _e22 = highest(_e3);
            float _e23 = lowest(_e3);
            vec3 _e25 = set_sat(_e4, (_e22 - _e23));
            float _e26 = lum(_e4);
            vec3 _e27 = set_lum(_e25, _e26);
            b = _e27;
            break;
        }
        case 14: {
            float _e28 = lum(_e4);
            vec3 _e29 = set_lum(_e3, _e28);
            b = _e29;
            break;
        }
        case 15: {
            float _e30 = lum(_e3);
            vec3 _e31 = set_lum(_e4, _e30);
            b = _e31;
            break;
        }
        default: {
            break;
        }
    }
    vec3 _e46 = b;
    return vec4(clamp(((((1.0 - d.w) * s_1.xyz) + ((1.0 - s_1.w) * d.xyz)) + ((s_1.w * d.w) * _e46)), vec3(0.0), vec3(1.0)), clamp(((s_1.w + d.w) - (s_1.w * d.w)), 0.0, 1.0));
}

float stretch(float v, vec3 s_2, float img) {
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

void main() {
    Run r = Run(gl_FragCoord, _vs2fs_location0);
    float cover = 0.0;
    vec2 q = vec2(0.0);
    vec4 c = vec4(0.0);
    float t = 0.0;
    vec2 frag = r.position.xy;
    float _e7 = _group_0_binding_0_fs.size.y;
    float _e13 = _group_0_binding_0_fs.y_down;
    vec2 at = vec2(frag.x, ((_e13 != 0.0) ? frag.y : (_e7 - frag.y)));
    if (((r.run.w & 2147483648u) != 0u)) {
        cover = (float((r.run.w & 255u)) / 255.0);
    } else {
        int i = ((int(r.run.w) + int(at.x)) - int(r.run.y));
        vec4 _e49 = texelFetch(_group_0_binding_1_fs, ivec2((i & 2047), (i >> 11u)), 0);
        cover = _e49.x;
    }
    vec4 _e53 = _group_0_binding_0_fs.inv0_;
    vec4 _e60 = _group_0_binding_0_fs.inv1_;
    q = vec2(dot(_e53.xyz, vec3(at, 1.0)), dot(_e60.xyz, vec3(at, 1.0)));
    vec4 _e69 = _group_0_binding_0_fs.color;
    c = _e69;
    int _e73 = _group_0_binding_0_fs.kind;
    if ((_e73 == 3)) {
        float _e79 = _group_0_binding_0_fs.slice_x.z;
        if ((_e79 > 0.0)) {
            float _e83 = q.x;
            vec4 _e86 = _group_0_binding_0_fs.slice_x;
            float _e91 = _group_0_binding_0_fs.image_size.x;
            float _e92 = stretch(_e83, _e86.xyz, _e91);
            float _e94 = q.y;
            vec4 _e97 = _group_0_binding_0_fs.slice_y;
            float _e102 = _group_0_binding_0_fs.image_size.y;
            float _e103 = stretch(_e94, _e97.xyz, _e102);
            q = vec2(_e92, _e103);
        }
        vec2 _e107 = q;
        vec2 _e110 = _group_0_binding_0_fs.image_size;
        vec4 _e113 = textureLod(_group_0_binding_3_fs, vec2((_e107 / _e110)), 0.0);
        float _e116 = _group_0_binding_0_fs.opacity;
        c = (_e113 * _e116);
    } else {
        int _e120 = _group_0_binding_0_fs.kind;
        if ((_e120 != 0)) {
            vec4 _e125 = _group_0_binding_0_fs.ends;
            vec2 p0_ = _e125.xy;
            vec4 _e129 = _group_0_binding_0_fs.ends;
            vec2 g_1 = (_e129.zw - p0_);
            vec2 _e132 = q;
            t = (dot((_e132 - p0_), g_1) / max(dot(g_1, g_1), 1e-12));
            int _e142 = _group_0_binding_0_fs.kind;
            if ((_e142 == 2)) {
                vec2 _e145 = q;
                float _e150 = _group_0_binding_0_fs.radius;
                t = (length((_e145 - p0_)) / max(_e150, 1e-6));
            }
            float _e155 = t;
            int _e166 = _group_0_binding_0_fs.row;
            uvec4 ramped = texelFetch(_group_0_binding_2_fs, ivec2(int(((clamp(_e155, 0.0, 1.0) * 255.0) + 0.5)), _e166), 0);
            uint d_1 = (uint(((int(at.x) * 143) + (int(at.y) * 79))) & 255u);
            c = (vec4(((ramped + uvec4(d_1)) >> uvec4(8u))) / vec4(255.0));
        }
    }
    int _e193 = _group_0_binding_0_fs.blend;
    if ((_e193 == 0)) {
        vec4 _e196 = c;
        float _e197 = cover;
        _fs2p_location0 = (_e196 * _e197);
        return;
    }
    vec4 _e199 = c;
    float _e206 = cover;
    vec4 x = ((floor(((_e199 * 255.0) + vec4(0.5))) * floor(((_e206 * 255.0) + 0.5))) + vec4(128.0));
    int _e218 = _group_0_binding_0_fs.blend;
    vec4 _e234 = texelFetch(_group_0_binding_5_fs, ivec2(frag), 0);
    vec4 _e235 = blended(_e218, (floor(((x + floor((x / vec4(256.0)))) / vec4(256.0))) / vec4(255.0)), _e234);
    _fs2p_location0 = _e235;
    return;
}

`;
