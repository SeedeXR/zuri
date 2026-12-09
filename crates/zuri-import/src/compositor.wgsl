// The compositor's shader: draws a recorded frame (`raster::Stream`) on a GPU, one fill at a
// time, each run of its rows two triangles a row high (an instance a run: no vertex buffers, so
// any host draws it, an engine's procedural draw too). The coverage is the runtime's; the paint
// (a color, a gradient's colors, an image) is shaded here and laid over what is there, by the
// GPU's blending where it is over, else by this shader from a copy of the rows under it.
//
// One source for every host: `zuri-import` translates it (`compositor_shaders`) to GLSL ES 3.00
// for the web (`packages/web/src/compositor-shaders.ts`) and HLSL for Unity
// (`integrations/unity/Runtime/Resources/ZuriCompositor.shader`), each checked to be what this
// gives (`tests/compositor.rs`).
// ponytail: where a gradient and an image are along a fill (a nine-sliced one too), the dither,
// and the blend modes are worked out here as `Raster::compose`, `stretch`, `blend_px` and
// `blend_hsl` (crates/zuri-core/src/raster.rs) work them out on the CPU, by the rendering plan
// (the GPU shades): a change to one is a change to both (`browser.mjs` checks every blend mode,
// a dithered gradient and a nine-sliced image against the CPU).

// What a fill is painted with, and the frame (144 bytes): given as nine vec4s (`paint`, a
// plain array: what every host binds, Unreal's loose parameters too; a struct in a constant
// buffer is not), read as this (`unpack`), the whole numbers as float values (exact below 2^24:
// as bits, a small one is a subnormal, which a driver may flush to 0).
struct Paint {
    size: vec2f,       // the frame, pixels
    y_down: f32,       // 1 where the target's first row is the frame's top (D3D, Metal; Unity's on GL too, by y_clip), 0 where its last is (a WebGL canvas)
    kind: i32,         // 0 solid, 1 linear, 2 radial, 3 image
    color: vec4f,      // a solid's, premultiplied, opacity in
    inv0: vec4f,       // device pixels to the paint's: (a, c, tx), (b, d, ty)
    inv1: vec4f,
    ends: vec4f,       // a gradient's p0 and p1
    image_size: vec2f,
    radius: f32,
    opacity: f32,
    slice_x: vec4f,    // an image nine-sliced: its ends (start, end) and its box's size along x and y (none: 0)
    slice_y: vec4f,
    row: i32,          // a gradient's row in `ramp`
    blend: i32,        // 0 over, else the schema's blendMode, by what is there (`under`)
    first: u32,        // the fill's first run in `runs`
    y_clip: f32,       // clip space's y of the frame's top: 1, or -1 for a target whose first row is its top on GL (Unity's)
}

@group(0) @binding(0) var<uniform> paint: array<vec4f, 9>;

fn unpack() -> Paint {
    let w = paint;
    return Paint(
        w[0].xy, w[0].z, i32(w[0].w),
        w[1], w[2], w[3], w[4],
        w[5].xy, w[5].z, w[5].w,
        w[6], w[7],
        i32(w[8].x), i32(w[8].y), u32(w[8].z), w[8].w,
    );
}
@group(0) @binding(1) var alpha: texture_2d<f32>;  // the bytes of coverage, 2048 a row (what every WebGL2 holds)
// (Whole numbers are read from bytes, RGBA8 UNorm, the stream's own: what every GPU and engine
// loads; Unity on Metal makes no integer texture.)
@group(0) @binding(2) var ramp: texture_2d<f32>;   // a gradient's 256 colors a row, 8.8 fixed point, 16 bits a channel: 2 texels a color
@group(0) @binding(3) var image: texture_2d<f32>;    // premultiplied RGBA8, read a pixel at a time (no sampler: as the CPU samples)
@group(0) @binding(5) var under: texture_2d<f32>;  // a copy of the rows a blended fill is over
@group(0) @binding(6) var runs: texture_2d<f32>;   // the runs, 512 a row, a texel a word: (row, first pixel, the pixel after the last, coverage)

struct Run {
    @builtin(position) position: vec4f,
    // Its row, its first pixel, the pixel after its last, its coverage.
    @location(0) @interpolate(flat) run: vec4u,
}

// A texel's four bytes as a little-endian word.
fn bytes(t: vec4f) -> vec4u {
    return vec4u(t * 255.0 + 0.5);
}
fn word(x: i32, y: i32) -> u32 {
    let b = bytes(textureLoad(runs, vec2i(x, y), 0));
    return b.x | (b.y << 8u) | (b.z << 16u) | (b.w << 24u);
}

@vertex
fn vs(@builtin(vertex_index) k: u32, @builtin(instance_index) n: u32) -> Run {
    let paint = unpack();
    let at = paint.first + n;
    let column = i32(at & 511u) * 4;
    let line = i32(at >> 9u);
    let run = vec4u(word(column, line), word(column + 1, line), word(column + 2, line), word(column + 3, line));
    // Two triangles over the run's pixels, one row high.
    let right = k == 1u || k == 4u || k == 5u;
    let below = k == 2u || k == 3u || k == 5u;
    let x = select(f32(run.y), f32(run.z), right);
    let y = f32(run.x) + select(0.0, 1.0, below);
    return Run(vec4f(x / paint.size.x * 2.0 - 1.0, (1.0 - y / paint.size.y * 2.0) * paint.y_clip, 0.0, 1.0), run);
}

// The runtime's blend modes (blend_px, blend_hsl in raster.rs), on premultiplied colors.
fn lum(c: vec3f) -> f32 { return dot(c, vec3f(0.3, 0.59, 0.11)); }
fn lowest(c: vec3f) -> f32 { return min(min(c.r, c.g), c.b); }
fn highest(c: vec3f) -> f32 { return max(max(c.r, c.g), c.b); }
fn set_lum(c0: vec3f, l: f32) -> vec3f {
    var c = c0 + (l - lum(c0));
    let lo = lowest(c);
    let hi = highest(c);
    if lo < 0.0 { c = l + (c - l) * l / (l - lo); }
    if hi > 1.0 { c = l + (c - l) * (1.0 - l) / (hi - l); }
    return c;
}
fn set_sat(c: vec3f, s: f32) -> vec3f {
    let lo = lowest(c);
    let hi = highest(c);
    if hi > lo { return (c - lo) * s / (hi - lo); }
    return vec3f(0.0);
}
fn hard_light(cb: f32, cs: f32) -> f32 {
    if cs <= 0.5 { return cb * 2.0 * cs; }
    return cb + (2.0 * cs - 1.0) - cb * (2.0 * cs - 1.0);
}
fn mixed(blend: i32, cb: f32, cs: f32) -> f32 {
    switch blend {
        case 1: { return cb * cs; }
        case 2: { return cb + cs - cb * cs; }
        case 3: { return hard_light(cs, cb); }
        case 4: { return min(cb, cs); }
        case 5: { return max(cb, cs); }
        case 6: {
            if cb == 0.0 { return 0.0; }
            if cs >= 1.0 { return 1.0; }
            return min(cb / (1.0 - cs), 1.0);
        }
        case 7: {
            if cb >= 1.0 { return 1.0; }
            if cs <= 0.0 { return 0.0; }
            return 1.0 - min((1.0 - cb) / cs, 1.0);
        }
        case 8: { return hard_light(cb, cs); }
        case 9: {
            if cs <= 0.5 { return cb - (1.0 - 2.0 * cs) * cb * (1.0 - cb); }
            var g = sqrt(cb);
            if cb <= 0.25 { g = ((16.0 * cb - 12.0) * cb + 4.0) * cb; }
            return cb + (2.0 * cs - 1.0) * (g - cb);
        }
        case 10: { return abs(cb - cs); }
        case 11: { return cb + cs - 2.0 * cb * cs; }
        default: { return cs; }
    }
}
fn straight(c: vec4f) -> vec3f {
    if c.a > 0.0 { return min(c.rgb / c.a, vec3f(1.0)); }
    return vec3f(0.0);
}
fn blended(blend: i32, s: vec4f, d: vec4f) -> vec4f {
    let cs = straight(s);
    let cb = straight(d);
    var b = vec3f(mixed(blend, cb.r, cs.r), mixed(blend, cb.g, cs.g), mixed(blend, cb.b, cs.b));
    switch blend {
        case 12: { b = set_lum(set_sat(cs, highest(cb) - lowest(cb)), lum(cb)); }
        case 13: { b = set_lum(set_sat(cb, highest(cs) - lowest(cs)), lum(cb)); }
        case 14: { b = set_lum(cs, lum(cb)); }
        case 15: { b = set_lum(cb, lum(cs)); }
        default: {}
    }
    return vec4f(clamp((1.0 - d.a) * s.rgb + (1.0 - s.a) * d.rgb + s.a * d.a * b, vec3f(0.0), vec3f(1.0)), clamp(s.a + d.a - s.a * d.a, 0.0, 1.0));
}

// The image's color at `p` (its pixels), premultiplied bytes: as `sample` in raster.rs, bilinear
// between the four pixels' centres about it, clamped at its edges, each channel rounded.
fn byte(x: i32, y: i32) -> vec4f {
    return floor(textureLoad(image, vec2i(x, y), 0) * 255.0 + 0.5);
}
fn sample(p: vec2f, size: vec2f) -> vec4f {
    let last = size - 1.0;
    let xy = clamp(p - 0.5, vec2f(0.0), last);
    let i = vec2i(floor(xy));
    let j = min(i + 1, vec2i(last));
    let f = xy - vec2f(i);
    let top = byte(i.x, i.y) + (byte(j.x, i.y) - byte(i.x, i.y)) * f.x;
    let bottom = byte(i.x, j.y) + (byte(j.x, j.y) - byte(i.x, j.y)) * f.x;
    return floor(top + (bottom - top) * f.y + 0.5);
}

// Nine-slice along one axis (stretch in raster.rs): where v in a box s.z long falls in an image
// img long whose ends, s.x and s.y, keep their size (squeezed where the box is short). Where a
// part ends on a pixel's very centre, float rounding (the CPU steps along a row, this does not)
// may give that column the image's pixel beside: a seam a column over.
fn stretch(v: f32, s: vec3f, img: f32) -> f32 {
    let fit = min(img / max(s.x + s.y, 1e-6), 1.0);
    let a = s.x * fit;
    let b = s.y * fit;
    let size = s.z;
    let k = min(size / max(a + b, 1e-6), 1.0);
    let da = a * k;
    let db = b * k;
    if v < da { return min(v / k, a - 0.5); }
    if v > size - db { return max(img - (size - v) / k, img - b + 0.5); }
    return min(max(a + (v - da) * (img - a - b) / max(size - da - db, 1e-6), a + 0.5), img - b - 0.5);
}

@fragment
fn fs(r: Run) -> @location(0) vec4f {
    let paint = unpack();
    // The centre of the pixel, rows from the top, as the runtime has it.
    let frag = r.position.xy;
    let at = vec2f(frag.x, select(paint.size.y - frag.y, frag.y, paint.y_down != 0.0));
    var cover: f32;
    if (r.run.w & 0x80000000u) != 0u {
        cover = f32(r.run.w & 255u) / 255.0;
    } else {
        let i = i32(r.run.w) + i32(at.x) - i32(r.run.y);
        cover = textureLoad(alpha, vec2i(i & 2047, i >> 11u), 0).r;
    }
    var q = vec2f(dot(paint.inv0.xyz, vec3f(at, 1.0)), dot(paint.inv1.xyz, vec3f(at, 1.0)));
    var c = paint.color;
    if paint.kind == 3 {
        if paint.slice_x.z > 0.0 {
            q = vec2f(stretch(q.x, paint.slice_x.xyz, paint.image_size.x), stretch(q.y, paint.slice_y.xyz, paint.image_size.y));
        }
        // (Its opacity a byte, multiplied in with div255's rounding, as the CPU's.)
        let x = sample(q, paint.image_size) * floor(clamp(paint.opacity, 0.0, 1.0) * 255.0 + 0.5) + 128.0;
        c = floor((x + floor(x / 256.0)) / 256.0) / 255.0;
    } else if paint.kind != 0 {
        let p0 = paint.ends.xy;
        let g = paint.ends.zw - p0;
        var t = dot(q - p0, g) / max(dot(g, g), 1e-12);
        if paint.kind == 2 { t = length(q - p0) / max(paint.radius, 1e-6); }
        // (Dithered as the runtime's: its 8 fractional bits rounded by where the pixel is.)
        let i = i32(clamp(t, 0.0, 1.0) * 255.0 + 0.5) * 2;
        let rg = bytes(textureLoad(ramp, vec2i(i, paint.row), 0));
        let ba = bytes(textureLoad(ramp, vec2i(i + 1, paint.row), 0));
        let ramped = vec4u(rg.x | (rg.y << 8u), rg.z | (rg.w << 8u), ba.x | (ba.y << 8u), ba.z | (ba.w << 8u));
        let d = u32(i32(at.x) * 143 + i32(at.y) * 79) & 255u;
        c = vec4f((ramped + vec4u(d)) >> vec4u(8u)) / 255.0;
    }
    if paint.blend == 0 {
        return c * cover;
    }
    // (Blended from bytes, as the runtime blends: its color covered in whole numbers with
    // div255's rounding (exact in floats: whole numbers under 2^24, halved by powers of two),
    // then straightened; color burn, which divides by it, shows a byte's difference.)
    let x = floor(c * 255.0 + 0.5) * floor(cover * 255.0 + 0.5) + 128.0;
    return blended(paint.blend, floor((x + floor(x / 256.0)) / 256.0) / 255.0, textureLoad(under, vec2i(frag), 0));
}
