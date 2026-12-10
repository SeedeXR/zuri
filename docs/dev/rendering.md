# Rendering

How Zuri turns a scene into pixels today, what it costs (measured), and where it goes next.

## The reference renderer

`crates/zuri-core/src/raster.rs` + `draw.rs`. CPU, deterministic, no dependencies, runs
natively and in WebAssembly. Every other backend will be compared against its output.

Pipeline for one paint of one shape:

1. **Outline.** Geometry children give path elements (`geom::rect`, `ellipse`, `star`, or
   parsed SVG path data); text gives glyph outlines.
2. **Flatten** curves to polylines in the shape's own space. Segment count per cubic comes
   from Wang's formula for a tolerance of 0.2 device pixels (scaled by the transform).
3. **Stroke** (for a `Stroke`): each segment becomes a quad, each join a triangle, quad or
   disc, each cap a quad or disc, all wound the same way so overlaps add up under the
   non-zero rule. Trim cuts the polyline by arc length first. Stroking happens before the
   transform, so non-uniform scale stretches the pen as it should.
4. **Transform** to device pixels.
5. **Coverage.** Each edge deposits its signed area into an accumulation buffer; a running
   sum along each row gives exact fractional coverage per pixel (the font-rs /
   stb_truetype technique). No supersampling, no tessellation. Edges outside the surface
   are clipped so they still contribute winding.
6. **Feather** (optional): three box blurs of the coverage mask approximate a gaussian.
   This blurs pixels; Rive softens the path itself, which stays exact at any size.
   An offset moves the outline (and its paint) before it is rasterized. An **inner**
   feather takes a second coverage pass: the crisp outline, times one minus the blurred
   outline (moved by the offset), so the paint is strongest just inside the edge and
   nothing is drawn outside it.
7. **Composite** into premultiplied RGBA8: solid, gradient (256-entry premultiplied ramp),
   or image / shader / 3D texture (bilinear); source-over or one of 11 other separable
   blend modes; multiplied by the clip mask and bounded by the scissor.

3D `Model` nodes are rasterized by `model.rs` (perspective projection, z-buffer,
per-vertex lighting, 2x2 supersampling) into a temporary image that is composited at step 7.
For a host whose compositor draws the frame's stream, a Model can be drawn on the GPU instead
(`Instance::set_models_drawn`, `zuri_instance_set_models_drawn`): the CPU still places and lights
its vertices (`model::project`, the same for both), and the stream has an image of no pixels,
twice the model's box, keyed as a request of its triangles (`Projected::corners`), which the host
draws with `model.wgsl` into a texture with a depth buffer. The plan, and which hosts do so yet:
`memory/gpu_models.md`.

## Measured cost

Apple M4, one core, release build, 2026-11-15. Reproduce with
`target/release/zuri bench <file> [--width W --height H]`.

| Scene | Size | Render | Notes |
|---|---|---|---|
| `button` | 320x160 | 0.14 ms | idle: not rendered at all |
| `text` | 400x200 | 0.21 ms | |
| `shader` | 400x240 | 0.33 ms | CPU fallback color |
| `hello` | 400x300 | 0.48 ms | gradients, feather, blend, trim |
| `model` | 400x400 | 2.7 ms | 1,646 triangles, 2x2 supersampled (4.1 ms until 2026-11-17) |
| `button` / `text` / `hello` / `shader` | 1920x1080 | 4.6 / 4.0 / 5.7 / 6.6 ms | |
| `model` | 1920x1080 | 15.0 ms | 5.3 of it is the rest of the scene; 22.7 ms until 2026-11-17 |
| `rows` with 3 / 200 / 2000 rows that clip | 240x200 | 0.31 / 0.32 / 0.35 ms | `--set items=N`, with the example's `"clip": false` taken off its Row: a row that keeps to its box and is out of sight is not drawn (0.31 / 0.89 / 7.0 ms until 2026-11-17). As the example is, 2000 rows take 7 ms |
| `hello` in WebAssembly (Node 26) | 800x600 | 3.8 ms | |

`advance` costs 0.2 - 0.5 microseconds. Peak memory of the CLI: 4.8 MB at 400x300, 28 MB at
1920x1080. The WebAssembly player holds 3 MB after a 640x320 render.

**The cost model.** Rendering time is proportional to the pixels inside each paint's
bounding box, plus the edges. So UI-sized content is far inside a frame budget, a
full-screen 1080p layer fits in 60 Hz on one core, and 4K at 120 Hz does not. That last
case is what the GPU backend is for.

**Gradients are dithered.** The color ramp keeps 8 fractional bits and each pixel rounds
up or down by its position (a threshold that steps evenly along both axes), so a slow
ramp has no bands. It is a pure function of the pixel position: the same frame every time.
The stream carries the ramp with its fractional bits, and the WebGL2 compositor dithers it
the same way (without it, color burn, which divides by its color, was 7 levels off over a
gradient a level off).

**Idle is free.** `advance` returns `false` when nothing changed; hosts skip the render
and the upload. Measured: 0 of 600 idle frames rendered.

## Known ceilings (each has a `ponytail:` comment in the code)
- Coverage is summed pixel by pixel only in the tiles (16 pixels of a row) an edge
  crosses; every other tile of a paint's box is one value all across, which a fill passes
  over where it is none and copies an opaque color into where it is whole (since
  2026-12-09: at 2000 by 2000, `badge` 13.2 to 7.6 ms, `card` 10.5 to 5.5, `list` 17.9 to
  10.0, `hello` 11.7 to 10.8, best of three; every example's pixels the same). The mask is
  still of the whole box, held 64 rows at a time, a fill's and a clip's (a feathered paint's whole box: its
  blur crosses rows). Memory is about the 4 bytes of each pixel of the target, and a byte
  for each pixel of each clip's box (the lite wasm, measured 2026-12-02 at 2000 by 2000:
  `badge` 17 MB, 37 before the bands; `list`, one clip, 19 MB, 37 before; a frame takes
  27 ms). The buffers keep the largest size they were given: a feathered paint over the
  whole surface keeps its box's coverage for the frames after it. The memory the web player starts with is 0.33 MB (a 256 KB
  stack: `crates/zuri-ffi/build.rs`).
- Clip masks are byte masks of the clip's box (a clip that covers the surface, a mask
  the surface's size).
- Flattened contours are rebuilt every frame (geometry outlines are cached, flattening is not).
- Feather blurs the bounding box plus its reach.
- 3D is software rasterized.
- Non-zero winding is approximated per pixel by `min(|sum|, 1)`, which is exact for
  non-overlapping coverage and slightly over-covers where two edges of the same shape
  share a pixel.

## Roadmap: GPU

The research in `research/` agrees on the destination: the core emits an engine-neutral
stream and thin backends draw it with each engine's own device, so consoles and render
pipelines come for free. The plan, in order:

1. **Lift the seam** (done 2026-12-09). `draw.rs` draws through `raster::Renderer`: five
   calls (`scissor`, `set_scissor`, `push_clip`, `pop_clip`, `fill`), monomorphized.
   `raster::Cpu` (a `Raster` and its pixels) is the first implementation; a host passes its
   own to `Instance::render_with` (`features.rs: a_host_draws_through_a_renderer_of_its_own`).
2. **Sparse coverage.** Change the coverage stage to emit strips (coverage only near
   edges, solid spans elsewhere) instead of a full mask. This speeds up the CPU path and
   is the input a GPU compositor wants. Begun 2026-12-09: coverage marks the tiles an edge
   crosses (`Raster::touched`) and the CPU fill uses them. The stream itself comes with its
   first consumer (a mask of 64 rows is little memory on the CPU; the stream pays on the GPU),
   in stages: (A, done 2026-12-09: `raster::Recorder`, `Stream`, `Stream::replay`;
   `features.rs: a_frame_recorded_as_a_stream_replays_as_it_renders`, every example) a
   `Renderer` that records it: per fill, runs of a row (x0, x1, and the alpha
   bytes of tiles an edge crosses, or one value), the clip that is on already multiplied in, and
   the paint (solid, gradient, image), opacity and blend; replayed on the CPU, the same pixels
   as `render`; (B, done 2026-12-09: `Stream::encode`, `zuri_instance_record`,
   `Instance.record` in the web package; `runtime.test.mjs` composites a frame's solid fills
   from it to `render`'s pixels) the stream through the wasm ABI; (C) the WebGL2 compositor (step 3) draws it,
   src-over first, the CPU for a frame it cannot (begun 2026-12-09: `StreamCompositor` in
   `packages/web/src/compositor.ts`, solid, gradient and image fills, over; `browser.mjs`:
   `badge` and `card` within 2 levels of the CPU, `hello`, with a blend mode, left to it; the
   player's `renderer: 'webgl2'` (and `<zuri-player renderer="webgl2">`) since 2026-12-09, a
   frame the GPU cannot draw drawn by the CPU and shown as one image; the blend modes since
   2026-12-09 (a frame drawn into a texture, a blended fill reading a copy of the rows it is
   over: `hello` within 2 levels; every mode within 2 since gradients are dithered as on the
   CPU; nine-sliced images since 2026-12-09, the same pixels in the test, though a part ending on a pixel's very centre may round to the column beside); next: images kept on the GPU, `webgl2`
   the default once seen on devices).
3. **WebGL2 / WebGPU compositor** in `packages/web`: upload strips, shade and blend on the
   GPU. Shader paints then run in place (no readback; since 2026-12-09: `ShaderHost` given the
   compositor's context draws each into a texture there, `set_shader_drawn` tells the runtime,
   whose stream then has an image of no pixels, of that paint; `browser.mjs`, as the CPU's
   frame read back within 2 levels).
4. **Unity and Unreal backends** using the engine's command buffer / RDG with the same
   strip stream and HLSL versions of the same shaders. Begun 2026-12-09: the compositor's
   shader is written once, in WGSL (`crates/zuri-import/src/compositor.wgsl`), and each host's
   is what naga makes of it: the web's GLSL (`packages/web/src/compositor-shaders.ts`, checked
   by `zuri-import/tests/compositor.rs`; `ZURI_BLESS=1` writes it), and Unity's
   (`integrations/unity/Runtime/Resources/ZuriCompositor.shader`, naga's HLSL in a ShaderLab
   wrapper). To be HLSL every engine compiles, the shader takes its values as nine `vec4`s, not a
   struct (Unity's compiler makes no Metal of a constant buffer holding a struct, DXC no valid
   SPIR-V of the array unpacked; Unreal binds a loose array), no sampler (naga 30's HLSL writes
   a D3D12 sampler heap: images are sampled in the shader, as the CPU samples them), no vertex
   buffer (runs read by instance) and no integer texture (Unity on Metal makes none: whole
   numbers are put together from RGBA8 bytes). `ZuriCompositor` (Unity) draws a stream into a
   RenderTexture within 2 levels of the CPU on Metal (`Compositor_DrawsAFrameAsTheCpuRendersIt`).
   The player draws with it with **Gpu** on (2026-12-09: a RenderTexture, sRGB in a Linear
   project; a frame the GPU refuses drawn by the CPU; `Player_DrawsOnTheGpuAsTheCpuRenders`, both
   color spaces). Unreal's (2026-12-09): `Zuri::DrawStream` on the render graph, the .usf
   generated likewise (`integrations/unreal/Zuri/Shaders/Private/ZuriCompositor.usf`, naga's
   HLSL, its registers off and the array a loose parameter, in the `ZuriShaders` module loaded
   at PostConfigInit), within 3 levels of `Render` on Metal (`Zuri.Compositor`); an instance's
   `SetDrawOnGpu` draws into an sRGB render target through `ZuriPresent.usf` (straight alpha,
   decoded), what the widget and the component show (2026-12-09). No host keeps a copy of its own of where a
   paint is or of the blend modes.
5. Evaluate `vello_hybrid` (0.2.0 on crates.io as of 2026-11-15) as an alternative to
   steps 2-3 once it is API-stable. It stays behind the trait either way.

Until then, engines display a CPU-rendered texture: universal and verified, at the cost
of one upload per changed frame.
