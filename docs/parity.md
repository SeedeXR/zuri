# Feature parity with Rive

The goal is every Rive feature. This table is the honest state of that goal.

- **Done** - implemented and driven by an automated test (named in the last column).
- **Partial** - works within the stated limits.
- **Planned** - not started. Nothing in this state should be assumed to work.

Rive's feature list is taken from its public documentation as summarised in `research/`.
Last updated 2026-11-30.

## Drawing

| Feature | Status | Notes / proof |
|---|---|---|
| Artboards | Done | `runtime.rs` |
| Groups (nodes), transforms, opacity inheritance | Done | `features.rs: opacity_multiplies_down_the_tree...` |
| Rectangle (with corner radius), ellipse, polygon, star | Done | `features.rs: geometry_kinds_and_stroke_options` |
| Pen paths (lines, cubics, quadratics, arcs) | Done | SVG path data; `geom.rs: svg_path_commands` |
| Solid fills and strokes | Done | goldens |
| Linear and radial gradients (animatable stops) | Done | `raster.rs`, goldens |
| Fill rules (non-zero, even-odd, clockwise) | Done | `features.rs`, `raster.rs` |
| Stroke caps (butt, round, square) and joins (miter, round, bevel) | Done | `geom.rs: trim_and_stroke`; miter limit fixed at 4 |
| Trim path | Done | Sequential and synced modes, offset with wrap-around (`features.rs: synced_trim...`). |
| Dashes (with animatable offset) | Done | `features.rs: dashed_strokes...`, `geom.rs: dash_cuts_by_arc_length` |
| Blend modes | Done | The 16 W3C modes: 12 separable, plus hue, saturation, color, luminosity (`raster.rs` test against hand-worked values). |
| Clipping by a shape | Done | To a Shape's outline (non-zero or even-odd), or `invert`ed to all but it (`features.rs: clip_restricts_a_subtree...`). |
| Feather (soft edges, glows, shadows) | Done | Gaussian feather of a paint's coverage, outward or inward (`featherInner`), with an offset (`featherX`, `featherY`) (`raster.rs`, `features.rs: synced_trim...`). Blurred pixels, not Rive's analytic feather: see `docs/dev/rendering.md`. |
| Images | Partial | Draws host-decoded pixels (`features.rs: images_draw...`). No mesh deformation of images. |
| Nested artboards (components) | Partial | Live instances that play the state machine or animation the parent names (`play`), receive pointer input, bubble their events to the host, and take data from the parent's view model (`Bind` with `into`) (`features.rs: nested_artboards...`). The host reads and writes a nested artboard's view model by path, `card/title` (`features.rs: the_host_reaches...`, web `runtime.test.mjs`). With a `count` it is a list of components (row "Lists"). |
| Text | Partial | Wrapping, or not (`noWrap`); alignment across and down (`verticalAlign`); a box with `overflow` (hidden, clipped, ellipsis, fit); line height, letter and paragraph spacing (`runtime.rs: text_keeps_to_its_box`); bound strings; animatable variable-font weight (`runtime.rs: text_lays_out...`); `Run`s: several fonts, sizes, weights and paints in one text (`runtime.rs: text_runs...`). Pair kerning from the font (`runtime.rs: letters_are_kerned...`). Text on a path: `follow` a Shape's outline (`runtime.rs: text_follows...`, `examples/badge.json`). Modifiers: a range of characters, letters, words or lines (parts of the text or by index, with an offset, a falloff along a line or a curve, `strength`, `invert`, for the text or one Run) moved, turned, sized about an origin and faded (`runtime.rs: modifiers_change...`, `examples/typing.json`). Rive's text was read on 2026-11-29 (rive.app/docs/editor/text/text-overview and /text-modifiers). Not there: of modifiers, several ranges for one group with their modes and clamp, variable-font axes, and Follow Path as a modifier (a Text has `follow`); text input, ligatures or complex-script shaping, styles shared between runs, the break modes (break all), `trim` of the first line's top and the last one's bottom, fitting that keeps the baseline; a variable font's kerning does not follow its weight. |
| Fonts | Partial | Embedded TTF / OTF; glyph subsetting at build time for TrueType outlines, variable fonts included (`glyphs`; `import.rs: a_font_with_glyphs...`). No subsetting of CFF fonts, no fallback fonts. |
| Draw order / z-index animation, solos | Done | `order` on any drawable (animatable, hit-testing follows it) and `solo` on a Node (keyable; hidden children take no input) (`features.rs: order_rearranges...`). Order is among siblings; Rive's draw rules can also move an object across groups. |
| N-slicing | Done | `sliceLeft` / `sliceTop` / `sliceRight` / `sliceBottom` on an Image (`features.rs: nine_sliced_images...`). Images only, one stretch region per axis. |
| Layout (flexbox), scrolling | Partial | `Layout`: a row or a column with `gap`, `padding`, `justify`, `alignItems`, sizes that fit the content, `grow` and `stretch` for Layouts inside Layouts, a painted box (`features.rs: layouts_arrange...`, `runtime.rs: a_layout_sizes...`, `examples/card.json`); `wrap` onto further lines, a padding per side, and a Clip that names the Layout cuts to its box (`features.rs: layouts_wrap...`, `examples/chips.json`). A least and a most for each side (`minWidth`, `maxWidth`, `minHeight`, `maxHeight`; `features.rs: layouts_arrange...`). Scrolling: `scroll` clips a Layout's children to its box and a drag (or `scrolled`, keyed or bound) moves what does not fit, along the flow or by lines in one that wraps (`features.rs: layouts_scroll...`, `examples/list.json`), and a press that has moved one (after the host's drag threshold: `zuri_instance_set_drag_threshold`, which the web player sets for a mouse and for a finger) is a scroll, not a tap, for the whole instance (`features.rs: a_drag_that_scrolls_is_not_a_tap`); the wheel scrolls the innermost Layout under the pointer that has further to go (`zuri_instance_wheel`, passed on by the web player, the Unity views and the Unreal widget; `features.rs: scrolling_layouts_nest_and_hide_what_they_hold`); let go of, it goes on and slows to rest with `momentum`, comes to rest at a child with `snap`, and `scrollProgress` (0 to 1) says how far it is, to bind or to set (`features.rs: a_layout_let_go_of_goes_on_and_snaps`, `examples/pages.json`, tried in Chromium by `browser.mjs`). Rive's scroll constraint (rive.app/docs/editor/constraints/scroll-constraint, read 2026-11-29 through a fetch agent) also has: a spring at the ends (Elastic), a drag multiplier, a scroll index, virtualizing and a carousel that goes round, and a scroll bar thumb sized to what shows; none of those is here. A child that is `absolute` takes no room and keeps its own place. The lines of a wrapping Layout are packed at the start; only Layouts change size (a Shape does not fill its slot). |
| Bones, skinning, mesh deformation | Partial | `Bone` chains that carry Shapes, Images and Nodes rigidly, posed by animation or IK (`features.rs: bones_chain...`). `Skin`: the points of a Path weighted to bones, so the outline bends (`features.rs: skinned_paths...`, `examples/tail.json`). Weights are written by hand, or worked out at build time from how near each bone is (`"weights": "auto"`; `features.rs: skinned_paths...`); no weight painting in the editor; Images cannot be deformed (no meshes). |
| Constraints (IK, distance, transform, follow path, ...) | Partial | Translation, rotation, scale, transform, distance, follow path and IK over a chain of bones, with strength, one axis or both (`axis`), a copy `factor`, `offset` (the object's own value on top) and `min` / `max` limits on what is copied (`features.rs: constraints_make...`, `constraints_copy_at_a_rate...`, `bones_chain...`). Rive's page (rive.app/docs/editor/constraints/translation-constraint, read 2026-11-16) names Copy with a rate, Offset and the limits but not their arithmetic: here it is target x factor, plus the own value, then the limits, and a rotation counts on past 180 as the target's own `rotation` does. Spaces as Rive names them (rive.app/docs/editor/constraints/translation-constraint and its sister pages, read again 2026-11-29: "World or Local coordinates" for the Source, the Destination and the Min/Max Space, with no more said of what they mean): `sourceSpace`, `destSpace`, `minMaxSpace`, each `world` or `local` (within the target's, or the object's, parent), on the four copying kinds; the `transform` Constraint's `originX` / `originY` (Rive: "the pivot used when copying the target's transform, as a percentage of the target's size"; here 0 to 1); `invert` on `ik` (Rive's Invert Direction); `offset` on `followPath` (`features.rs: a_constraint_reads_and_puts_in_a_space`, `constraints_make...`, `bones_chain...`). An object is constrained after what it follows, wherever they are in the document: after the `ik` chains that turn it or bend its outline too, with a rule for rings (`features.rs: constraints_are_worked_out...`); several Constraints on one object apply in document order, as Rive's do ("When an object has more than one constraint, they apply from top to bottom": rive.app/docs/editor/constraints/constraints-overview, read 2026-11-29; the page says nothing of a target that is itself constrained). Not here: following a list along a path (Rive's Start / End / Offset for a list). |
| Joysticks | Partial | `Joystick`: `handleX` and `handleY` (-1..1) each scrub an animation; keyed, or bound to the view model (`features.rs: joysticks_scrub...`, `examples/joystick.json`). Rive's page (rive.app/docs/editor/manipulating-shapes/joysticks, read 2026-11-16) does not say how the handle maps onto the timeline: here -1 is the first frame and 1 the last. `invertX` / `invertY` run an axis the other way. A handle source (Rive: "constrain the position of the handle to another object's position properties ... helpful when you want the mouse cursor to drive the joystick", read 2026-11-29): `handleSource`, with the Joystick's own box (`x`, `y`, `width`, `height`, `originX` / `originY`: Rive's Position, Size and Origin) (`features.rs: joysticks_scrub...`, `examples/look.json`). No handle to drag on the editor's stage; Rive's "Draw in World Space" is of its editor. |
| Audio | Done | `AudioAsset`, and an Event that plays one at a `volume` (`features.rs: an_event_names_the_sound...`, `smoke.c`). The web player decodes and plays it (`test/browser.mjs`), and so does the editor's preview. Unity plays it through an `AudioSource`, uncompressed WAV only (`ZuriPlayModeTests: Player_PlaysTheSoundOfAnEvent`, `DotnetHarness`). Unreal makes a Sound Wave of it on import and plays it in a game world (`Zuri.Sound`, which watches the audio device start it). Rive's guide says an Audio event has no runtime controls either ("you can't pause it or change its volume or panning while it plays": rive.app/docs/editor/events/audio-events, read 2026-11-29), and points to scripting for music and voice: see Scripting. Not there: a clip cut out of an asset. |

## Animation

| Feature | Status | Notes / proof |
|---|---|---|
| Timelines with keyframes on any number or color property | Done | `runtime.rs: animation_plays_loops...` |
| Interpolation: linear, hold, cubic bezier | Done | `features.rs: keys_interpolate_hold...`, `instance.rs: easing_endpoints_and_shape` |
| Loop modes: one-shot, loop, ping-pong | Done | `runtime.rs` |
| Animation speed | Done | property `speed` |
| Path morphing | Done | Key a Path's `d`; `features.rs` |
| String, enum and boolean keys (stepped) | Done | hold semantics |
| Work area, elastic and custom easing | Partial | Elastic keys: `interp` `elastic`, `elasticIn`, `elasticInOut` with `amplitude` and `period` (Rive: an Easing of in / out / in-out, Amplitude, Period) (`features.rs: elastic_keys...`). Rive's page (rive.app/docs/editor/animate-mode/interpolation-easing, read 2026-11-16) gives no formula or defaults: the curve here is a sine that dies away as (1 - t)^6, period 0.5 and amplitude 1 by default, so a file made to match Rive by eye may differ. Custom easing is `cubic` with four numbers, as CSS has them. The editor has a work area (Shift-drag on the timeline's ruler: the frames Play goes round while editing; `apps/editor/test/browser.mjs`), without handles on its ends and not kept with the document. |
| Events on the timeline | Done | `Cue` children of an Animation (`features.rs: cues_report...`). |

## State machine

| Feature | Status | Notes / proof |
|---|---|---|
| Layers | Done | `runtime.rs: state_machine_listeners...` (two layers) |
| States: animation, entry, any, exit | Done | `features.rs: any_state_exit_time_and_triggers` |
| 1D blend states | Done | `features.rs: blend_states_mix_animations...` |
| Additive / direct blend states | Done | `kind: direct`: each animation over the design pose at its own weight (`features.rs: direct_states...`). |
| Transitions with conditions, cross-fade duration, exit time | Done | `features.rs`, `runtime.rs` |
| Transition easing curves, random transitions | Done | `interp` / ease on a Transition, `pause`, and `chance` (`features.rs: transitions_ease...`, `chance_picks...`). |
| Transition actions; conditions between two properties | Done | `Action` children; `with` on a Condition (`features.rs: transitions_ease...`). |
| Inputs: number, boolean, trigger | Done | They are view-model properties. |
| Listeners: pointer enter, exit, down, up, click, move, drag | Done | `runtime.rs`; `drag` (Rive's Pointer Drag: "fires repeatedly as the pointer moves after being pressed down on the target, until the pointer is released", rive.app/docs/editor/state-machine/listeners, read 2026-11-29) in `features.rs: a_listener_moves_an_object_to_the_pointer`. Where a press could be a drag and a Layout's scroll, the way the pointer sets off decides. Not there: a Listener limited to the secondary or the middle button (the scene has one button) |
| Listener action: Align Target (an object follows the pointer) | Done | `alignTarget` and `preserveOffset` on a Listener (Rive: "Moves the target object to the pointer's position", "Preserve offset: keeps the object's distance from the pointer when the action starts", rive.app/docs/editor/state-machine/actions, read 2026-11-29) (`features.rs: a_listener_moves_an_object_to_the_pointer`, `examples/drag.json`). It is the object's `x` / `y` within its parent that are set; nothing limits where to: a slider keeps its value in range on the way back to the Property (a `toSource` Bind's `min` / `max`) and draws its thumb from that (`examples/slider.json`, driven in Chromium by `browser.mjs`) |
| Opaque Target (a target that keeps the pointer from what is under it) | Done | `opaque` on anything drawn (a group, a NestedArtboard's box): Listeners, nested artboards and scrolling under it (`features.rs: an_opaque_target...`). Rive's capture phase and `stopPropagation` on a Listener: not there |
| Listeners: keyboard, focus, gamepad, text input | Partial | `keyDown` / `keyUp` Listeners, fed by the host (`zuri_instance_key`; the web player forwards the focused canvas's keys) (`features.rs: key_listeners...`). No focus management, gamepad or text input. |
| Events reported to the host | Done | Named events, with an optional sound (row "Audio") and an optional address to open (`url`, `urlTarget`; the host opens it only where it was told it may: `features.rs: an_event_names...`, `smoke.c`, web `runtime.test.mjs`, the Unity harness, Unreal `Zuri.Keys`). Rive's custom properties on an event are not there and are not planned: Rive's own guide calls them deprecated in favour of data binding (rive.app/docs/editor/events/overview, read 2026-11-29), which Zuri has. |

## Data binding

| Feature | Status | Notes / proof |
|---|---|---|
| View models with number, boolean, trigger, color, string, enum properties | Done | `runtime.rs`, `features.rs: enums_binds...` |
| Host reads and writes properties by name | Done | C, wasm/TS, C# and Unreal APIs |
| Bind a property to any scene property | Done | `features.rs: binds_scale_numbers...` |
| Converters | Partial | On numbers: multiply + add, a range (`min` / `max`) and rounding to a whole number (`round`: nearest, down, up) (`features.rs: binds_keep_a_number...`); number to text with `decimals` and a `format` (`features.rs: numbers_bound_to_text...`). A Bool is turned round with `"mul": -1, "add": 1`. The text of a value: `pad` / `padWith` / `padEnd`, `trim`, `trimZeros`, `commas` (`features.rs: numbers_bound_to_text...`). `smooth`: a number or a color goes to a new value over a time (Rive's Interpolator; evenly, no easing) (`features.rs: a_bind_that_is_smooth...`). Rive's list of converters was read on 2026-11-29 (rive.app/docs/editor/data-binding/converters). Not there: Formula and converter scripts (see Scripting), a color written as text, a range map's modulo and easing, converters as assets shared between Binds or grouped (a Bind applies its own in a fixed order: multiply and add, limits, rounding, decimals, trimming zeros, commas, padding, format). |
| Two-way binding (scene writes back) | Done | `direction`: `toSource` and `twoWay` (`features.rs: enums_binds...`). |
| Lists, nested view models | Partial | A nested artboard's view model is the nested view model: the host reaches it by path (row "Nested artboards"), and a Bind writes into it. A NestedArtboard with a `count` is a list: that many copies in a row or a column, each with its own view model at `rows/2/title`, growing and shrinking as `count` is keyed or bound (`features.rs: a_nested_artboard_with_a_count_is_a_list`, `examples/rows.json`). A copy knows its position (`index` on a Bind with `into`), and an event comes to the host with which copy reported it, as a path to answer it by (`zuri_instance_event_from`; `features.rs: a_nested_artboard_with_a_count_is_a_list`, `the_host_reaches_a_nested_view_model_by_path`). What a list's rows have can be listed before it has rows. With `wrapAfter` the copies make a grid: so many to a line; with `maxWidth` (`maxHeight` in a column), as many as fit, which a host can set (`features.rs: a_nested_artboard_with_a_count_is_a_list`). Not there: a list Property that holds the items (the host writes each copy's data by path), a list given its width by the Layout it is in (it is said or bound), reordering. |

## Beyond Rive's 2D feature set

| Feature | Status | Notes / proof |
|---|---|---|
| 3D models inside a scene (OBJ, glTF / GLB, FBX) | Partial | Geometry, transforms, normals, material and vertex colors; animatable rotation (`import.rs`). No textures, skinning or imported animation. |
| WGSL shader paints | Partial | Web: drawn with WebGL2 (`test/browser.mjs`). CLI, Unity, Unreal: fallback color. |
| Scripting | Planned | Rive uses Luau. |

## Runtimes

| Feature | Status | Notes / proof |
|---|---|---|
| Web: canvas player, custom element | Done | `packages/web/test` (Node + headless Chrome) |
| Web: React | Done | `packages/react/test` (headless Chrome, StrictMode) |
| Web: GPU renderer (WebGL2 / WebGPU), worker mode | Planned | See `docs/dev/rendering.md`. |
| Unity (6000.4) | Partial | UPM package compiles; `.zur` import, rendering to a texture, settling, data binding, pointer input and events pass EditMode tests through the native plugin, and a standalone macOS player ran on arm64 and x86_64. Not yet seen on screen; macOS only. CPU-rendered texture; no shader paints. See `integrations/unity/README.md`. |
| Unreal (UE 5.8) | Partial | Plugin compiles and links on Mac; file import, rendering to a texture, data binding, pointer input and events pass automation tests in the headless editor. On-screen widget behaviour is not yet verified. CPU-rendered texture; no shader paints. See `integrations/unreal/Zuri/README.md`. |
| iOS, Android, Flutter, React Native | Planned | The C ABI is ready for them. |
| Skip rendering when nothing changed | Done | `runtime.rs`, `smoke.c`, web tests |
| Fit: contain, cover, fill, none, fitWidth, fitHeight, scaleDown; nine alignments | Done | `features.rs: fit_modes_and_alignment...`; C ABI, web, CLI, Unity and Unreal. Rive's `layout` fit needs the layout engine (planned). |
| Hit testing, bounds, transforms for tools | Done | `smoke.c`, web tests |

## Format and tools

| Feature | Status | Notes / proof |
|---|---|---|
| Binary format with forward compatibility | Done | `format.rs` |
| Text source format | Done | JSON; byte-exact round trip (`json.rs`, `import.rs`) |
| Command line: build, dump, import, validate, info, render, bench, schema | Done | `scripts/verify.sh` |
| Importers: SVG, OBJ, glTF / GLB, FBX | Partial | Limits in `docs/user/importing.md`. |
| Importer: Lottie | Partial | A Lottie `.json`, or the first animation of a dotLottie archive (`.lottie`; `import.rs: a_dot_lottie_archive...`). Shape, solid, image and null layers, precompositions with their time (start, stretch, remap) and box, parenting, shapes, fills, strokes, gradients, trims, rounded corners (a rectangle's radius; written into a path), repeaters (a copy of the shapes for each), masks, alpha mattes, and every key as a Track (`import.rs: a_lottie_animation...`, two tests; `a_lottie_path_has_its_corners_rounded`, `a_lottie_repeater_draws_its_shapes_several_times`). No text, effects or luma mattes: `docs/user/importing.md`. |
| Importer: `.riv` | Partial | The format's reader, what a file draws at rest (artboards, groups, shapes, paths, fills, strokes, gradients: `import.rs: a_rive_file_comes_in_with_its_shapes`) and its animations (keys of transforms, sizes, colors, gradients and path points, with holds and cubic eases: `a_rive_file_comes_in_with_its_animations`) and state machines (inputs as view-model Properties, layers, states, blends, transitions with their conditions, pointer listeners, events and cues: `a_rive_file_comes_in_with_its_state_machines`; `docs/user/importing.md`). Clipping shapes as Clips and trim paths as a stroke's trim: `a_rive_file_comes_in_with_its_clips_and_trims`. Bones as Bones and skins with their weights: `a_rive_file_comes_in_with_its_bones_and_skins`. Images with their embedded pictures: `a_rive_file_comes_in_with_its_images`. Nested artboards with what they play: `a_rive_file_comes_in_with_its_nested_artboards`. Text with its fonts, runs, styles and box: `a_rive_file_comes_in_with_its_text`. Constraints of every kind Zuri has: `a_rive_file_comes_in_with_its_constraints`. Dashes: `a_rive_file_comes_in_with_its_dashes`. Text modifiers (in the text test). The artboard's view model as Properties, binds of what it draws, and conditions on it: `a_rive_file_comes_in_with_its_view_model`. Not yet: blends and listeners by a view model, converters, lists and nested view models, keys of a constraint's rate or limits on both axes, image meshes, values given to nested inputs. |
| Editor | Partial | Tauri + React + Tailwind app: stage drawn by the real runtime, hierarchy, schema-driven inspector, timeline with auto-key, state-machine graph with live preview, JSON source view, save / export. Verified in a browser; desktop file dialogs and importers are built but not exercised. No path-point editing, snapping, copy / paste or multi-artboard stage yet. See `apps/editor/README.md`. |
| Collaboration, libraries, cloud | Planned | |
