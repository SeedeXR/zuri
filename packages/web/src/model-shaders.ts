// Generated from crates/zuri-import/src/model.wgsl by naga: do not edit (`ZURI_BLESS=1 cargo test -p zuri-import --test compositor` writes it).

export const SAMPLERS = ["_group_0_binding_2_fs", "_group_0_binding_1_vs"];

export const BLOCKS = ["type_1_block_0Vertex", "type_1_block_0Fragment"];

export const VERTEX = `#version 300 es

precision highp float;
precision highp int;

struct Corner {
    vec4 position;
    vec4 color;
    vec2 uv;
    float w;
};
layout(std140) uniform type_1_block_0Vertex { vec4 _group_0_binding_0_vs[1]; };

uniform highp sampler2D _group_0_binding_1_vs;

smooth out vec4 _vs2fs_location0;
smooth out vec2 _vs2fs_location1;
smooth out float _vs2fs_location2;

vec4 texel(uint i) {
    vec4 _e10 = texelFetch(_group_0_binding_1_vs, ivec2(int((i & 1023u)), int((i >> 10u))), 0);
    return _e10;
}

void main() {
    uint k = uint(gl_VertexID);
    Corner c = Corner(vec4(0.0), vec4(0.0), vec2(0.0), 0.0);
    vec4 _e4 = texel((k * 3u));
    float _e11 = _group_0_binding_0_vs[0].w;
    c.position = vec4(_e4.x, (_e4.y * _e11), _e4.z, _e4.w);
    vec4 _e21 = texel(((k * 3u) + 1u));
    c.color = (_e21 * _e4.w);
    vec4 _e29 = texel(((k * 3u) + 2u));
    c.uv = _e29.xy;
    c.w = _e4.w;
    Corner _e33 = c;
    gl_Position = _e33.position;
    _vs2fs_location0 = _e33.color;
    _vs2fs_location1 = _e33.uv;
    _vs2fs_location2 = _e33.w;
    return;
}

`;

export const FRAGMENT = `#version 300 es

precision highp float;
precision highp int;

struct Corner {
    vec4 position;
    vec4 color;
    vec2 uv;
    float w;
};
layout(std140) uniform type_1_block_0Fragment { vec4 _group_0_binding_0_fs[1]; };

uniform highp sampler2D _group_0_binding_2_fs;

smooth in vec4 _vs2fs_location0;
smooth in vec2 _vs2fs_location1;
smooth in float _vs2fs_location2;
layout(location = 0) out vec4 _fs2p_location0;

vec4 pixel(int x, int y, ivec2 size) {
    ivec2 at = ivec2(((x + size.x) % size.x), ((y + size.y) % size.y));
    vec4 _e14 = texelFetch(_group_0_binding_2_fs, at, 0);
    return (_e14 * 255.0);
}

vec4 sample_(vec2 uv) {
    ivec2 size_1 = ivec2(uvec2(textureSize(_group_0_binding_2_fs, 0).xy));
    vec2 p = ((fract(uv) * vec2(size_1)) - vec2(0.5));
    ivec2 i_1 = ivec2(floor(p));
    vec2 f = (p - floor(p));
    vec4 _e16 = pixel(i_1.x, i_1.y, size_1);
    vec4 _e29 = pixel((i_1.x + 1), i_1.y, size_1);
    vec4 _e41 = pixel(i_1.x, (i_1.y + 1), size_1);
    vec4 _e55 = pixel((i_1.x + 1), (i_1.y + 1), size_1);
    vec4 s = (((((_e16 * (1.0 - f.x)) * (1.0 - f.y)) + ((_e29 * f.x) * (1.0 - f.y))) + ((_e41 * (1.0 - f.x)) * f.y)) + ((_e55 * f.x) * f.y));
    if ((s.w > 0.0)) {
        return vec4(((s.xyz * 255.0) / vec3(s.w)), s.w);
    }
    return vec4(0.0);
}

void main() {
    Corner c_1 = Corner(gl_FragCoord, _vs2fs_location0, _vs2fs_location1, _vs2fs_location2);
    vec4 color = vec4(0.0);
    color = ((c_1.color / vec4(c_1.w)) * 255.0);
    float _e11 = _group_0_binding_0_fs[0].z;
    if ((_e11 > 0.0)) {
        vec4 _e14 = color;
        vec4 _e16 = sample_(c_1.uv);
        color = ((_e14 * _e16) / vec4(255.0));
    }
    vec4 _e21 = color;
    vec4 b = (floor((_e21 + vec4(0.5))) / vec4(255.0));
    _fs2p_location0 = vec4((b.xyz * b.w), b.w);
    return;
}

`;
