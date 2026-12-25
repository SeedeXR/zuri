# Importing SVG, Lottie and 3D models

`zuri import <file>` converts other formats into Zuri JSON source that you can edit and
build. The editor's Assets tab calls the same code.

```bash
zuri import logo.svg  -o logo.json      # an Artboard of Shapes, in Nodes for the SVG's groups
zuri import wave.json                   # a Lottie animation -> wave.zuri.json: its layers, and an Animation of its keys
zuri import hero.riv  -o hero.json      # a Rive file: its artboards, their animations and state machines
zuri import robot.glb -o robot.json     # a MeshAsset + an Artboard showing it, with a turntable animation
zuri build robot.json                   # -> robot.zur
```

Without `-o` the source goes beside the file, and one that is there already (edited since, maybe)
is not written over: name it with `-o` to have it made anew.

**Files from anyone.** An import opens no file but what the format puts beside the one it reads (a
`.mtl`, a texture, a glTF's buffers from its own folder), and nothing over the network. A small
file whose parts multiply (fills that each paint all before them, states that each copy a long
timeline, a glTF's nodes in themselves) comes in up to a bound, and the import says what it left
out; a file that is broken is an error.

## 3D models: OBJ, glTF / GLB, FBX

A model becomes a `MeshAsset` (Zuri's packed mesh) shown by a `Model` node:

```json
{ "type": "MeshAsset", "name": "rings", "bytes": "@assets/rings.glb" },
...
{ "type": "Model", "name": "model", "asset": "rings", "x": 200, "y": 200, "width": 300, "height": 300, "rotationX": 18 }
```

You do not have to run `import` for 3D: point a `MeshAsset`'s `bytes` at the original file
with `@path` and `zuri build` converts it, so the source keeps referring to the real asset.

A `Model` draws inside a `width` x `height` viewport centered on its position. Its
`rotationX` / `rotationY` / `rotationZ` (degrees) and `fov` are ordinary properties:
animate them, bind them to data, drive them from a state machine. The model composites in
order with the vector content around it and takes part in opacity and clipping.

What is imported: triangles (polygons are triangulated), node transforms (baked), normals
(generated when missing), per-material base color, vertex colors, and a texture with its
coordinates. Every model is centered and scaled to a unit sphere so models frame the same way.

**Textures.** `zuri import` brings the texture its materials are painted with (glTF's base
color texture, an OBJ's `map_Kd`, an FBX's base color or diffuse texture) as an `ImageAsset`,
and sets the Model's `texture` to it: the mesh is painted with it by its coordinates (sampled
from the four nearest pixels, repeating past its edges), times its colors and light. A
textured material with no color of its own (an OBJ's without `Kd`, an FBX's) is white, the
texture as it is. One texture a model: one whose materials are painted with more than one, or
some with none, comes in without a texture (its colors show), and the import says so. With
`@path`, the mesh keeps its coordinates (where the file has them for every corner) when a
Model paints it with a `texture`, and the texture is yours to list: an `ImageAsset` of the
picture, and the Model's `texture`:

```json
{ "type": "ImageAsset", "name": "wood", "bytes": "@assets/wood.png" },
{ "type": "Model", "name": "model", "asset": "crate", "texture": "wood", "width": 300, "height": 300 }
```

**Skins and their animations (glTF, FBX).** A glTF or FBX whose mesh is skinned comes in with
its skeleton: its first skin's joints (an FBX's bones, and the bones above them), each
vertex's four weightiest joints, and the file's animations of those joints as the mesh's own
clips (a glTF's translation, rotation and scale keys, a cubic spline's by their values; an FBX's
animation stacks, baked by ufbx). Exporters differ on where a clip starts: Blender's glTF has
its frame 1 at 1/24 s, its FBX at 0. A Model is posed by its `take` (which clip, 0 the first) and
`takeTime` (seconds into it): `zuri import` writes a Zuri Animation for each clip that keys
them, so the file's animations play, and a state machine or the host can pick and scrub them
like any property. A mesh of the file that is not on the skin stays where it is.

**Morph targets (glTF) and blend shapes (FBX).** A glTF mesh's morph targets, or an FBX mesh's
blend shapes (Blender's shape keys, either way), come in as the mesh's morphs: each vertex's
move (and its normal's) toward each, with their weights at rest, and the file's animations of
their weights as clips, played by `take` and `takeTime` as a skin's (morphs first, then the
joints, as glTF says). The first mesh of the file that has them has them; another's do not
come in, nor an FBX channel's in-between shapes (its full shape alone).

The lite web build (`zuri-lite.wasm`) has no textures or skins: its models show their colors,
as they were bound.

What is not imported yet: a second skin of a file, a second mesh's morph targets or blend shapes,
cameras and lights, a texture's transform (`KHR_texture_transform`), normal and other maps.
Lighting is one fixed key light plus ambient.

glTF's base colors and vertex colors are linear, as its specification has them, and are brought in as
sRGB (since 2026-12-25; import again a model that came in darker before). An OBJ's `Kd` and an FBX's
colors are taken as they are written.

Verified with the same scene exported from Blender 5.3 as FBX, GLB and OBJ: the three
importers produce the same 1,646 triangles in the same places, the FBX and the OBJ in the same
colors, and the GLB in lighter ones: Blender writes the same linear numbers in all three, and only
glTF says that they are (`crates/zuri-import/tests/import.rs`).

| Format | Parser | Notes |
|---|---|---|
| `.obj` | built in | Colors and texture from the `.mtl` next to it (`Kd`, `d`, `map_Kd`); names with spaces, lines that go on (`\`) |
| `.gltf`, `.glb` | `gltf` crate | Embedded, base64 and external buffers and images (from its own folder); an alpha counts where the material's `alphaMode` is not `OPAQUE` |
| `.fbx` | `ufbx` | Binary and ASCII; converted to right-handed, Y up, metres; embedded textures or files beside it (not yet tried on a file) |

## SVG

Each SVG path becomes a `Shape` with a `Path`, `Fill` and `Stroke`; `id` attributes become
names; the artboard takes the SVG's size.

A group that says something (a `transform`, an `opacity`, an `id`) becomes a `Node` with
that transform as `x`, `y`, `rotation`, `scaleX` and `scaleY`, so that it can be keyed. An
element with a transform of its own, and what a `use` places, is one Shape that says it.
- A Node is at the point its transform leaves where it is, when that is near what it
  holds: a clock's hand drawn with `rotate(30 100 100)` arrives as a Node at (100, 100)
  turned 30 degrees, and turns about the clock's middle. Otherwise it is at the middle of
  what it holds; a Shape is at the middle of its points.
- A mirror is a `scaleX` below nothing (with half a turn, when it was drawn as a flip
  the other way).
- Under a large scale (a drawing one unit across) points and widths are written to more
  decimals, so that they are as fine on the screen.

What is imported: all basic shapes and paths (SVG's own rectangles, circles and so on
arrive as paths), transforms, fills and strokes with opacity, fill rules, caps and joins,
linear and radial gradients (their stops mixed as a browser mixes them, as they are:
`straight`), group opacity, paint order. A round gradient that comes to an oval, one that begins
away from its middle and one that repeats come in as the nearest Zuri has, and the import says so.

What is not imported yet: clip paths, masks, filters, patterns (drawn grey), images
(a picture file it names is not opened either), dashes, and text that has not been converted to outlines. A Node cannot skew: a
group with `skewX` / `skewY` (or a matrix that leans) keeps its name and opacity, and its
lean is put into the points of what it holds, groups included, which then have no
transform of their own to key.

## Lottie

A Lottie animation (the `.json` that Bodymovin and other tools write) becomes an Artboard
of its size with a `Node` for every layer, `Shape`s for what the layer draws, and one
`Animation`, named after the file, at the file's frame rate, that loops: a `Track` for
every property the file keys, each key with the file's easing (`cubic`, or `hold`).
A Lottie file is JSON itself, so without `-o` the source goes to `<name>.zuri.json`.

A **dotLottie** archive (`.lottie`: a ZIP of Lottie animations with their pictures and a
`manifest.json`, as versions 1.0 and 2.0 of its specification have it) is read the same
way: `zuri import wave.lottie` makes `wave.zuri.json` with an artboard for each of its
animations: the one the archive starts with first (the one its manifest names, or else the
first it lists), named after the file, which is the one a player plays; each other by its
id, or with `-2` and on where that is taken (since 2026-12-03; one listed twice is one).
Their pictures are taken from the archive, each unpacked once: one that animations show
alike, under whatever name, is one, and another under a name taken is named after its
animation (`small-pic`). An archive is read up to 64 MB of unpacked files.

Its **themes** (`t/`, those its manifest lists; since 2026-12-11) change the colors of the
animation's slots: a Lottie's solid colors that name a slot (`sid`) are its slot's value, as
lottie-web takes it, bound to the view model's color Property of the slot's name (in a
ViewModel `slots`; a slot keyed, or under a keyed opacity, is not, which is said); a
gradient's stops of a slot are the slot's (its `p` the stops' property, or that property in
`k` with their count in `p`), each stop's color and place bound to Properties `<slot> <n>`
and `<slot> <n> at` (where its stops have no opacities of their own and are not keyed:
said); a number of a slot (an opacity, a turn, a width) or a place or size of one is the
slot's, bound to a number Property of the slot's name (`<slot> <n>` for each of a place's
or size's numbers), as the file writes it (the Bind's `mul` makes it Zuri's); a property of
a slot the file does not have is its own, said. An enum
Property `theme` chooses: its first Option the slots as they are (`default`, or another name
where a theme has that one), then each theme by its id. Each theme is an Animation that keys
every slot's Property (what it does not change, as the slot has it), and each state machine gets a
Layer `theme` that plays it when `theme` says so (an archive without a state machine gets one
of its own, `themes`, which plays the timeline as well), so a host sets `theme` (`setNumber("theme", 1)`, or by name) and a
state machine's `SetTheme` action sets it too. Its Color, Gradient, Scalar, Position and
Vector rules are taken; a gradient of another number of stops than its slot's, and its
rules of a text or a picture (or keyed, or written as expressions), are said and left, as is a number for a slot that is no Property (one an opacity of a
paint reads, a star's points).

Its **state machines** (`s/`, as 2.0 has them) are state machines of the first artboard
(since 2026-12-11), as the dotLottie 2.0 specification says they play:

- Each playback state plays its own Animation: the stretch of the timeline its `segment`
  names (a marker; the whole without one), looped, once, or back and forth (`Bounce`,
  `loop`), backwards for `Reverse`, at its `speed`; one that does not `autoplay` stands at its
  start. A global state is an `any` State. A `final` state has no way out.
- Inputs are Properties of a view model `inputs` (events as triggers, booleans, numbers,
  strings): two machines' inputs of one name and kind are one; one of a name a slot or
  `theme` has is made its own (`-2`), which is said.
- Transitions, guarded ones first, then those with no guard; a `Tweened` one cross-fades for
  its `duration` by its easing. Guards are Conditions (an event's trigger, or an input
  compared with a value or with another input, `$name`).
- Interactions: a click and the pointer's down, up, enter, exit and move are Listeners on the
  whole artboard, or on a layer by its `layerName` (the importer puts a Node of that name about
  the first layer drawn of it, not a matte, in a precomposition too, or about a shape group of
  it; a second of the name is said); one that comes and goes is there to the pointer only
  while it is (its `solo` keyed, as the pointer goes by what is drawn, not by its opacity); a state's end (`OnComplete`, of one that plays once) and each of its laps
  (`OnLoopComplete`) an Event its Animation's last frame reports, that a Listener hears.
- Actions: fire, set, toggle, add (`Increment`, `Decrement`), `Reset`; `OpenUrl` an Event with
  its `url`, `FireCustomEvent` an Event of its name, `SetTheme` the `theme` Property. A state's entry and exit actions are on
  each Transition into it and out of it.
- Said, and left: a pointer interaction on a layer the animation does not have (it is on the
  whole artboard), actions
  that set the frame or the progress (or a theme the archive does not have), an action's
  value of another input, the
  count of a state's loops, a bounce once, the end or the laps of a state that bounces or
  plays backwards, a state's exit actions where a global state's way leaves it, a state
  that plays another animation of the archive (it plays this one's); states of other
  kinds, and what names a state or an input the machine does not have, or a global state as
  where it goes (a machine whose initial state is such is left out); a way with a guard that
  cannot be taken (one that compares with nothing, too) is left out whole; actions that set
  a string; a machine the manifest does not list. An input's `/` is a `-` (said); states of
  one name in two machines are made their own (`idle-2`).

What is imported:

- Shape layers, solid layers, image layers, null layers (as parents) and
  precompositions. A layer is there from its in point to its out point, the first layer
  of the file on top. A parent hands on its transform and not its opacity. A layer's
  blend mode is each of its shapes': as Lottie's where it draws one thing; where it draws
  more, each blends with those under it as well (said), and a picture has none.
- A transform is a Node at the position, turned, scaled and faded, with a Node inside
  that takes the anchor off: key either.
- Rectangles, ellipses, stars, polygons and paths, in groups with their transforms. A
  path that is keyed morphs (its `d` is keyed). Corners rounded from outside (a
  Round Corners modifier) are a rectangle's `radius`, and on a path they are written
  into the path: each corner (a point with no handles) becomes two points with a curve
  between them, as lottie-web draws it, no further along a side than its middle. A
  radius that is keyed keys the path, with a key more where the radius comes to half
  of a side (the corners stop there). A rounding that rounds nothing (a radius of 0,
  a path with no corners) leaves the path as it is.
- A repeater: the shapes before it in its list are written once for each copy (with
  their Tracks), in a Node that is moved, turned and sized as many times over as the
  copy's number, about the repeater's anchor, and faded between its start and end
  opacity; the offset is where the copies start. Keys on the repeater's position and
  rotation are each copy's. Keys on its offset, anchor or opacities, or on a scale raised
  to powers (from the third copy on, or with an offset), are taken at each frame the
  timeline shows (since 2026-12-11), within a file's budget, said past it. Which copy is on top is as lottie-web has it
  (with composite 1 the first, otherwise the last). A part of a copy is one more.
- Merge paths (since 2026-12-12): the shapes before them in their list are one outline, a
  Path, by their mode: add, subtract, intersect or exclude, each shape in turn with the
  first (subtract is the first less the rest; of merge paths before them, that outline is
  the first); a fill or stroke before them paints nothing.
  Merge (the first mode) leaves the outlines as they are, together. This is Skottie's
  (Skia's) way, which lottie-android's matches for two shapes; lottie-web draws merge
  paths as if they were not there. Curves come out as short straight lines (within a
  twentieth of a unit). Where a shape is keyed, the outline is taken at each frame the keys
  span (since 2026-12-12), within the file's budget of outlines. Shapes trimmed, rounded or
  offset from outside, or a group before the merge, are painted as they are, said.
- Offset paths (since 2026-12-12): each still closed shape before them grows by their
  amount (shrinks below 0), as lottie-web's OffsetPathModifier: which way is by the way its
  points go (clockwise on screen grows; a rectangle, ellipse or star drawn the other way
  shrinks), its corners mitred while the mitre's tip is within the miter limit of the
  corner (else bevelled), round, or bevelled. Curves come out as short straight lines.
  Where the shape or the offset is keyed, the outline is taken at each frame the keys span
  (since 2026-12-12). Open shapes, shapes bound to a slot, and keyed shapes rounded from
  outside are as they are, said.
- Fills and strokes: color and opacity (as the color's alpha), fill rule (Rive's
  clockwise rule as Rive's own renderer draws it, measured on 2026-12-01 against its
  WebGL2 renderer: a path wound the other way is a hole, or alone nothing; Rive's
  Canvas2D renderer draws it as nonzero), width, caps,
  joins, a dash and a gap, linear and round gradients with their opacity stops (mixed as
  lottie-web mixes them, each as it is: `straight`). A style
  paints the shapes before it in its group, and the first style is on top. A trim path
  cuts the shapes before it (those of the groups before it too): the strokes that
  paint them are trimmed.
- Text layers whose letters the file has the shapes of (`chars`, as an exporter writes
  them with glyphs), or whose font is a font file beside it: by its `fPath`, or named as
  the font (`fName` or `fFamily`, `.ttf` or `.otf`) beside the Lottie or in a `.lottie`'s
  `f/`, at the weight its style says (as lottie-web, which measures a font's letters one
  by one: no kerning). The first text, as one Shape of its letters' paths in its fill and
  stroke (the stroke on top), placed as lottie-web places them: each letter on by its
  width and the tracking, lines by their height, left, right or centred, and in a box
  (`sz`) broken at spaces, the first line its ascent down from `ps` (from the layer's
  start without one). A letter the file has no shape of takes no room. With **text
  animators** that move, size, turn, fade or color its letters (range selectors: start, end,
  offset, in percent or by place, by letters, letters but spaces, words or lines, each shape
  of them, ease and smoothness, amount: as lottie-web's), each letter is a Node at its middle
  on its baseline, keyed through each frame of the layer where anything of them is keyed (a
  frame on the straight way between its neighbours left out; a million letters' frames in a
  file at the most, past that every so many, said). Their hue, saturation and brightness
  (each step by way of HSV, as lottie-web) and tracking (more after each letter but the
  first of its line, its line moved back by it where centred or to the right) too; in a
  file of LottieFiles' Creator, which writes a saturation and brightness of 100 for none,
  those two are left. **Text on a path**: along one of the layer's masks, its first margin
  keyed or not, reversed, its letters spread over it or turned with it, left, right or
  centred, each letter a Node where lottie-web lays it (from the path in its samples).
- Masks, as `Clip`s to Shapes that hold the masks' paths (keyed ones morph): those that
  add, subtract, intersect and take the difference, and inverted ones. Where their order
  matters (one that adds after one that subtracts or intersects, or one inverted that adds
  beside one that adds), they are one outline made in their order, as After Effects makes
  it (since 2026-12-12; curves as short straight lines), keyed ones at each frame their keys
  span.
- Track mattes by alpha, where the matte is a solid, filled shapes or text (with its
  masks), or a precomposition of those (by what its layers draw: its own masks, mattes and box
  are not taken, nor when its layers come and go or fade, nor its pictures, which is said): what it cuts is clipped to their outlines as one, and the matte is not drawn. A layer
  that shows where its matte is not (an inverted matte) is clipped to all but the
  outline (a Clip with `invert`).
- Track mattes by brightness (luma), where the matte is a solid or shapes of still,
  opaque colors all as bright: as bright all over, so what it cuts is clipped to its outline at
  that brightness as its opacity (Rec. 709 weights, as lottie-web's SVG filter), where
  the layer draws one thing with one paint (or the matte is white or black). By how dark
  it is (inverted luma): of white, all but the outline; of black, no matte. A matte that no
  outline makes (a picture, a stroke alone, a gradient's brightness, a gray's inverted, shapes
  not all as bright or opaque, or one outside a matte with masks of its own) cuts by what it
  draws, its alpha or its brightness, its masks too: a Clip `by` its drawing (since
  2026-12-12; not in the web's lite player, which cuts by the outline). A matte of one
  Fill whose color alone is keyed (since 2026-12-12) keys the opacity of what it cuts, as
  bright as the color is at each key, eased as the color is (where that layer draws one
  thing and the matte does not come and go).
- A matte's own opacity, where still, times its groups' and its Fill's: what it cuts
  shows at it inside the matte (times its brightness, by brightness), where the layer
  draws one thing with one paint; outside a matte that is nothing, there is no matte. Its
  layer's opacity keyed (and its groups' and Fill's not) keys what it cuts the same way, where
  it shows inside the matte, draws one thing, and the matte comes and goes at no time of its
  own. Over a layer that draws more, or outside the matte, or where its groups' or Fill's
  opacity is keyed, it cuts as if whole, which is said.
- A matte's in and out points: while it is not there, what shows in it shows nothing
  and what shows outside it shows whole (as lottie-web, whose mask is then empty); the
  same for a matte that draws nothing (a text of spaces).
- A precomposition's time: where it starts, how fast it goes (time stretch), and a time
  remap, forwards, backwards and standing still (an eased remap goes in straight pieces
  from key to key, as many as keep it within half a percent of the way, since 2026-12-12);
  the keys in it are moved to where they
  fall on the artboard's timeline, and one that falls inside an eased move has that
  part of its curve. It shows what is in its own box, as a Clip.
- An image is an `ImageAsset` with its bytes: those in the file, or those of the
  picture file beside it that the Lottie names (`images/img_0.png`). Only a `.png`,
  `.jpg`, `.jpeg` or `.webp` in the Lottie's folder or under it is read: a Lottie file
  cannot have another file of yours taken into what is made of it.

What is not imported: the command says which of these a file has ("not imported: ...";
`notes` with `--json` and from the MCP tool).

- Text set in a font by name alone (no shapes of its letters in the file, nor its font
  file beside it; the layer is left out), keyed text (the first is kept), text animators'
  anchor, skew, 3D turns, stroke, or the like (a fill's opacity, a blur), their random order,
  expression selectors and grouping by words or lines or about another point, a text's path
  that is keyed (its first shape), not a mask's or of more than 30000 samples (200 curves), capitals set by the layer (as written),
  letters drawn as compositions, a text's letters past 10000 (and past 20000 or 16 MB of their shapes in a file). Effects, expressions (the keys under them are kept), the blend
  mode of a layer as one where it draws more than one thing, auto-orient, 3D layers (the turn about z is kept).
- Track mattes of layers that draw nothing of their own (a null, a sound): what they cut is
  drawn whole. A matte's keyed opacity
  where it cannot key what it cuts (it cuts as if whole). An inverted matte drawn by its alpha
  or brightness with an opacity of its own (as if whole). A matte's stroke beside a fill cuts
  by the fill where the matte is cut by its outline; several shapes of which one is filled by
  the even-odd rule (it cuts by the usual one). A mask's opacity, feather and expansion; masks that lighten or darken.
- Skew; a motion path's curve (the way from key to key is straight).
- A round gradient's highlight (it begins at its middle); a rectangle or ellipse drawn backwards
  (`d` 3: the hole it leaves) whose size or place is keyed (one that stands still is a Path the
  other way round); parents more than 50 up, or in a ring; shapes painted again by more fills and
  strokes than a file of 262,144 objects may have.
- A group's opacity, and a repeater's fade, on shapes that a fill or stroke after the
  group paints, and the group's scale on such a stroke's width: lottie-web gives those
  the group's place and nothing else, and here they are in the group with the rest.
- Modifiers other than trims, rounded corners, repeaters, merge paths and offset paths
  (puckers, twists, zig-zags); merge paths of trimmed, rounded or offset shapes, or of groups;
  offset paths of open shapes, of shapes bound to a slot, or of keyed shapes rounded from outside;
  keys on how many copies a repeater makes (as many as at the first key); a repeater that sizes its copies unevenly
  and turns them (each is turned after it is sized); copies beyond 1,000 a repeater,
  or 20,000 copies or 16 MB of shapes written again a file, and repeaters more than 16
  deep; keys made by time remaps beyond 100,000 numbers a file (what is keyed past them
  stands still), and layers that come and go through remaps more than 50,000 times; rounded corners on stars and polygons whose count of points is keyed, that have roundness of their own or a place split into x and y (one that stands still is a Path of its points, rounded, also by a keyed rounding, since 2026-12-03; one whose radii, turn or place are keyed a keyed Path, since 2026-12-11: at its keys where its place alone is keyed, eased as one in x and y, else at each frame the keys span that the timeline shows, as finely as it shows them, within five million numbers of outlines in a file, said past them; none of it a slot's, which a theme would change); keys on the rounding of a path that is keyed itself (it is as
  round as at the first), a keyed rounding's keys beyond those for the 32 shortest
  sides of a path, and a point of such a path that is a corner at some keys
  only (it is not rounded); a trim on some only of the shapes a stroke paints (all are
  trimmed); a star's roundness and keys on its radii; keys on a
  gradient's colors or on a round gradient's size; a dash pattern beyond one dash and
  gap.
- A precomposition or an image that the file does not have, and a picture that is
  neither in the file nor a picture file beside it (its layer is left out); an image
  whose size the file does not say (it is put by its middle); layers beyond 20,000 (a
  file that nests precompositions without end is cut short there).

And without a word from the command: a matte cuts as its
outline whenever it is there, whatever its own opacity where keyed (and its
paints are written, at an opacity of 0, though they are never seen); a style in a
group around another group paints that group's shapes from inside it, under what the
group draws itself. The desktop editor opens a Lottie `.json` or `.lottie` with File >
Open, as a new document, and says what was not imported; in a browser the editor cannot
(the importer is not in it).

Checked against lottie-web 5.12.2 on five of its demo animations (2026-11-29, two to
four frames each, fourteen in all, counting the pixels that differ visibly): 0.32 % at
the most (a file with an inverted matte, at a frame that shows it), 0.17 % or less for
the other thirteen. That was before inverted mattes, rounded corners on paths,
repeaters and the easing of a time remap were imported: those were taken from
lottie-web's source and are tested against numbers worked out from it, and the five
files have not been compared again since. How a precomposition's start, pace and time remap fall on the
timeline was measured in lottie-web with small files made for it, and the tests hold
the importer to those numbers.

## Rive

A Rive file (`.riv`, version 7 of its runtime format) becomes a Zuri document with each of
its artboards, as they stand in the design, their animations and their state
machines.

What is imported:

- Artboards, with their size, their background paints and whether they clip (a Rive
  artboard does unless it says not to). Two artboards of one name are told apart
  (`Main`, `Main 2`).
- Groups (Rive's Nodes) and Shapes, with their place, turn, scale, opacity and blend
  mode. What a Rive file has first is on top, and Zuri draws the last of a group last:
  the order is turned round. A Shape that holds other Shapes becomes a group of them
  with itself on top, as Rive stacks them. A Shape that is hidden comes in as its
  outline with no paint: it draws nothing, and as in Rive it still takes the pointer
  and clips what is clipped to it. A path that is hidden is left out. Paths in groups
  inside a Shape are placed where those groups put them; where an animation keys the
  groups' turn or size, the paths are keyed frame by frame.
- Bones, as Bones: a root bone where it says, a bone at the far end of the one it is
  on, each with its length, which can be keyed as its turn and size can. What is on
  a bone is carried by it. (A root bone on a bone is in a group of its own there:
  Zuri's bone on a bone begins at the far end, and a root bone says where it is from
  the near one.) A Solo shows the one of what it holds that it names (a group, a Shape, an Image), and
  none of the others; one whose shown group is keyed holds all of them, and shows one
  by Zuri's `solo`.
- Paths bound to bones. A path's Skin, with the share of each of its points that
  each bone holds (a point's own, and each of its handles'), becomes a Skin for each
  bone, so the path bends as its bones are turned. Zuri shares a point among bones
  only, so a point that no bone holds, or holds in part, is held for the rest by a
  bone the importer adds that never moves (`still`). Each Skin keeps how the path
  was bound to its bone (`bind`, from Rive's Skin and Tendon), and the path keeps
  its points as the file has them, so it bends from there as Rive's does, however
  the bones have been moved since. A path is bound by the last Skin it has, as in
  Rive; a hidden path is not bound. The Skins of a file have 4 million shares
  between them at most: a path past that stands as it was bound, and is named.
- Rectangles (with their corner radius), ellipses, polygons, stars and triangles, each
  placed by the point of its box that the file says; and paths of points: straight
  points, points with handles, and corners rounded by a radius, as Rive's runtime
  draws them.
- Fills and strokes: solid colors, linear and radial gradients with their stops and
  opacity (`straight`, their stops mixed as Rive's, since 2026-12-05), the even-odd rule, a stroke's width, cap and join. A paint that is hidden
  is left out. Rive's clockwise rule is Zuri's; and a path of points that Rive's editor
  marked as drawn the other way, or as a hole (not both), Rive draws backwards for a
  clockwise fill (its `path_composer.cpp`, measured against its player on 2026-12-04):
  it comes in drawn backwards, so it fills (a hole cuts). Its stroke, where trimmed or
  dashed, and another fill that is trimmed, then run from the other end, and a
  constraint that follows it goes the other way (Rive's go the way it was drawn), a hole
  that is a rectangle, an ellipse, a polygon, a star or a triangle fills, and a nonzero
  fill of the same Shape of several paths, a clip to it or to what holds it by that rule,
  or a clockwise clip so, has it backwards too (Rive's have it as drawn): each said. A
  clockwise fill that is hidden but shown by a key counts as one that shows.
- Images, each with the picture it shows: a picture that is in the file comes into
  the document as an ImageAsset, with its bytes as the file has them (PNG, JPEG or
  WebP: a host decodes them) and its size where the file says it, once however many
  Images show it. An Image is placed, turned, sized, faded, keyed and listened on as
  a group is. Rive puts a point of the picture where the Image is (its middle unless
  the file says another) and Zuri its middle: an Image placed by another point is a
  group there with the picture moved in it. What an Image holds is under it.
- Nested artboards: an artboard of the file nested in another, where the file has it,
  turned, sized, faded and keyed as a group is, playing the state machine or the
  animation of its own that the file says (by name), or nothing where it says none
  (`"play": ""`), as Rive's plays nothing then. One that names no artboard draws
  nothing in Rive either: it is an empty group, unsaid (since 2026-12-05). Rive puts the nested artboard's
  origin where the NestedArtboard is and Zuri its corner: one whose origin is not its
  corner is a group there with the artboard moved in it (the group is called what
  the nested artboard is, with ` place` after it: a key of its place is of the
  group). A host finds a nested artboard by its name, so each has one of its own
  among its artboard's: a "/" in it is a "-", a name that is a number has `nested`
  before it, and one that has none is called `nested`. Its inputs are reached by that
  name: `badge/on`. An animation that is called what a state machine of its artboard
  is has a number after its name (Zuri looks for what is played among the state
  machines first), and that is said. A value the file gives an input of the nested
  artboard's (2026-12-02) starts it there: a Start, which the nested artboard's own
  listeners may change after, as Rive's. An input keyed by the host's animation is fed by
  a Property of the host's own (named as the input is in Rive, or `nested input`), which
  the keys key (a bool's held) and a Bind carries into the nested artboard; a trigger
  keyed so is fired by a Cue of its Property's at each of its keys. One that plays more
  than one thing (since 2026-12-11) plays a state machine as its `play` and each animation
  as a Play, at its own speed, which the host's keys of its speed and play key (one before
  the machine is laid over it, where Rive's is under it: said); of animations alone, each
  is a Play. A second state machine is left out, said.
- Text, with the fonts it is in: a font that is in the file comes into the document as
  a FontAsset with its bytes, whole (give it `glyphs` to keep only the letters the
  document uses: see the format), once however many texts are in it. A Text is
  placed, turned, sized, faded, keyed and listened on as a group is, with its runs as
  Runs (a host sets one's words by its name), each with its style's size, room
  between letters, weight (of a font that varies by weight: where its style says
  none, the font's own, as Rive draws it), its other axes (`axes`, 2026-12-01: a slant,
  an optical size and the like) and font where it is not the Text's. Where all the runs are in one style its paints are the Text's; where
  they are in several, each Run has its style's (a style that several Runs are in
  has its paints on each, named on the first: a key of one is of the first's). Its
  lines are as far apart as the font says, or as its style says; it is set from the
  left, the right or the middle, or justified (since 2026-12-05), with the room after
  each paragraph. A Text as wide
  as its lines has no box that breaks them; one with a width breaks its lines there
  unless it says not to; one with a height as well has a box, with where its lines
  are in it and what becomes of what does not fit (fitting from the baseline is
  fitting). Rive places a Text by a point of its box (its corner unless the file says
  another, or its first baseline) and Zuri by its corner: one placed by another
  point is a group there with the Text moved in it. Its width keyed (or bound) is its
  `width` where it is as wide as it says, and its height its `height` where it is as tall
  as it says, placed by its corner (not its baseline) and not in a layout (2026-12-05); a
  bind only of one set from its left, and never to nothing (`min`). Otherwise, where it is
  set in a group, or a key comes to nothing (Zuri's Text of no width has no box, Rive's an
  empty one), it is said.
- Constraints, as Constraints of what they are on, in the order of the file: of a
  place, a turn or a size (which axes, at what rate, between what limits, with the
  thing's own value on top, read and put on the artboard or within the parent; one
  whose axes are at rates or between limits of their own is a Constraint of each axis,
  as they copy apart, since 2026-12-05); of
  the whole (Transform: a Text is followed by a point of the box of its lines, and
  anything else by its place); of a distance (100 unless said); along the path of a
  Shape; and IK, reaching up as many bones as the file says. Rive bends an IK chain
  one way, or the other where it says so; Zuri the way the chain bends as it
  stands: which way the document's chain bends says which Zuri's is told. Keys of a
  constraint's strength, rate, limits, distance, place along a path and point of a
  Text's box are keys of the Constraint.
- Gamepad listeners (since 2026-12-08): a listener's gamepad input types are one Zuri `gamepad`
  Listener, with their GamepadInputs (a button by its standard or raw index, its phase; an
  axis; connected, disconnected), on a target with a FocusData (Rive's hears none elsewhere, nor
  on the artboard: said); a change of a view-model number or bool to a value of the gamepad
  (Rive's pressed, a button's value, an axis, the value that changed) is Zuri's `padValue` (in a
  listener that hears more than the gamepad, its other Listeners set the act's own value: said).
- Text inputs: a TextInput is Zuri's (since 2026-12-07), in its TextStyle's font, size,
  weight and axes, with its `text`, `multiline` (Rive's is unless it says not), `obscured`,
  `maxCharacters`, `maxLines` and alignment across and down (since 2026-12-08); its
  TextInputText's paints are its own, its TextInputCursor its Caret and its TextInputSelection
  its Selection, each with its paints, and its FocusData its Focus. In a scroll viewport of a
  fixed size (since 2026-12-08), its width and height are that viewport's, less its padding, as
  Rive's sets its lines there. Said: its width elsewhere, which Rive's layout gives it (one in
  many lines breaks at its line breaks alone), its selected letters' own paints and
  `selectAllOnFocus`.
- Text modifiers: each group of a Text is a Modifier of it (of a Run, where its range
  is of one run), by its first range, the others Ranges of it with their mode and clamp
  (since 2026-12-06; counting their own units since 2026-12-07; one of another run than the first is said):
  units, by index or as parts of the text, where
  it starts and ends, how far it is shifted, its falloff (Rive's is where in the text
  it is, Zuri's how far into the range), strength and ease; and what the group says it
  changes: where letters are, their turn, their size about each letter's middle on
  its baseline, as Rive turns them, and their opacity where Rive fades the range
  toward it. Keys of what the group does and of its first range are keys of the
  Modifier, and of a further range keys of its Range. Rive's range holds a unit whose middle is at its end and Zuri's does not:
  its end is written a hair further on. As Rive's renderer draws them, to within a
  fifth of a percent of pixels (letters turned, moved by words, and sized).
- A stroke's dashes: the first of a DashPath's lengths is the stroke's `dash` and the
  second its `gap` (one length is both), and its offset is the stroke's `dashOffset`
  the other way round (Rive's first dash begins that far along, and Zuri's pattern is
  moved back by its own). Keys of the offset and of the two lengths are keys of the
  stroke. As Rive's renderer draws them: `dashRound` (since 2026-12-05) lays the pattern on
  round the path from the offset, once, so before it, on a path that is not a whole number
  of dashes and gaps long, is the end of the pattern, and a dash across a closed path's
  start is one. More
  lengths than two (the first two are kept), lengths that are shares of the path's
  length (the stroke is solid), a dash or gap of no length (the stroke is solid: Rive's
  is whole where its gap is nothing, and dotted where its dash is), and a Shape of
  several paths (Rive's pattern runs on from one to the next, Zuri's starts again) are
  said. A stroke whose DashPath has no length at all is left out, and said: Rive draws
  nothing of it.
- A paint's soft edges (a Feather): its strength is the paint's `feather`, its offset
  `featherX` and `featherY`, and inward is `featherInner` (on a fill: Rive's stroke
  feathers outward). Keys of the three are keys of the paint. Rive's offset is in the
  artboard's space unless it says the shape's: Zuri's `featherWorld` (since 2026-12-05),
  so it keeps its direction however the shape turns, by keys, constraints or bones, and
  keys of it are kept. A strength below
  nothing softens as the same above it (as Rive's). A softened fill that is not
  clockwise (at rest or by keys) is left out, and said: Rive draws nothing of it. To within a few levels of
  255 of Rive's renderer on a fill; where a stroke's softness overlaps itself, Zuri's
  adds up and Rive's does not.
- A stroke's trim path, and a fill's (2026-12-04): where it starts and ends, how far it is
  shifted, and whether the paths of the Shape are trimmed as one or each by itself. They
  are keyed on the paint (`trimStart`, `trimEnd`, `trimOffset`). A fill's that goes round
  past a closed path's start is filled in two pieces (Rive's joins them). futuristic's
  speedometer arc is a fill trimmed by `arcValue` through Rive's normalizer (a bind that
  reads: its operation; one only back: said). Zuri's start and end are within
  0 and 1: a trim that goes beyond them in a Rive file is cut there. A trim is
  counted from where an outline begins, and a rectangle with round corners begins
  before its first corner in Rive and after it in Zuri: under a trimmed stroke such
  a rectangle comes in as a path that begins where Rive's does (with each corner's
  own radius). Its size and radius are then not keyed, and the command says so.
- Clipping shapes: the group or the Shape that has one is clipped, it and all in it,
  to the Shape it names, or to the one Shape that shows in the group it names, with
  the even-odd rule where the file says so. An artboard that has one has what is in
  it clipped, and not its own paints. A clipping that is off is left out, but where it
  is keyed on and off: then a Clip whose `clip` is keyed, held.

- Animations, each with its frames a second, its length, how it loops, its speed and
  whether it goes a whole frame at a time (quantize).
  One with a work area is that stretch of itself. Keyed in them: the place, turn,
  scale and opacity of groups, Shapes and bones; the place, turn, scale and size of
  rectangles, ellipses, polygons and stars that are placed by their middle, a
  rectangle's radius, a star's inner radius, the place, turn and scale of a path; a
  stroke's width; solid colors; a gradient stop's color and place, and the two ends
  of a linear gradient. A key holds, goes straight, or goes along its cubic curve, as
  the file says.
- The points of a path that are keyed (where they are, their handles, their
  rounding): Zuri keys a path's outline, so the path gets a key of its outline. Where
  the points are keyed together and go one way, that is a key where they have one,
  going the same way; where they are not, it is the outline frame by frame, without
  the frames that going straight between their neighbors comes near enough to (a
  2000th of the artboard's longer side). A file's outlines are 8 MB at most, and two
  keys of a point more than 10000 frames apart are not looked between: a path
  beyond either stands still, and is named.

- State machines. A machine's inputs (numbers, bools, triggers) are Properties of
  the artboard's view model, which is called `inputs`: a host sets them by name, as
  it sets a Rive input. Two machines of one artboard with an input of one name share
  no Property: the one that is played keeps the name, the other's has a number after
  it, and that is said; so has an input of a name a property of the artboard's view
  model has (those are named first). A "/" in an input's name is a "-" (said too: Zuri parts a
  path there). Layers
  and their states: one that plays an animation (with its speed), the entry, any and
  exit states, a blend along a number, a direct blend with weights of its own. Zuri's
  states have names and Rive's have not: a state is called what its animation is, or
  `entry`, `any`, `exit`, `blend`, with a number where that is taken.
- Transitions: where to, the fade (in seconds, also where the file has it as a part
  of the animation), the wait before it as a part of the animation (also where the
  file has it in time), whether the state being left is held, a fade along a cubic
  curve or one that switches at the end, and the lots a state draws between its ways
  out. Conditions on a number (the six comparisons), a bool and a trigger; and on
  a property of the artboard's view model (2026-12-01): a number or an enum against a
  value (the six comparisons) or against another property of its kind (`with`), a
  bool being so or not, a trigger having fired, a string or a color being the same as a
  value or another property of its kind, or not (2026-12-02); through a converter, a bool turned
  over, and a number added to or multiplied (the value taken back the other way,
  unrounded, the comparison turned round where it is multiplied by less than 0; not
  for being the same or not, which a value taken back seldom is). The property is found by its number
  in the view model, or by its name through the file's manifest. A
  transition that is off is left out, and so is one with no lot where lots are drawn.
- Listeners for the pointer on a group or a Shape (enter, exit, down, up, move,
  click, drag), as older files write them and as newer ones do (one that listens for
  several things is a Listener for each): they set or turn over a bool, set a number,
  fire a trigger, report an event, and bring a group or a Shape to the pointer.
- Listeners for a change of a property of the artboard's view model (2026-12-01): a
  Listener with `event` `change` and `with` that property. What a listener does to the
  view model: sets a number, a bool or an enum to a value, fires a trigger, or adds to a
  number what Rive adds to it (from itself, through a converter that adds).
- The keyboard's focus (2026-12-03): a FocusData is a Focus (`canFocus`, `traverse`, its
  edge); listeners for focus and blur on what has one; what a listener does to the focus,
  to its own target, off everything, or on as Tab and the arrows take it. Tab goes in Zuri's
  order, which is the reverse of Rive's among the children of one parent (Zuri draws the
  last on top, Rive the first): a file's Tab order runs the other way there. Listeners for
  keys: each key a keyDown or keyUp Listener with the key's web name (`Enter`, `a`,
  `ArrowLeft`; one that names no key hears every one), on its target where that has a
  FocusData (Rive's hears a key only there, while the focus is in it), on none where it is
  the artboard's and the artboard has one (it hears every key here: Rive's, only while
  something in the artboard has focus); one of Rive's capture phase on its target is
  `capture` (since 2026-12-06; on the artboard, heard as any other, said). A letter is its lower case: with Caps Lock on the
  web names it in upper case, and the keypad's digits by what they do with Num Lock off.
  A transition's condition on the focus being in an object (with a FocusData; a group or a
  layout) is a Condition with `focused`, `eq` or `ne`; on one without a FocusData, where
  the focus never is, `ne` holds (no Condition) and `eq` never does.
- Events, by their names; one that opens a link has its address; one that plays a sound
  (an AudioEvent, since 2026-12-05) names it, the sound in the document with its bytes as
  the file has them (MP3, FLAC, WAV: the web player and Unreal decode and play it as the
  event is reported; Unity WAV, MP3 and Ogg Vorbis, not FLAC: see `docs/parity.md`, Audio); one of no sound plays none, and a sound the file has no bytes of (hosted
  elsewhere), or one no event plays, is said. An event keyed in
  an animation is a Cue of it; a transition and a listener report the one they fire.
- The machine an artboard says is played is the first, which is the one Zuri plays.
- Layouts (2026-12-01): a LayoutComponent is a Layout, and an artboard that holds one
  is a Layout of its own size and style around what it holds (Rive's artboard is a
  layout too). Its size: fixed (in points), as large as what it holds (Zuri's 0; so is a
  length in no unit or auto, which Yoga leaves to what it holds), or
  filling the room: along its parent's flow that is its share of what is to spare
  (`grow`, and `shrink` as much: where its line is too long it gives back by its size, as
  Rive's runtime sets a fill's flexShrink; not in a layout that scrolls, where Rive's does), across it its parent's `stretch` (where all its siblings fill across). Its
  style: a row or a column, wrapping, where its children go (one of Rive's nine points
  of the box, or spread out: `justify`, `alignItems`, and for its lines
  `alignContent`), its gap along the flow, its padding, its least and most sizes, its
  corners' radius, its margins, placed absolutely by its left and top (else against its
  right and bottom, else where its parent places what it lays out: `placeX`, `placeY`;
  keys of its margins too, of a length that is fixed in points, of its opacity, and of the
  side in points that places it absolutely, as keys of its `x` or `y`; a key of a side in no
  unit, which Yoga leaves unset, changes nothing and is passed over; not where its sides'
  units are keyed, said). A style is the layout's that names it by `styleId` or holds it. Its fills and strokes paint
  its box, and one that clips is clipped to it (and to the Shapes it is clipped to, as a
  group is). Its style is the one its `styleId` names. What a layout holds that is not a layout
  (a Shape, a Text, a group) Rive does not lay out: it is `absolute`, where its own
  place puts it from the layout's corner. A layout's own place, turn and scale count in
  files of 7.3 and on, as in Rive. Measured against Rive's WebGL2 renderer with the
  default instance bound, on Rive's 535 test files: 308 within a percent of its pixels
  (290 before layouts came in), 163 off by 5% or more (188); several of its layout
  tests from all off to the same (`layout_scroll_vertical`, `virtualize_blendmode`).
- Scrolling (2026-12-08): a layout with a scroll constraint (its content, in the layout
  around it, the viewport) is a Layout that scrolls, filling the viewport's box the way it
  scrolls (across, it keeps its own size), along its
  flow (down where a row wraps), from where its offset has it; with Rive's elastic physics
  it is `elastic` by its factor, goes on as far as Rive's would after a flick at 60 pointer
  events a second (`momentum`), and snaps to its items where Rive's snaps; with the clamped
  physics, or none, it stops where it is let go (as Rive's). Binds and keys of its offset,
  percent and index, the way it scrolls, are of the Layout's `scrolled` (the other way),
  `scrollProgress` and `scrollIndex`; its `dragMultiplier` is `dragRate`, and `interactive`
  and its wheel's flag are `interactive` and `wheel` (since 2026-12-08). Said: one that scrolls
  both ways or across its flow (it goes along it), round where it is a grid (one that goes
  round otherwise `loops`), one whose layout no layout holds, or on the artboard
  itself; elastic physics past 0 to 1 (Zuri's keeps to it) or of no friction or less (no momentum).
  A scroll bar (its ScrollBarConstraint) is the thumb's `scrollBar`, naming the content, its
  track the layout around it (`ownLength` where it does not size itself); one of no scroll
  constraint, or with no layout around it, is said.
- The artboard's view model (2026-12-01): its numbers, bools, strings, colors,
  triggers and enums (with their values as Options) are Properties of `inputs`, by
  their names, before the machines' inputs, with the values of the view model's
  first instance, which is the one Rive binds an artboard to when nothing else is
  said. A bind of one of them (by its number in the view model, or by its name through
  the file's manifest) to a property of what the artboard draws is a Bind of it: a number to a place, a turn (in degrees: the Bind multiplies), a size, a
  stroke's width and the like, a color to a fill's or a stroke's, a string to a run of
  text; to the object alone, back from it (`toSource`), or both ways (`twoWay`).
  Through Rive's converters (2026-12-01) where a Bind can say what they do: adding,
  subtracting, multiplying or dividing by a value, degrees to radians (all `mul` and
  `add`), and a number made a string (`decimals`: rounded to so many places, or six,
  as C++'s `to_string` writes one, up to Zuri's 9; `trimZeros`, `commas`; a string's
  zeros trimmed, or its blanks at both ends: `trim`), alone or in a group, in turn.
  Measured against Rive's WebGL2 renderer with that instance bound
  (`scripts/rive-reference`, `bind=1`): a box placed and colored by its view model,
  the same to the pixel.
- Component lists (2026-12-02): a list bound to a list of the artboard's view model is
  a NestedArtboard of the artboard of its items' view model, with a `count` of as many
  as the first instance's list has, laid out along its layout's flow and gap, each
  copy given its item's values by Starts (`copy`). Of the 535 test files of
  rive-runtime, 315 come within 1% of Rive's WebGL2 picture (310 before), 152 are off
  by 5% or more (160); `component_list_row_click` and `component_list_hit_order` from
  20% and 41% off to the same.
- A nested artboard shares its host's view model (2026-12-04), as Rive hands the host's
  instance down to what it nests: one of the host's view model, its own or the one an
  artboard of none reads by its binds' places (or, where it reads none by place and it or
  what it nests reads by name, the one the artboards that nest it hand down, where they
  agree), has each Property bound into it both ways
  (`direction` `twoWay` on a Bind with `into`), so that what it sets (a listener, a
  transition, a key, a bind back) comes up to the host, and a trigger it fires fires
  there. Not one bound to a view model by a path of its own, nor a list's rows (each has
  its own). A listener's trigger goes back through Rive's converter to a trigger as it is.
  A view model that is a property of an artboard's is its properties, each a Property named
  after both (`propertyOfAcceleratingVM-hover`, Rive's path of the two with a `-`), with the
  values of the instance it holds; read by that path, or bound into a nested artboard by a
  path of its own to it, which then shares them both ways. What an artboard reads by name or
  place of a host's view model that its own has not is a Property of its own, bound from that
  host's, as Rive finds it in what the host hands down. futuristic's 208 binds by name all
  come in.
  character-selection's menu now opens a character's page when clicked.
- What a transition does to an input or a view-model property (Rive's listener actions on
  a transition: they were counted among the layer's states, which sent futuristic's entry
  to the exit): an `Action` of the Transition, done as it starts; an event it fires, its
  `emit`; what it does to the focus is said. Rive's done as it ends
  is the same where the transition takes no time; where it takes time it is done as it
  starts, and said. futuristic's launch now brings up its dashboard (`dashboardReady`).
  (2026-12-05) An event a state fires as it is come to is fired by each way into it, and
  one as it is left by each way out of it: a Transition's `emit`, and past its first, each
  an Emit's after it (as a transition's or a listener's events past its first,
  since the same day), in Rive's order: the state's as it is left, the next's as it is
  come to, then the way's own, those it fires as it starts before those as it ends (a
  player from before Emit reports the first alone, which may be the state's and not the
  way's). A way back to its own state is none: Rive's never takes one
  (`canChangeState`), where Zuri's would start the state again. A state's as it is left by the any state's ways (which leave every
  state), and one as it is come to that no way comes to (as the entry), are said. One that
  names no event fires nothing, in Rive's too: unsaid.
- A custom property (CustomPropertyNumber or CustomPropertyBoolean, 2026-12-04; a color's
  and a string's, 2026-12-05; in a CustomPropertyGroup too, which draws nothing) bound
  only back, as it is, to a property of its kind of the
  view model is that Property: what keys it keys the Property. futuristic's speedometer
  then rises as Rive's does: its `speedControl` 9.6 a second (Rive's player, measured),
  `speedValue` with it; its `Primary Color` and `Gear` are keyed as Rive's. One with a
  value of its own gives it to the Property to start with, as Rive's bind writes it to the
  view model as it starts (where the artboard is a list's copies or shares its host's view
  model, each copy starts as its item or host has it: said). One bound from the view model or
  through a converter: said. A blend stacked as Rive's, or a direct one, of an animation that
  keys a custom color lays it over what it is each frame: said.
- Listeners for an event reported (2026-12-04): Zuri's `event` Listener, which `hears` the
  Event by its name: one a nested artboard reports, its event as that artboard has it (Rive's
  resolves it there), or one of the artboard's own. hard-choice's switches report ON and OFF
  to its host's FAST, GOOD and CHEAP, as in Rive's player. studiorun's listeners left
  out went from 89 to 19, and to none (2026-12-05): one for an event whose target is no
  nested artboard (the event itself, as Rive's editor sets it, or a group) hears the
  artboard's own, as Rive's matches in a nested artboard only; the pointer on the artboard
  itself is Zuri's Listener of no target, the whole artboard; and a change of no input,
  which changes nothing in Rive's either, is passed over unsaid.
- Joysticks (2026-12-04): Zuri's `Joystick`, in the group, Shape or bone that holds it, as
  Rive's, its box where its place there says, so that it goes with what holds it (since
  2026-12-04, later the same day; in the artboard itself, from the artboard's origin), the
  animations it poses by name, `invertX` / `invertY`, its handle (`handleX`, `handleY`, keys
  and binds of them) and what moves it (`handleSource`). One held by what Zuri has in no
  such place (a layout) is the artboard's, its box where Rive's stands in the design (its
  place carried out): with a handle source (without, Rive's box does nothing), it is said
  where that is turned or flipped (its box stays upright, unflipped), or moves, by keys,
  binds, constraints or a layout (Rive's box goes with it): studiorun's one. A source not
  in the document, an animation it poses that
  moves a joystick's handle or what one follows (Zuri's may not: that axis is left out), and
  one of a work area (Rive's poses from its first frame) are said.
- A rectangle's corners of different radii, and keys of each (2026-12-04): its `radiusTR`,
  `radiusBR` and `radiusBL`, all written, as Rive's whose corners are not linked (so a key
  of the first moves it alone; a linked one's are all its first's, and keys of another of
  them are said; one trimmed is a path, and keys of its corners are said).
  hard-choice's 27 keys of them come in.
- What a listener or a transition does to a nested artboard's input (2026-12-04): a Property
  of the host's, bound into that input both ways (`twoWay`: what the nested artboard does to
  it comes up, as Rive's shares it), which the change sets. hard-choice's host keeps two of
  its three switches on as Rive's does: FAST, GOOD and CHEAP after each click as in Rive's
  player. A nested input the host gives no value is given its kind's own, false or 0, as
  Rive's applies every nested input's value as its machine starts.
- A blend state by a number of the view model
  (Rive's BlendState1DViewModel) is a blend State whose `input` is that number's Property;
  through a converter, or of another kind, it is said and has none.

What is not imported: the command says which of these a file has ("not imported: ...";
`notes` with `--json` and from the MCP tool).

- In state machines: a blend state settles where Rive's does not. Rive applies each of
  its animations with its weight on top of what the frame before left, one after
  another, so two animations at half and half settle at a third and two thirds, and a
  value keyed by one alone comes to all of it; Zuri's blend is the even mix: said for
  each blend state of more than one animation. Rive's is an option (2026-12-02): `zuri
  import --rive-blend`, or Blend as Rive does when the editor asks, imports each blend
  state stacked as Rive's (a State's `stack`: over the frame before, or over the design
  values where Rive's 1D blend resets; its direct state never does), and nothing is said. A direct blend by an input goes by a number up to 1, where
  Rive's goes to 100 (it comes in, and is said: give it a hundredth); events a state
  fires as it is left by the any state's ways, or as it is come to by none, and what a
  state does as it is come to or left (a trigger it fires too); a trigger of a view model
  that a transition fires where its path names none (one it names is an Action that fires
  it, since 2026-12-05); the wait before a blend is left
  (Rive waits on one of the blend's animations, Zuri on a state's own: it is left at
  once); transitions with a condition on a view model's property through a converter
  of another kind,
  on a nested view model's, on a picture or an artboard, on two
  properties of different kinds, on what an object of the artboard holds, on anything
  else that is no input, or of another kind than its input (left out whole: they
  would hold always); listeners for anything but the pointer, a change of the
  artboard's view model, the focus, keys, a gamepad and events reported (text) or for a button that
  is not the first, keys held with a modifier and their repeats (Zuri's keys have neither),
  keys on what cannot have focus (they hear nothing in Rive), keys on a layout or a
  nested artboard (Zuri's key Listeners cannot target them), pointer listeners of Rive's capture
  phase on the artboard, or that stop what is no press of it (heard as any other: one of a target
  is `capture`, a press of it that stops `stopPropagation`, since 2026-12-07), a listener for focus or blur that moves the focus (Zuri's does not), focus
  given to another object than the listener's target, a condition that the focus is in what has
  no FocusData, or another test of it than `eq` and `ne` (its transition left out, as for
  other conditions not imported), and what a listener does to a view model's string,
  color or picture, by a value it heard (a pointer's, a key's), by a converter, or by
  another property than the one it changes, or to an input of another kind, and what
  a listener for a change brings to the pointer (it has none); what an event holds for a host to read,
  and where its link opens. A transition may fire during a fade in Zuri,
  and in Rive only where it is allowed to leave early: that is not told apart.
- Of layouts: lengths that are shares of the room (percent), a row or a column in
  reverse, wrapping in reverse, a gap between the lines it wraps into other than the
  one along them, borders, grids and stacks, right to left, a ratio of the
  sides kept, keys of where one is placed absolutely by a share of the room or by a side
  its start (left or top) outdoes, keys of a length that is not fixed in points, corners of different radii, a
  layout turned or scaled, one that goes to where it is laid out over time, a layout
  in a group (Rive lays it out as if the group were not there), layouts that fill
  across beside others that do not, an artboard of layouts placed by another point than
  its corner, shapes and texts that take part in a layout (a LayoutParticipant),
  nested artboards laid out (NestedArtboardLayout); a picture in a layout (Rive fits it
  to the box) and a text (Rive sets its box by it) that hold a LayoutParticipant keep
  their own size (one that holds none stands where it is in Rive's too, since 2026-12-05).
- Scripts: a `.riv` holds its scripts as Luau bytecode that Rive signs, which Zuri does not
  run: it runs scripts written for it, as source ([scripting](../dev/scripting.md)).
- Of view models: properties that are artboards and pictures, a view model five levels
  down (two came in on 2026-12-06: `rows-rows-x`; three on 2026-12-07, `rows-rows-rows-x`,
  through the first's under the 16,383rd and the others' under the 255th; four on 2026-12-08,
  `rows-rows-rows-rows-x`, through the first's under the 255th, the next two's under the 127th
  and the last's under the 256th; past those, five levels, or 65,536 properties in all, is
  said), view models no artboard is of, instances other
  than the first (but as a list's items), enums of no values; component lists of a
  list that is not the artboard's own view model's or through a converter, of items of
  several view models, or of a view model no artboard is of, or of an artboard that
  holds the list, itself or through others (it would never end), and copies past the
  4096 nested artboards an instance holds or more than 8 deep (a list in a list's row
  comes in); nested artboards (a list's copies too) of an artboard that hugs what
  it holds (Zuri's are as big as their artboard); binds of a list to anything but a
  component list; binds through a converter of another kind (a
  formula, a range, an interpolator, a list, a trigger, a script), one whose own
  values are bound, a trim of one end, a string of more than 9 places, or back through
  one,
  by a name that is
  not one of the artboard's view model (a nested or a host's), between
  kinds (a bool to a place, a color to a number), back from what Zuri turns (a turn,
  a dash's offset, a gradient's end, a faded gradient's stop), and of a property Zuri has
  no bind for (a Solo's shown group, a nested artboard's artboard, an image's picture). A
  color bound to a stop of a gradient that is faded is the Bind's, its alpha times the fade
  (`mul`, since 2026-12-05). A bind of what an animation keys is `whenChanged` (since
  2026-12-05): it writes when what it writes changes, as Rive's writes when the Property
  changes, and before the keys, as Rive's binds update before its layers apply: what an
  animation keys wins, and holds in between. A bind that Rive writes once comes in as one that writes every frame (said).
  A state machine's other binds (a blend or a listener by a view model's property).
- Keys of a gradient's opacity: Zuri's gradient has none of its own (one at rest is in its
  stops' colors), so each stop's color is keyed, its alpha so much, at the same frames;
  not where any animation keys a stop's color too (said); an elastic ease of one does not
  swing (said).
- Keys of a path that is hidden, and of its points, are of nothing drawn (it is no part of
  its Shape) and are left out, unsaid, unless its flags are keyed too.
- Keys of where a round gradient starts or ends: its start is its center (`x0`, `y0`),
  and it is keyed by its `radius`, as wide as from its start to its end at each frame
  between the first of those keys and the last (a key at each frame where that does not
  go straight).
- In animations ("keys of ..." names the object and the property): keys that are not
  numbers, colors or a run's text (what is hidden, events; which of a Solo's groups shows is in since
  2026-12-01: such a Solo holds all of them, and Zuri's `solo` says which), keys of a
  rectangle, ellipse, polygon or star that is not placed by its middle (its place is
  worked out from its size and its turn), but those of its width, height or size along
  an axis where its place, turn and origin are not keyed nor it bound and no other of those keyed
  moves its middle the same way (a width and the size along its axis always do, moving it as their product) (since 2026-12-11: its middle keyed with it, in a line), a
  triangle's size, the paints of a Shape
  whose being hidden is keyed (of one hidden and not keyed so, they are of what Rive
  draws nothing of either: left out, unsaid); a curve of values between two keys that
  differ less than they are written to (three places), and eases that are scripted, which
  go straight; and
  an elastic ease of a state machine's transition (Zuri's Transition has no swing),
  which goes straight. An elastic ease of a key is Zuri's elastic, Rive's own curve (in,
  out or both, as far past and as long a swing, an amplitude under 1 too; an easing of
  no kind Rive knows goes straight, as in Rive). An outline keyed along one is keyed a frame at a time, as
  Rive's swing has it. A curve of values (Rive's handles' heights are values, not
  parts of the way) is a cubic ease between the key's value and the next's: the same,
  to the pixel against Rive's renderer. Between two keys of one value it goes away and
  back, which no ease says: keys between, where going straight would not put it (as an
  outline's are; past what a file may have of such keys, straight, said); one that is flat
  goes straight, as Rive's does. Not in keys of a gradient's opacity, of a nested
  artboard's input or of a nested animation's speed: there it goes straight, said.
- Of constraints: one with no target, or that copies no axis (Rive's holds what it is
  on within its limits; Zuri's always follows something); each axis at a rate or
  between limits of its own where keys or binds change the constraint (they would
  change the first axis's alone: the first's are kept), limits on
  an axis that is not copied, limits that cross (Rive keeps to the least, Zuri to
  the most), one axis put within the parent and the other left (Rive puts the other
  at 0); following the path of what is not a Shape, or along one within a parent
  (it is worked out on the artboard); IK from what is not a bone; one that follows
  what is not in the document; scroll bars and the rest; keys of the rate or
  limits of a constraint that copies both axes (Zuri's are of both alike), of an axis
  it does not copy, or of a limit it does not keep to; keyed limits that cross (Rive
  keeps to the least, Zuri to the most). A bone that one of these places, or that is in what one places, is
  taken to have stood where the document has it when its paths were bound, so they
  are as bound until it moves, which is said: so are the
  bones above an IK constraint that is left out. A chain that bends one way at its
  top and the other further down is told by its top. Assets other than pictures, fonts and sounds; layouts;
  a trim path on a fill; the draw rules of an artboard itself (Zuri's Artboard has no
  `drawAt`: what it holds is drawn in its place).
- Of images: one whose picture is not in the file (it is hosted elsewhere), which
  draws nothing; a mesh that bends a picture and the slices that stretch one (the
  picture is drawn whole and flat); a blend mode; how it is fitted and sampled; and
  where a picture is to be put by another point than its middle and the file does
  not say how large it is, which is by its middle. An Image that is hidden is a group
  of what it holds. A picture that nothing drawn shows is not brought in, and that is
  said.
- Of nested artboards: one of an artboard that holds it, itself or through others
  (it would never end: the one nested artboard that closes the ring is left out, and
  the rest are kept); those past the 4096 that one instance may hold, at every level
  together, and those more than 8 deep, below which Zuri makes none; all but the
  first thing that one is said to play, and the mix of an animation it plays (its speed,
  and whether it plays, keyed or not, are the nested artboard's `speed`: one that is not
  playing holds its first frame, at 0; below 0 it stands still, said; keys that stop it
  beside keys of its speed go at its speed, said); a value given to an input that is none of its machines', and what a
  listener or a key does to one (they are as that artboard has them: a host sets them
  by the nested artboard's name); a time that is remapped; a blend mode; nested artboards
  in layouts; an animation at a remapped time with nothing playing (Rive shows that
  frame): it stands as its artboard has it, which is said. One that is hidden is a group of what it holds.
- Of text: keys of a font's axes other than its
  weight, an axis whose tag is no four letters, and what a style has besides its
  paints and its axes (OpenType features
  and the like); a run whose style is not in the file; of text modifiers, all but a
  group's first range, a first range that takes away, multiplies or takes the least,
  turning or sizing words or lines or about a point of a modifier's own (Rive turns
  each letter about its own middle), a fade of all but the range (Rive's shows the
  range alone, unless it says otherwise), varying the font, following a path; a blend mode; a text in a font that is not in the file
  (hosted elsewhere), which is a group of what it holds; how wide the lines of a Text
  are, where that places it, is worked out by shaping each run as Rive's HarfBuzz does
  (rustybuzz: kerning, ligatures, marks, any script; since 2026-12-07), without the breaking
  of lines: in several fonts, at another weight or axes than its font's own, with letters
  the font has not, broken into lines (or, down, with runs of other sizes on one line), a
  Text placed by a point that depends on that is
  near where Rive has it, and the command says so (one placed by its corner, or set
  from its middle and placed by its middle, or from its end and by its end, is where
  Rive has it whatever it is in). A font that no text drawn is in is not brought in, and that is said.
- A rounded corner of a path that bones bend is rounded as it stands in the design,
  and its curve is carried by the bones of its corner: Rive rounds it again as it
  bends. A key of such a rounding is left out and said.
- Clipping by what is not in the file, or that nothing holds: it is drawn whole, and
  said (Rive's leaves the clip out). So is clipping by what is left out of the document, and by a layout that
  holds several Shapes (a Clip to it would be to its box). (Clipping by a group that
  holds several Shapes, or by a Shape that holds others, comes in: a Clip to a group
  clips to all the Shapes drawn in it, as Rive's; and by what has no Shape that shows at
  all, a Solo's that it does not show among them, since 2026-12-05: a Clip to a group
  with nothing in it, named `nothing`, so all is clipped away, as Rive draws nothing of it.)
- Rounded corners on
  polygons and stars, corners rounded inwards, and the additive blend mode. A path inside
  a group that is inside a Shape comes in (since 2026-12-05) as the Shape's, where the
  groups put it, the group's place keyed as its own (moved by where it stands); groups
  that turn or size it unevenly (a skew), or whose turn or size is keyed, are said.
- A stacking that goes across groups. Rive stacks every Shape of an artboard by where
  it is in the file, whichever group it is in; Zuri draws a group at a time. A file
  written group by group, as Rive's editor writes them, comes out the same; one that
  is not is said to be.

A file whose groups are more than 50 deep, counting what its Shapes hold, is refused:
its document could not be read back.

A file from a newer Rive than this importer knows may have objects it has no name
for: they are counted in what is left out, and what is around them still comes in.
The numbers of the format (which is which object, which is which property) are from
the headers of Rive's own runtime, at the commit `crates/zuri-import/src/riv_keys.rs`
names (`scripts/riv-keys.py` makes that table from a checkout of the runtime). Tried
on four files of that runtime's tests, the largest of 93 shapes, some of them on
bones: they come out as the pictures they are. All 535 `.riv` files of that runtime's
tests (`tests/unit_tests/assets`) import, build and render; drawn half a second into
their first state machine or animation, 336 are within a percent of pixels of Rive's
renderer (2026-12-01, on a Mac with Apple silicon: `zuri import`, `build`, and `render
--time 0.5 --width 500 --height 500` against `scripts/rive-reference` and its `diff.py`,
every second pixel; Rive's own runtime could not load one of them; this was before the
clockwise fill rule came in, measured against Rive's Canvas2D renderer, which draws that
rule as nonzero), and of those further
off all but one say what they leave out (layouts, view models, scripting and the like):
the one is a blend state, which Rive settles otherwise (below). Compared with Rive's own renderer,
stepped to the same time (`scripts/rive-reference`: its web runtime in a browser, and
a measure of how far two pictures are apart), each of the four at 500 by 500 is within
a channel's 0.6 of 255 on average, with no more than a quarter of a percent of pixels
more than 32 apart (where an edge falls within a pixel): the off-road car a second
into its idle, the juice walk at a quarter of a second, the light switch half a
second into its machine, the electrified button at 0.1 and at 1.5 seconds into its
own. Lines dashed 20 and 20, at rest and moved on 10, made to the same end, are the
same to the pixel.

The desktop editor opens a `.riv` with File > Open, as a new document, like a Lottie
file.

## Images and fonts

These need no import step: reference the file from an asset.

```json
{ "type": "ImageAsset", "name": "logo", "bytes": "@assets/logo.png", "width": 256, "height": 256 },
{ "type": "FontAsset", "name": "Outfit", "bytes": "@assets/Outfit.ttf" }
```

Images are stored encoded and decoded by the host (the browser, Unity, Unreal; the CLI
decodes PNG). Fonts are TTF or OTF; with a variable font, a `Text` node's `weight` is animatable.
