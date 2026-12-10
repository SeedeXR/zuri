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
  perspective-correct, as the CPU's texture coordinates are), z its depth over the far bound.

## Stages

1. **Core and shader** (done 2026-12-10): `model.rs` split (`project`, shared; `Projected::corners`;
   `raster_into`); `Instance::set_models_drawn`, `model_requests` (key `0x8000_0000 |` the frame's
   request number, nested artboards lent the root's list); `Renderer::records` (only a Recorder
   says yes: a render draws on the CPU); the C ABI (feature `stream`: `zuri_instance_set_models_drawn`,
   `_model_request_count`, `_model_request`, `_model_corners`, `zuri_file_image_pixels`); `model.wgsl`
   translated (`model_shaders`). Each host's generated file of it comes with that host's stage.
   Tests: `import.rs: a_model_drawn_on_the_gpu_is_a_request_where_the_cpu_draws_it`,
   `compositor.rs: the_model_shader_translates_for_every_host`, `smoke.c`.
2. **Web**: WebGL2 draws each request into a texture (RGBA8 + depth renderbuffer), into the
   compositor's map; `browser.mjs`: a model drawn on the GPU within a few levels of the CPU's.
3. **Unity**: the same with a command buffer (RenderTexture with depth), the generated ShaderLab;
   PlayMode test.
4. **Unreal**: the same on the render graph; `Zuri.Model` test.

## Open

- How close the GPU's edges are to the CPU's (its sample positions, its rounding): measure, and
  set the tests' tolerance from it, not before.
- Lighting is per vertex on both paths; colors are mixed perspective-correct on the GPU and
  across the screen on the CPU: a small difference inside a triangle; measure.
