// Generated from crates/zuri-import/src/compositor.wgsl by naga: do not edit (`ZURI_BLESS=1 cargo test -p zuri-import --test compositor` writes it).

export const SAMPLERS = ["_group_0_binding_1_fs", "_group_0_binding_2_fs", "_group_0_binding_3_fs", "_group_0_binding_5_fs", "_group_0_binding_6_vs"];

export const BLOCKS = ["type_5_block_0Vertex", "type_5_block_0Fragment"];

export const VERTEX = `#version 300 es

precision highp float;
precision highp int;

uniform uint naga_vs_first_instance;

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
    uint first;
    float y_clip;
};
struct Run {
    vec4 position;
    uvec4 run;
};
layout(std140) uniform type_5_block_0Vertex { vec4 _group_0_binding_0_vs[9]; };

uniform highp sampler2D _group_0_binding_6_vs;

flat out uvec4 _vs2fs_location0;

Paint unpack() {
    vec4 w[9] = _group_0_binding_0_vs;
    return Paint(w[0].xy, w[0].z, int(w[0].w), w[1], w[2], w[3], w[4], w[5].xy, w[5].z, w[5].w, w[6], w[7], int(w[8].x), int(w[8].y), uint(w[8].z), w[8].w);
}

uvec4 bytes(vec4 t_1) {
    return uvec4(((t_1 * 255.0) + vec4(0.5)));
}

uint word(int x, int y) {
    vec4 _e5 = texelFetch(_group_0_binding_6_vs, ivec2(x, y), 0);
    uvec4 _e6 = bytes(_e5);
    return (((_e6.x | (_e6.y << 8u)) | (_e6.z << 16u)) | (_e6.w << 24u));
}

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

void main() {
    uint k = uint(gl_VertexID);
    uint n = (uint(gl_InstanceID) + naga_vs_first_instance);
    bool local = false;
    bool local_1 = false;
    bool local_2 = false;
    bool local_3 = false;
    Paint _e2 = unpack();
    uint at = (_e2.first + n);
    int column = (int((at & 511u)) * 4);
    int line = int((at >> 9u));
    uint _e13 = word(column, line);
    uint _e16 = word((column + 1), line);
    uint _e19 = word((column + 2), line);
    uint _e22 = word((column + 3), line);
    uvec4 run = uvec4(_e13, _e16, _e19, _e22);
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
    float x_2 = (right ? float(run.z) : float(run.y));
    float y_2 = (float(run.x) + (below ? 1.0 : 0.0));
    Run _tmp_return = Run(vec4((((x_2 / _e2.size.x) * 2.0) - 1.0), ((1.0 - ((y_2 / _e2.size.y) * 2.0)) * _e2.y_clip), 0.0, 1.0), run);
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
    uint first;
    float y_clip;
};
struct Run {
    vec4 position;
    uvec4 run;
};
layout(std140) uniform type_5_block_0Fragment { vec4 _group_0_binding_0_fs[9]; };

uniform highp sampler2D _group_0_binding_1_fs;

uniform highp sampler2D _group_0_binding_2_fs;

uniform highp sampler2D _group_0_binding_3_fs;

uniform highp sampler2D _group_0_binding_5_fs;

flat in uvec4 _vs2fs_location0;
layout(location = 0) out vec4 _fs2p_location0;

Paint unpack() {
    vec4 w[9] = _group_0_binding_0_fs;
    return Paint(w[0].xy, w[0].z, int(w[0].w), w[1], w[2], w[3], w[4], w[5].xy, w[5].z, w[5].w, w[6], w[7], int(w[8].x), int(w[8].y), uint(w[8].z), w[8].w);
}

uvec4 bytes(vec4 t_1) {
    return uvec4(((t_1 * 255.0) + vec4(0.5)));
}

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

vec4 byte(int x_1, int y_1) {
    vec4 _e5 = texelFetch(_group_0_binding_3_fs, ivec2(x_1, y_1), 0);
    return floor(((_e5 * 255.0) + vec4(0.5)));
}

vec4 sample_(vec2 p, vec2 size) {
    vec2 last = (size - vec2(1.0));
    vec2 xy = clamp((p - vec2(0.5)), vec2(0.0), last);
    ivec2 i = ivec2(floor(xy));
    ivec2 j = min((i + ivec2(1)), ivec2(last));
    vec2 f = (xy - vec2(i));
    vec4 _e22 = byte(i.x, i.y);
    vec4 _e25 = byte(j.x, i.y);
    vec4 _e28 = byte(i.x, i.y);
    vec4 top = (_e22 + ((_e25 - _e28) * f.x));
    vec4 _e35 = byte(i.x, j.y);
    vec4 _e38 = byte(j.x, j.y);
    vec4 _e41 = byte(i.x, j.y);
    vec4 bottom = (_e35 + ((_e38 - _e41) * f.x));
    return floor(((top + ((bottom - top) * f.y)) + vec4(0.5)));
}

float stretch(float v, vec3 s_2, float img) {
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

void main() {
    Run r = Run(gl_FragCoord, _vs2fs_location0);
    float cover = 0.0;
    vec2 q = vec2(0.0);
    vec4 c = vec4(0.0);
    float t = 0.0;
    Paint _e1 = unpack();
    vec2 frag = r.position.xy;
    vec2 at = vec2(frag.x, ((_e1.y_down != 0.0) ? frag.y : (_e1.size.y - frag.y)));
    if (((r.run.w & 2147483648u) != 0u)) {
        cover = (float((r.run.w & 255u)) / 255.0);
    } else {
        int i_1 = ((int(r.run.w) + int(at.x)) - int(r.run.y));
        vec4 _e46 = texelFetch(_group_0_binding_1_fs, ivec2((i_1 & 2047), (i_1 >> 11u)), 0);
        cover = _e46.x;
    }
    q = vec2(dot(_e1.inv0_.xyz, vec3(at, 1.0)), dot(_e1.inv1_.xyz, vec3(at, 1.0)));
    c = _e1.color;
    if ((_e1.kind == 3)) {
        if ((_e1.slice_x.z > 0.0)) {
            float _e70 = q.x;
            float _e75 = stretch(_e70, _e1.slice_x.xyz, _e1.image_size.x);
            float _e77 = q.y;
            float _e82 = stretch(_e77, _e1.slice_y.xyz, _e1.image_size.y);
            q = vec2(_e75, _e82);
        }
        vec2 _e84 = q;
        vec4 _e86 = sample_(_e84, _e1.image_size);
        vec4 x_2 = ((_e86 * floor(((clamp(_e1.opacity, 0.0, 1.0) * 255.0) + 0.5))) + vec4(128.0));
        c = (floor(((x_2 + floor((x_2 / vec4(256.0)))) / vec4(256.0))) / vec4(255.0));
    } else {
        if ((_e1.kind != 0)) {
            vec2 p0_ = _e1.ends.xy;
            vec2 g_1 = (_e1.ends.zw - p0_);
            vec2 _e120 = q;
            t = (dot((_e120 - p0_), g_1) / max(dot(g_1, g_1), 1e-12));
            if ((_e1.kind == 2)) {
                vec2 _e131 = q;
                t = (length((_e131 - p0_)) / max(_e1.radius, 1e-6));
            }
            float _e138 = t;
            int i_2 = (int(((clamp(_e138, 0.0, 1.0) * 255.0) + 0.5)) * 2);
            vec4 _e153 = texelFetch(_group_0_binding_2_fs, ivec2(i_2, _e1.row), 0);
            uvec4 _e154 = bytes(_e153);
            vec4 _e161 = texelFetch(_group_0_binding_2_fs, ivec2((i_2 + 1), _e1.row), 0);
            uvec4 _e162 = bytes(_e161);
            uvec4 ramped = uvec4((_e154.x | (_e154.y << 8u)), (_e154.z | (_e154.w << 8u)), (_e162.x | (_e162.y << 8u)), (_e162.z | (_e162.w << 8u)));
            uint d_1 = (uint(((int(at.x) * 143) + (int(at.y) * 79))) & 255u);
            c = (vec4(((ramped + uvec4(d_1)) >> uvec4(8u))) / vec4(255.0));
        }
    }
    if ((_e1.blend == 0)) {
        vec4 _e208 = c;
        float _e209 = cover;
        _fs2p_location0 = (_e208 * _e209);
        return;
    }
    vec4 _e211 = c;
    float _e218 = cover;
    vec4 x_3 = ((floor(((_e211 * 255.0) + vec4(0.5))) * floor(((_e218 * 255.0) + 0.5))) + vec4(128.0));
    vec4 _e244 = texelFetch(_group_0_binding_5_fs, ivec2(frag), 0);
    vec4 _e245 = blended(_e1.blend, (floor(((x_3 + floor((x_3 / vec4(256.0)))) / vec4(256.0))) / vec4(255.0)), _e244);
    _fs2p_location0 = _e245;
    return;
}

`;
