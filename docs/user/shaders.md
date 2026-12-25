# Shader paints

A `ShaderPaint` fills or strokes a shape with a fragment shader you write in WGSL.

```json
{ "type": "ShaderAsset", "name": "plasma",
  "wgsl": "fn shade(uv: vec2f) -> vec4f {\n  let t = zuri.time * zuri.params.x;\n  let p = (uv - 0.5) * 6.0;\n  let v = sin(p.x + t) + sin(p.y * 1.3 - t * 0.7);\n  return vec4f(0.5 + 0.5 * cos(vec3f(0.0, 2.1, 4.2) + v), 1.0);\n}" },
...
{ "type": "Fill", "color": "#5b3df5", "children": [
  { "type": "ShaderPaint", "asset": "plasma", "p0": 1 } ] }
```

The full example is [`examples/shader.json`](../../examples/shader.json).

## What you write

One function:

```wgsl
fn shade(uv: vec2f) -> vec4f      // uv is 0..1 across the shape's bounding box, y down
```

It returns a straight-alpha color. In scope:

| Name | Type | Meaning |
|---|---|---|
| `zuri.time` | `f32` | Seconds since the instance started |
| `zuri.resolution` | `vec2f` | Size of the painted area in pixels |
| `zuri.params` | `vec4f` | The paint's `p0`..`p3` |

`p0`..`p3` are ordinary properties: key them in an animation or `Bind` them to view-model
properties to control a shader from your app.

## What the build does

`zuri build` wraps `shade` in a fragment shader, validates it with naga, and stores GLSL
ES 3.00 and HLSL translations in the file next to the WGSL. A shader that does not compile
fails the build with the compiler's message and the offending line. The HLSL is the engines':
the values a loose `float4 zuri_values[2]` (width, height, time, 0; then `p0`..`p3`), no
constant buffer of its own, so that each engine's compilers take it (since 2026-12-09: a file
built before has them in a constant buffer, which Unity does not take: build it again).

## How it runs

The reference renderer runs on the CPU and cannot execute shaders. Instead the **host**
draws the shader into a texture and the runtime composites it as the paint, so a shader
fill keeps its place in the draw order, is clipped to its shape, and blends and fades like
any other paint.

| Host | Status |
|---|---|
| Web (`ZuriPlayer`, `ShaderHost`) | Done: drawn with WebGL2 from the embedded GLSL; with `renderer: 'webgl2'` in place, in the frame's own context, no pixels read back |
| CLI (`zuri render`) | Falls back to the paint's `color` |
| Unity | Done: the importer makes a shader of each one's HLSL; the player draws it, read back for the CPU (a frame late) or, with **Gpu**, in place |
| Unreal | Done: the importer makes a material of each one's HLSL; the instance draws it, read back for the CPU (shown from the next `Render`) or, with `SetDrawOnGpu`, in place. Cooks for Mac; not yet seen in a packaged game |

Always give the `Fill` / `Stroke` a `color`: it is what shows where no GPU is available,
and for the first frame before the first shader texture arrives.

Hosts written against the C API see each shader paint as a request
(`zuri_instance_shader_request`: which shader, what size, time, parameters) and answer
with pixels (`zuri_instance_set_shader_texture`), or, drawing it on the GPU themselves with
a compositor of the frame's stream, with its size (`zuri_instance_set_shader_drawn`: the stream
then has it as an image of no pixels, of that paint, which the host's texture fills).

## Limits today
One frame of latency between a parameter change and the picture, and one readback per shader
paint per frame (fine for cards and backgrounds, not for hundreds of shader fills), on the
2D canvas; with `renderer: 'webgl2'`, neither (a frame the GPU refuses, drawn by the CPU, has
the shader paints in their own color);
no textures or other inputs to the shader yet; no shader of more than 256 KB or 1,000
`else`s, and no expression more than 1,000 operators deep (put parts of it in a `let`; a list's
items count each for itself). A shader paint inside a nested artboard
works, but every instance of that component shows the same texture (the first instance's
size and parameters), and one that comes into sight (a row scrolled into a list) shows the
paint's own color for a frame, because it asks for the texture only once it is drawn. `time` reaches the shader as a 32-bit float: after hours of
continuous running, wrap it yourself in the shader (`fract`, `sin`) for smooth motion.
