# Web runtime

`@seedexr/zuri` plays `.zur` files in the browser. It is the Rust runtime compiled to
WebAssembly (from 88 KB brotli) with a small TypeScript wrapper and no dependencies.

```bash
npm install @seedexr/zuri
```

The runtime is the file `zuri.wasm` next to the package's `index.js`, fetched from
there (`new URL('./zuri.wasm', import.meta.url)`). A bundler that follows that pattern
copies the file for you; where the file is not found, host it yourself and pass its
URL as the `wasm` option.

## Player

```html
<canvas id="c" style="width: 320px; height: 160px"></canvas>
<script type="module">
  import { ZuriPlayer } from '@seedexr/zuri';

  const player = await ZuriPlayer.create(document.getElementById('c'), {
    src: '/button.zur',                       // URL or bytes
    onEvent: (name) => console.log(name),     // events the artboard emits
  });

  player.instance.setColor('accent', '#ff3366');   // drive the view model
  player.instance.getNumber('clicks');
</script>
```

Size the canvas with CSS. The player renders at device resolution (capped by
`maxPixelRatio`, default 2), follows resizes, forwards pointer events, pauses when
off-screen, and **skips rendering whenever nothing changed**.

A press holds the pointer (pointer capture), so a drag that leaves the canvas goes on:
that is how a Layout that scrolls is dragged. On a touch screen the browser pans the
page with a swipe unless the canvas has `touch-action: none` (`<zuri-player>` sets it;
on a canvas of your own, set it in CSS where the scene should take the swipe). The
wheel scrolls the Layout under the pointer, and the page where there is none with
further to go that way (and with Ctrl, which is the browser's zoom); a scene without
a Layout that scrolls gets no wheel handler at all. With a loop of your own,
`inst.wheel(x, y, dx, dy)` does it, in pixels of the render, and says whether a Layout
moved; `inst.canScroll` says whether it is worth listening.

| Option | Meaning |
|---|---|
| `src` | URL of a `.zur` file, or its bytes |
| `artboard` | Name or index (default: the first) |
| `play` | State machine or animation to play (default: first state machine, else the first animation that no Joystick scrubs) |
| `autoplay` | Start immediately (default `true`) |
| `fit` | `contain` (default), `cover`, `fill`, `none`, `fitWidth`, `fitHeight`, `scaleDown` (contain, but never enlarged) |
| `align` | `center` (default), `topLeft`, `topCenter`, `topRight`, `centerLeft`, `centerRight`, `bottomLeft`, `bottomCenter`, `bottomRight` |
| `background` | Color behind the artboard (default transparent) |
| `maxPixelRatio` | Cap on `devicePixelRatio` (default 2) |
| `renderer` | Who draws: `cpu` (default), or `webgl2`: the runtime's coverage, shaded and laid over by the GPU (`StreamCompositor`), a frame it cannot draw as the runtime would drawn by the CPU; `cpu` where WebGL2 or the stream is missing (the lite). On `<zuri-player>` the attribute `renderer`, as it is at the first load |
| `wasm` | A different runtime build or location (`zuri-shaped.wasm` for Arabic, Hebrew, Indic scripts: "Choosing a build") |
| `sandbox` | Where `luau-guest.wasm` is, for a file with scripts, where it is not beside the module (a bundler's or a CDN's address: "Scripts") |
| `onEvent` | Called with each emitted event's name and its report (`{ name, from, sound, volume, url, target }`). `from` is which nested artboard reported it, as a path the setters take: `rows/2` is the third copy of the list `rows`, `''` the artboard's own. A row that was clicked is answered with `instance.setString(event.from + '/title', ...)` (a path may begin with `/`, so the same line serves the artboard's own events) |
| `openUrls` | Open the address of an event that has a `url` (`http` and `https` only), where its `urlTarget` says. Default `false`. Set it for files you trust: an event can be reported without a click. On `<zuri-player>` it is the attribute `open-urls` |
| `signal` | An `AbortSignal`: aborted while the file loads, `create` rejects and nothing is drawn on the canvas (once there is a player, `destroy()` it) |

Methods: `play()`, `pause()`, `resize()`, `destroy()`; fields: `instance`, `file`, `playing`,
`muted`.

An event that names a sound plays it (set `player.muted = true` to keep it quiet).
Browsers hold audio back until the person has touched the page or pressed a key, so a
sound from before that is not heard, and is not kept for later.

## Custom element

With a bundler or an import map that resolves the package's name:

```html
<script type="module">import '@seedexr/zuri/element';</script>
<zuri-player src="/hello.zur" fit="contain" style="width: 400px; height: 300px"></zuri-player>
```

Attributes: `src`, `artboard`, `play`, `fit`, `align`, `background`. A scene with key
Listeners gets its keys while the canvas has focus: give the canvas (or the element) a
`tabindex`. A key the scene reacts to is not passed on to the page. With objects that can
have focus (a `Focus`), Tab into the element focuses the scene's first (Shift-Tab, its
last), Tab and Shift-Tab move the scene's focus among them, and past the last the page's
focus moves on; the scene's focus is cleared when another element takes the page's (not
when the window only goes to the back). `instance.focusNext(back)`, `instance.focus(name)` (or `null`) and
`instance.focused()` do the same from code, and `instance.focusToward(dx, dy)` moves the
focus to the nearest object that way (an arrow key; the player leaves the arrows to the
scene's key Listeners, which can say `"focus": "right"`). A TextInput the scene's focus is on
(a press on it gives it; see the format) is typed into: the player sends it the letters typed,
the keys it edits with (with Shift, Alt, Ctrl and Cmd as held: the system key is Cmd on Apple's
systems and Ctrl elsewhere; AltGr's letters are typed) and copy, cut and paste; from code, `instance.typing()` says one has the
focus, `instance.typeText(text)` types or pastes, `instance.editKey(key, mods, system)`
gives it a key's press with the keys held (true where it took it: give the rest to `key`) (Rive's bits: Shift 1, Ctrl 2, Alt 4, Meta 8), and
`instance.selectedText()` is what to copy. While a TextInput has the scene's focus the player
gives the page's to a hidden text box over the canvas (since 2026-12-08): a phone shows its
keyboard for it, and an input method composes in it; what is typed there is typed into the
TextInput, a composition as it ends; the box stands at the caret (`instance.caret()`), where an
input method shows what it composes. A press off the TextInput takes the page's focus back. The page's gamepads reach the scene's `gamepad` Listeners: the
player reads the Gamepad API each frame it plays and reports a gamepad that came, what changed on
each, and one that went (`instance.gamepadConnected`, `gamepadUpdate`, `gamepadDisconnected` do
it from code). Every player that plays hears them (a scene's `gamepad` Listeners only while its
focus is on their target). A gamepad the browser shows first with a button down comes at rest
and then has that press. In a frame the `gamepad` permission policy leaves out, none is read. It dispatches `load`, `error`
and `zuri-event` (`detail` is the event name, and `event.report` the whole report, as
`onEvent` gets it: `event.report.from` is which nested artboard reported it); `element.player`
is the `ZuriPlayer`.

## React

```tsx
import { Zuri, useZuri } from '@seedexr/zuri-react';

<Zuri src="/button.zur" style={{ width: 320, height: 160 }} onEvent={(name) => ...} />

// or, to reach the player:
const { canvasRef, player } = useZuri({ src: '/button.zur' });
useEffect(() => player?.instance.setColor('accent', color), [player, color]);
return <canvas ref={canvasRef} style={{ width: 320, height: 160 }} />;
```

`<Zuri>` gives its canvas what is a canvas's own to say: `id`, `role`, `tabIndex` (0 for a scene
with key Listeners), `title`, `aria-*` and `data-*`.

Client-only (a canvas cannot render on the server): in Next.js use a `"use client"` file.
(`@seedexr/zuri/element` may be imported on a server: there it only loads.)
Status: built against React 19 and run in headless Chrome under StrictMode (`packages/react/test/browser.mjs`).

## Low-level API

```ts
import { loadRuntime } from '@seedexr/zuri';

const runtime = await loadRuntime();                 // loads zuri.wasm once
const file = runtime.load(bytes);                    // throws with the reason if invalid
await file.decodeImages();                           // only needed if the file has images
const instance = file.instantiate('Main');
instance.play();                                     // or play('name')

function frame(seconds) {
  if (instance.advance(seconds)) {                   // false: nothing changed
    const pixels = instance.render(width, height, { fit: 'contain' });
    ctx.putImageData(new ImageData(pixels, width, height), 0, 0);
  }
}
```

A property name can be a path into a nested artboard: `inst.setString('card/title', 'two')`
sets `title` in the artboard nested as `card`, and `inst.propertyType('card/title')` says
what kind it is (`null`: there is none). A Property that the outer artboard binds `into`
(every one of the Meters' in `examples/components.json`) is written from there each frame:
setting it by path is refused (the setter throws), so set those through the outer
artboard. `inst.propertiesIn('rows')` lists what each copy of a list has, with the kind
of each, also while the list is empty; `'rows/2'` is its third copy, and nothing where
there is none. `inst.propertyType('rows/2/title')` asks whether that copy's is there.

A press that goes far enough along a Layout that scrolls is a scroll, not a tap. How far
is the host's to say: the player allows a mouse 4 CSS pixels and a finger or a pen 10,
and sets that at every press. If you feed `inst.pointer` yourself, call
`inst.setDragThreshold(dragThreshold(event.pointerType, renderPixelsPerCssPixel))`
at a press (it is 8 pixels of the render until set).

The scene has one pointer and one button, which the runtime keeps to: a press begins with
a primary button and ends when that pointer is up or leaves, and while it is open no other
pointer is the scene's (a second finger is left alone until it lifts), nor is another
button. The player passes every pointer event on; if you feed `inst.pointer` yourself, pass
the pointer's id and the button as its last two arguments (it returns whether the event was
the scene's), and mind that a browser's `pointerup` carries the last button let go: pass
the button of the `pointerdown` that began it, as the player does.

A NestedArtboard with a `count` is a list, and a number in the path says which copy,
from 0: `inst.setString('rows/2/title', 'Third')`. A list whose `count` is bound to a
Property is as long as it says as soon as it is set: after `inst.setNumber('items', 6)`
write `rows/5/...` straight away (`examples/rows.json`).

`Instance` also has: `animations`, `stateMachines`, `properties` (and `propertiesIn('card')`
for those of an artboard nested in it, `propertiesIn('rows/2')` for a copy of a list), `setNumber` /
`setBoolean` / `setColor` / `setString` / `fire` and their getters, `pointer(kind, x, y, pointer, button)` (whether the event was the scene's),
`events()`, `hitTest`, `bounds`, `worldMatrix`, `free()`. The pixels returned by `render`
live in wasm memory: use them before calling into Zuri again.

Sounds are the player's doing. A loop of your own plays them itself: `instance.reports()`
is `events()` with each event's `sound` (an audio asset id, or null), `volume`, `pitch`,
`loop` and `stops`, and `new Sounds(file)` decodes the file's sounds and plays one with
`sounds.play(id, volume, pitch, loop)`,
under the same rule about touching the page first (a touch from before it was made
counts); a sound asked for while it is still being decoded plays once it is, and
`sounds.stop()` cuts off what is playing (`sounds.stop(id)` each playing of that sound:
what an event that `stops` asks for). `file.sounds` gives each audio
asset's `id` and encoded `bytes`, to play them some other way.

Finer control:

| Call | What it does |
|---|---|
| `playStateMachine(name)`, `playAnimation(name)` | Like `play(name)`, but say which kind you mean (a state machine and an animation may share a name; `play` prefers the state machine). |
| `seek(seconds)` | Jump an animation started with `playAnimation` to a time on its timeline; `advance(0)` then shows it. Nested artboards restart and run to the same time. For scrubbers and frame export. |
| `declaredEvents` | The event names the artboard can report, including those of artboards nested in it. |
| `layerStates` | The object id of the state each state-machine layer is in. |
| `property(object, key)`, `propertyColor(object, key)` | The number (or 0xAARRGGBB color) an object currently draws with, after animation and data binding. `object` comes from `hitTest`; `key` is the property's number in `zuri schema`. For tools. |

## Choosing a build

| File | Contains | Size (brotli) |
|---|---|---|
| `zuri-lite.wasm` | shapes, animation, state machines, data binding, 3D models | 88 KB |
| `zuri.wasm` (default) | + text | 144 KB |
| `zuri-editor.wasm` | `zuri-shaped.wasm`'s, + JSON compile / decompile / schema | 333 KB |
| `zuri-shaped.wasm` | `zuri.wasm`'s, with text shaped: marks, Arabic, Hebrew, Indic scripts and the like, right to left | 271 KB |

(Measured 2026-12-06; `zuri-shaped.wasm` and `zuri-editor.wasm` 2026-12-07. A `.zur` is not compressed itself: serve it with HTTP compression,
as the wasm is. The examples come to 238 KB as they are, 110 KB with brotli.)

The lite build has no text: a Text draws nothing there, and so does anything clipped by a
Text (an empty outline clips everything away; a Clip with `invert` cuts no hole there, and
shows everything).

The other builds set text a glyph to a character, left to right (with kerning and standard
ligatures): enough for Latin, Greek, Cyrillic and CJK. Text in a script whose letters join,
reorder or take marks (Arabic, Hebrew, Devanagari, Thai, ...) needs `zuri-shaped.wasm`, which
shapes it as HarfBuzz does and sets it right to left where it goes that way.

```ts
// With a bundler that follows this pattern (seen with Vite 8):
const lite = await loadRuntime(new URL('@seedexr/zuri/zuri-lite.wasm', import.meta.url));
// In Node, where that would be a path beside your own file:
const editor = await loadRuntime(import.meta.resolve('@seedexr/zuri/zuri-editor.wasm'));
const zur = editor.compile(jsonSource);              // Uint8Array; errors name the JSON path
```

`compile` takes the source alone: a scene that names files (`"bytes": "@assets/font.ttf"`)
is for `zuri build`, which reads them, subsets fonts, converts 3D models and leaves out the
assets nothing refers to; or give the
bytes as base64.

## Scripts

Every web build but the lite runs a file's Luau scripts (2026-12-09), in a sandbox of the page's:
`luau-guest.wasm`, beside the builds, which the runtime fetches and compiles the first time a
file has a script (`runtime.open(bytes)` loads a file so, readying the sandbox where it needs
one; `runtime.scripts()` readies it at once, for `load` and `compile`, which are synchronous and
refuse a file with a script before it is ready, saying so). The scripts of an instance that
you make, and of all nested in it, run in a guest of their own, given the time and nothing else of the page; a page cannot stop a guest in
the middle of a call, so Luau's own time limit, in the guest, ends a script that runs on (and
compiling a script, which Luau does not interrupt, takes as long as it takes: a page that opens
files it does not trust may want them in a Worker). The editor build's `compile`, synchronous,
needs `await runtime.scripts()` first for source with a script, and says so. The lite runs
none, and refuses such a file. A page says what it lets run, as a native host does: `file.setScripts('off' | 'source' | 'signed')` and
`file.trustScriptKey(publicKeyHex)` (see [the design](../dev/scripting.md#a-hosts-policy)),
and its limits, `file.setScriptLimits({ callMs, frameMs, memoryMb })`
([budgets](../dev/scripting.md#time-and-memory-budgets)).

## How it renders
The runtime rasterizes on the CPU inside WebAssembly and the player puts the pixels on a
2D canvas. Measured on an Apple M4 in Node (the lite build, 2026-12-02): 2.7 ms per
500x500 frame of `hello`; memory starts at 0.33 MB and comes to about 4 bytes for each
pixel rendered, with a band of the paint's coverage and each clip's mask (1.6 MB at 500 by
500, 17 MB at 2000 by 2000). A loaded file holds about its own size (the lite build leaves
a font's bytes unread, since it draws no text). That is right for UI-sized content; a GPU renderer for large canvases is on
the [roadmap](../dev/rendering.md). Shader paints are drawn with WebGL2 (see [shaders](shaders.md)).

`instance.record(width, height, { fit, align })` gives a frame as a compositor of the page's own
would draw it, not drawn: a `FrameStream` of fills in order, each over what is there
(premultiplied), each with its runs (a row, its first pixel, the pixel after its last, and its
coverage: with its top bit set one value, the low byte, else where its bytes begin in `alpha`), its paint (a color, a gradient's
stops and placing, or an image of `images`), opacity and blend; the clip that was on is in the
coverage; a solid fill's color and a gradient's 256 (`ramps`, 8.8 fixed point, which a pixel
at (x, y) rounds as `(c + ((x * 143 + y * 79) & 255)) >> 8`, the runtime's dither) are given as
they are painted, premultiplied, the opacity in. Every build but the lite records one (since 2026-12-09).
`new StreamCompositor(canvas).draw(stream)` draws one with WebGL2: the coverage is the
runtime's, the paint shaded on the GPU and laid over what is there, by its blend mode as the
runtime's (within 2 levels of the CPU's pixels, every blend mode: the GPU rounds otherwise;
gradients dithered as the CPU's; a nine-sliced image's part that ends on a pixel's very centre
may round to the image's pixel beside, a seam a column over). A frame past what the GPU holds it does not draw: `draw`
gives `false`, and the frame is the CPU's (`render`). The player uses it with `renderer: 'webgl2'`.
Shader paints are drawn in the compositor's own context there, no pixels read back:
`new ShaderHost(file, compositor.gl).update(instance)` after `record` and before `draw` draws
each one asked for into a texture (`textures`, by paint) and tells the instance
(`setShaderDrawn`); from then on the stream has such a paint as an image of no pixels, with its
id (`images[i].shader`), and `draw(stream, background, host.textures)` paints it from its
texture (a CPU frame paints its own color). `update` gives `true` when a paint's texture is made
anew (its first, or at another size): the stream recorded before has it in its color or at its
old size, so record again before `draw`. (Hosts without a compositor's context share one between
them: a browser keeps only so many.)

3D Models are drawn by the GPU there too: the runtime places and lights their triangles (as for
the CPU), and `ModelHost` draws them with a depth buffer into textures the compositor lays down
(within 2 levels of the CPU's picture: `test/browser.mjs`). A model whose texture would pass the GPU's
largest (twice its box) the CPU draws. Yourself: `instance.setModelsDrawn(compositor.largest)`, `record`,
`new ModelHost(file, compositor.gl).update(instance)`, then `draw(stream, background, textures)`
with its `textures` among the shader host's.

## Limits today
No WebGPU / WebGL vector backend yet; no worker / OffscreenCanvas mode.
