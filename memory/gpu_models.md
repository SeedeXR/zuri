# GPU model rendering (Milestone 3's 3D line): the plan

Begun 2026-12-10 (the owner said "proceed" with this, GPU model rendering, as the next item). A
plan of stages, each one unit of the review-then-push loop. Keep it current: what is done, what
was decided and why, what is next.

## Where it starts

In every GPU compositor today (web WebGL2, Unity, Unreal) a 3D Model is rasterized on the CPU each
frame (`model.rs: render`: posed, rotated, projected, lit per vertex, 2x2 supersampled, a z-buffer)
and sent in the frame's stream as an image of pixels, which the host uploads. The GPU path should
draw the triangles itself.

## Decisions

- **The CPU keeps the vertex work.** Posing (skin, morphs), rotation, projection and the light are
  per vertex and cheap; the GPU only rasterizes. So a model is placed and lit the same on both
  paths, and the shader stays small. `model.rs` splits `render` into a projection both use and the
  CPU raster.
- **A model is a texture in the shader-paint map.** The stream's image for a Model drawn on the GPU
  has no pixels and, in its third word, a key the host's texture map holds (shader paints use
  their ShaderPaint + 1; a model uses `0x8000_0000 | node`, + 1). The compositors look textures up
  by that word already: no compositor change.
- **The same rules as the compositor's shader.** One WGSL (`crates/zuri-import/src/model.wgsl`),
  naga's GLSL and HLSL generated and checked as the compositor's. No vertex buffer: the corners are
  read from an RGBA32F texture by vertex index (each corner three texels: clip position; lit color,
  straight; texture coordinates); the indexed mesh is expanded to corners on the CPU. No sampler:
  the model's texture read a pixel at a time, mixed as `model.rs: sample` does.
- **Supersampled as the CPU.** Drawn at twice the size with a depth buffer, premultiplied; the
  compositor samples that image at the middle of each 2 x 2 (its bilinear read there is the four's
  average): the CPU's box filter.
- **Depth.** Each corner's clip w is its depth from the camera (so the GPU's interpolation is
  perspective-correct, as the CPU's texture coordinates are), z its depth over the far bound (its
  deepest corner's). Colors are mixed across the screen, as the CPU's: sent times w, with w, and
  divided in the fragment.
- **The host's limit.** `set_models_drawn(most)`: the largest texture side its GPU makes; a model
  whose texture (twice its box) or corners' texture would pass it is drawn on the CPU.

## Stages

1. **Core and shader** (done 2026-12-10): `model.rs` split (`project`, shared; `Projected::corners`;
   `raster_into`); `Instance::set_models_drawn`, `model_requests` (key `0x8000_0000 |` the frame's
   request number, nested artboards lent the root's list); `Renderer::records` (only a Recorder
   says yes: a render draws on the CPU); the C ABI (feature `stream`: `zuri_instance_set_models_drawn`,
   `_model_request_count`, `_model_request`, `_model_corners`, `zuri_file_image_pixels`); `model.wgsl`
   translated (`model_shaders`). Each host's generated file of it comes with that host's stage.
   Tests: `import.rs: a_model_drawn_on_the_gpu_is_a_request_where_the_cpu_draws_it`,
   `compositor.rs: the_model_shader_translates_for_every_host`, `smoke.c`.
2. **Web** (done 2026-12-10): `packages/web/src/models.ts: ModelHost` (each request into an RGBA8
   texture with a DEPTH_COMPONENT24 renderbuffer; corners as RGBA32F, 1024 texels a row; the
   picture from `ZuriFile.imagePixels`, uploaded once; clip y's sign -1, as WebGL's render target
   has its first row at the bottom and the compositor reads the first as the top; its uniform
   block on binding 1, apart from the compositor's 0); `model-shaders.ts` generated
   (`compositor.rs: the_web_model_shader_is_the_wgsl_translated`); the player turns models on with
   `renderer: 'webgl2'` and passes their textures in the shader paints' map.
   `browser.mjs`: measured on the M4's Chrome: no pixel more than 24 apart of 40,000, 1 at the
   most (2 before the colors were mixed across the screen, as the CPU's; the check allows 0.5 %
   at edges, for other GPUs). Mutation: no draw failed it (9,707). On review: the host's largest
   texture side passed to `set_models_drawn` (a model past it on the CPU, not the whole frame);
   the far bound from the deepest corner; a picture past the GPU's textures left out (lit colors);
   the color mixed screen-linear (sent times w, and w: GLSL ES has no `noperspective`).
3. **Unity** (done 2026-12-10): `ZuriModels.cs` (each request into a RenderTexture with depth by a
   command buffer, its corners an RGBAFloat texture per model: the buffer runs after the loop);
   `Resources/ZuriModel.shader` generated (`compositor.rs: unitys_model_shader_is_the_wgsl_translated`),
   a loose `float4 model[1]`; the player turns it on with `SystemInfo.maxTextureSize`. **Unity turns
   the depth test and its clear for a reversed depth (Metal, D3D), not a shader's z:** the wrapper's
   `unity_vs` turns z (`UNITY_REVERSED_Z`, which needs `#include "HLSLSupport.cginc"` in an
   HLSLPROGRAM: without it the far faces won, 33,264 pixels apart). `ZTest Less`: a tie the first
   drawn, as the CPU and the web. PlayMode `Player_DrawsModelsOnTheGpuAsTheCpuRenders`: 0 of
   160,000 more than 24 apart, 14 at the most, Gamma and Linear. On review: the core sends a model
   whose picture passes `most` to the CPU (the hosts' own checks dropped).
4. **Unreal** (done 2026-12-10): `Zuri::DrawModel` (an RDG pass: corners uploaded RGBA32F, the
   picture a transient UTexture2D cached by asset, `GWhiteTexture` where none; its own depth
   target cleared to 1, `CF_Less`: Unreal turns nothing of the plugin's own state, so no z turn);
   `UZuriInstance::DrawModels`; `Shaders/Private/ZuriModel.usf` generated (`compositor.rs:
   unreal()` shared with the compositor's); `y_clip` 1. Models are on only around the instance's
   own records (`set_models_drawn(GMaxTextureDimensions)`, then 0), so a caller's `Record` has
   their pixels. `Zuri.Model`: 0 of 160,000 more than 24 apart, 14 at the most. On review:
   `set_models_drawn` no longer marks the instance changed (the frame is the same either way; set
   each frame it kept an idle scene awake, `Zuri.Button` and `Zuri.Keys` caught it).

## Open

- How close the GPU's edges are to the CPU's (its sample positions, its rounding): measure, and
  set the tests' tolerance from it, not before.
- Lighting is per vertex on both paths, colors mixed across the screen on both (stage 2).
