# Clips by what their source draws: alpha or brightness (plan, 2026-12-12)

The owner chose on 2026-12-12: in the engine, but **out of the lite** (auto-memory
`owner-decisions-2026-12-11`, item 3). It is for Lottie mattes that a Clip by outline cannot
make: an image matte, a gradient's brightness, and a matte layer with its own masks or mattes.

## Design

- **Schema:** a Clip property `by`, an enum `outline` (the default, as today), `alpha` or
  `brightness`. With `alpha`, what is under the Clip shows as much as its `source` draws there
  (its coverage times its alpha). With `brightness`, as much as the source is bright there (Rec.
  709 weights) times its alpha. The source is drawn as itself, its own opacity taken as 1, so a
  matte kept at opacity 0 still masks.
- **Feature:** core `masks`, on in `zuri-ffi`'s defaults (so every web build but the lite, and
  the engines' libraries), in zuri-cli and in zuri-import. Without it, such a Clip clips by its
  source's outline, as today (the lite).
- **Raster:** `Renderer::push_mask(px: &[u8], box)`, a clip of given coverage, intersected with
  the clip that is on. `Cpu` and `Recorder` pass it to the raster's clip stack, so the frame
  stream's runs come already clipped and the host compositors need no change.
- **draw.rs `clip_to`:** for such a Clip, draw the source's subtree into a scratch RGBA buffer
  the size of the scissor (a second `Raster`, the view moved by its corner), turn each pixel's
  alpha or brightness into a byte, and `push_mask` it. A source of nothing makes no mask (all
  hidden).
- **Importer (lottie.rs):** where a matte cannot be a Clip by outline (MATTES), a Clip `by`
  `alpha` or `brightness` to the matte's Node. Inverted mattes (`tt` 2 and 4) take `invert`.

## Status

- [x] schema + feature flags (`by`, key 239; core `masks`, on in zuri-ffi's defaults, the CLI and the importer)
- [x] raster `push_mask` (Cpu, Recorder, the test renderer in features.rs)
- [x] draw.rs: the source drawn offscreen (`drawn`, `draw_under`), the mask made
- [x] features.rs test `a_clip_by_what_its_source_draws` (brightness of a gradient at opacity 0, inverted, alpha, outline)
- [x] the lite measured: 99,818 (from 99,899: noise; the code is out of it); LITE_LIMIT untouched
- [x] importer: image mattes, a stroke alone, gradient and uneven brightness, inverted grays, outside a matte with masks (each matte's outermost Node, masks and all, is its drawing source)
- [x] docs: schema, format.md, parity, importing.md
- Pointer (2026-12-12): `Instance::weigh`, at each pointer event, the wheel and the step that
  follows a wheel, before `veil`, draws each Clip by drawing's source into the one pixel about the
  pointer (`drawn`, the shader requests and nested views it touches put back) and `cut` takes
  half a pixel or more as in, at that point in that step alone (the editor's picking, or a step
  later, falls back to the outlines). Only in files that have such a Clip (`File::weighs`).
