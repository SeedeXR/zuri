// A 3D model's triangles on the GPU (`model.rs: Projected::corners`), for a host whose compositor
// draws the frame's stream: each corner three RGBA texels of `corners` (its clip position; its lit
// color, straight, 0 to 1; its texture coordinates), read by its vertex index (no vertex buffer,
// as the compositor's), drawn with a depth buffer into a texture of twice the model's box,
// premultiplied: the compositor's bilinear read of it at each pixel's middle is the four's
// average, the CPU's box filter.
//
// One source for every host: `zuri-import` translates it (`model_shaders`), as the compositor's.

// x, y: the texture's size; z: 1 where it is painted with `picture`; w: clip y's sign (-1 for a
// target whose first row is its top on GL: Unity's, as the compositor's `y_clip`).
@group(0) @binding(0) var<uniform> model: array<vec4f, 1>;
@group(0) @binding(1) var corners: texture_2d<f32>;   // RGBA32F, 1024 texels a row
@group(0) @binding(2) var picture: texture_2d<f32>;   // premultiplied RGBA8, a pixel at a time

// (Its color mixed across the screen, as the CPU mixes it, its texture's place for the depth, as
// the CPU's: the color sent times w, and w, each mixed for the depth, then the one over the
// other. GLSL ES has no `noperspective`.)
struct Corner {
    @builtin(position) position: vec4f,
    @location(0) color: vec4f,
    @location(1) uv: vec2f,
    @location(2) w: f32,
}

fn texel(i: u32) -> vec4f {
    return textureLoad(corners, vec2i(i32(i & 1023u), i32(i >> 10u)), 0);
}

@vertex
fn vs(@builtin(vertex_index) k: u32) -> Corner {
    var c: Corner;
    let p = texel(k * 3u);
    c.position = vec4f(p.x, p.y * model[0].w, p.z, p.w);
    c.color = texel(k * 3u + 1u) * p.w;
    c.uv = texel(k * 3u + 2u).xy;
    c.w = p.w;
    return c;
}

// The picture's pixel at (x, y), x from -1 to its width and y likewise, repeating past its
// edges, premultiplied, 0 to 255. (Kept from 0 up before `%`: GLSL ES leaves a negative's
// remainder undefined.)
fn pixel(x: i32, y: i32, size: vec2i) -> vec4f {
    let at = vec2i((x + size.x) % size.x, (y + size.y) % size.y);
    return textureLoad(picture, at, 0) * 255.0;
}

// The picture's straight color (0 to 255) at uv (0 to 1 across, v down, repeating), mixed from
// the four pixels nearest: as `model.rs: sample`.
fn sample(uv: vec2f) -> vec4f {
    let size = vec2i(textureDimensions(picture));
    let p = fract(uv) * vec2f(size) - 0.5;
    let i = vec2i(floor(p));
    let f = p - floor(p);
    let s = pixel(i.x, i.y, size) * (1.0 - f.x) * (1.0 - f.y) + pixel(i.x + 1, i.y, size) * f.x * (1.0 - f.y)
        + pixel(i.x, i.y + 1, size) * (1.0 - f.x) * f.y + pixel(i.x + 1, i.y + 1, size) * f.x * f.y;
    if s.a > 0.0 {
        return vec4f(s.rgb * 255.0 / s.a, s.a);
    }
    return vec4f(0.0);
}

@fragment
fn fs(c: Corner) -> @location(0) vec4f {
    var color = c.color / c.w * 255.0;
    if model[0].z > 0.0 {
        color = color * sample(c.uv) / 255.0;
    }
    // (Its bytes as the CPU's buffer holds them, straight, then premultiplied.)
    let b = floor(color + 0.5) / 255.0;
    return vec4f(b.rgb * b.a, b.a);
}
