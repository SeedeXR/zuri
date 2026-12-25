# The document format

A Zuri document is JSON. `zuri build` compiles it to a compact binary `.zur`; `zuri dump`
turns a `.zur` back into JSON. This page explains the model. The exhaustive list of types
and properties is the [schema reference](../reference/schema.md) (`zuri schema`).

## The one rule

```json
{ "type": "Shape", "name": "ball", "x": 200, "y": 150, "children": [ ... ] }
```

Every object is a `type`, its properties, and `children`. To refer to another object,
write its `name`. That is the whole syntax.

The document itself is `{ "zuri": 1, "children": [ ...Artboards and assets... ] }`.

Conventions: positions are in artboard units with **y down**; an artboard's origin is its
top-left corner; shapes are **centered on their position**; rotation is in **degrees,
clockwise**; colors are `#rrggbb` or `#rrggbbaa`; later children draw **on top**.

## Drawing

```json
{ "type": "Shape", "name": "badge", "x": 100, "y": 100, "rotation": 10, "opacity": 0.9, "blendMode": "screen", "children": [
  { "type": "Rectangle", "width": 120, "height": 60, "radius": 12 },
  { "type": "Fill", "children": [
    { "type": "LinearGradient", "x0": -60, "y0": 0, "x1": 60, "y1": 0, "children": [
      { "type": "GradientStop", "position": 0, "color": "#7af0c8" },
      { "type": "GradientStop", "position": 1, "color": "#5b8cff" } ] } ] },
  { "type": "Stroke", "color": "#ffffff", "thickness": 2, "cap": "round", "join": "round" } ] }
```

- A **Shape** combines geometry children (`Rectangle`, `Ellipse`, `Polygon`, `Star`,
  `Path`) and paints them with its `Fill` and `Stroke` children, in order.
- A **Rectangle**'s corners are each `radius` (its top left's) unless they have their own:
  `radiusTR`, `radiusBR`, `radiusBL`. One that a Track keys or a Bind binds, and that has
  none, is given `radius` as the file is built, so it mixes and binds back from what is
  drawn (a tool that lists defaults shows 0 for one that has none).
- A **Path** takes SVG path data: `{ "type": "Path", "d": "M-18 0 L-6 12 L18 -12" }`.
- A paint is a `color`, or has a `LinearGradient`, `RadialGradient` or `ShaderPaint` child.
  A gradient's stops are mixed premultiplied (toward a transparent black, no dark fringe);
  `"straight": true` mixes them as they are, as Rive and a browser's canvas do (toward a
  transparent white, white).
- `feather` on a paint blurs its edge: use it for glows and soft shadows. `featherX` /
  `featherY` move the feathered paint (a drop shadow's offset), in the shape's units, or
  with `"featherWorld": true` in the artboard's, so that the shadow keeps its direction
  as the shape turns. On a Fill,
  `"featherInner": true` feathers inward instead: the paint hugs the inside of the
  outline and fades toward the middle (an inner shadow; the offset says which edge it
  leans on).
- A stroke can be trimmed (`trimStart`, `trimEnd`, `trimOffset`) to draw part of the path
  (a fill too: what is left of each path is filled as if closed, as Rive's is),
  and dashed (`dash`, `gap`, `dashOffset`; `dashRound` lays the pattern from the offset
  round the path once, as Rive's, where it otherwise runs from the start as SVG's). With several paths in one shape, `trimMode`
  `sequential` (the default) trims them as one long path and `synced` trims each by the
  same fraction.
- A **Node** groups: it transforms and fades everything inside it. With `solo` it draws
  only one child (1 = the first, 2 = the second; 0 = all), and the hidden ones take no
  pointer input. Key `solo` to switch between children: whole numbers step, they do not
  glide.
- Siblings draw in document order, later ones on top. `order` rearranges them (higher is
  on top) and can be animated; the pointer hits what is drawn on top. `order` is a
  number like any other: in a cross-fade it moves gradually, and two siblings swap when
  their values cross.
- `blendMode` on a Shape: `multiply`, `screen`, `overlay`, `darken`, `lighten`,
  `colorDodge`, `colorBurn`, `hardLight`, `softLight`, `difference`, `exclusion`, `hue`,
  `saturation`, `color`, `luminosity`.
- A **DrawTarget** child lets its parent's `drawAt` draw what is in the parent somewhere
  else in the artboard: just over (or, with `"place": "under"`, under) its `target`,
  wherever that is, instead of in its own place. `drawAt` 1 picks the first DrawTarget,
  2 the second, 0 none (key it to switch): `{ "type": "Node", "drawAt": 1, "children":
  [ { "type": "DrawTarget", "target": "door" }, ... ] }` draws the group over `door`.
  What is moved keeps its place on screen, its clips and its fading; what is in a
  smaller one with DrawTargets of its own goes by that one's `drawAt`. (Rive's draw rules.)
  The pointer goes by the drawn order too: what a rule draws over something is over it for
  an `opaque` one (since 2026-12-08).
- A **Clip** child clips its parent to another shape: `{ "type": "Clip", "source": "mask" }`.
  With `"by": "alpha"` it clips by what its source draws, pixel by pixel (its alpha), and
  with `"by": "brightness"` by how bright that is: the source is drawn as itself, its own
  opacity taken as 1, so one kept at opacity 0 still clips (since 2026-12-12). This is in
  every build but the web's lite, which clips such a Clip by its source's outline.
  A `source` that is a group (a Node or Bone) clips to all the Shapes drawn in it, each
  where it stands, as one; a group with none drawn clips all away (as Rive's does).
  With `"fillRule": "evenodd"` a path of the shape that lies in another cuts a hole;
  with `"clockwise"` only what is wound clockwise is in (a path wound the other way is
  a hole, or alone nothing; the way round is the path's own, so a mirror does not
  change it), as a Fill's `clockwise` fills.
  `"invert": true` clips to everything but the outline of `source`: a hole in its shape.
  With `"clip": false` it clips nothing; keyed (a name, and a Track of its `clip`), a
  clip comes and goes, as a card that lets what is in it out on hover.
  What a Clip cuts away is not there to be touched either: a Listener's `target` is
  not hit there, and nothing is picked there. (The pointer goes by the outline as the
  usual rule fills it, also where the Clip or a Fill says `evenodd` or `clockwise`.)
- An **Artboard**'s own `Fill` children paint its background; `clip` (default true) clips to its bounds.
- An **Image** can be nine-sliced: `"sliceLeft"`, `"sliceTop"`, `"sliceRight"` and
  `"sliceBottom"` say how many image pixels at each side keep their size. Corners then
  stay as they are, edges stretch along their length and the middle fills the rest, so
  one small picture makes a panel or a button of any size.
- Also drawable: `Text` (needs a `FontAsset`), `Image` (`ImageAsset`), `Model` (a 3D
  `MeshAsset`), `NestedArtboard` (an instance of another artboard).
- Letters are kerned with the font's own pairs, also across Runs in the same font; a
  subset font keeps the kerning of the glyphs it keeps. Letters the font joins (its standard
  ligatures: `liga`, `clig`, `rlig`, as HarfBuzz and so Rive set them) are joined within a
  Run: "fi" in a font that has it is one glyph (each letter still counts for a Modifier, and
  the ligature gets the mean of its letters' change, as Rive's), never across a character the
  font has not (a zero-width non-joiner says not to join). A runtime built with `shaping` shapes
  each run as HarfBuzz does, as Rive's: marks placed and composed, the font's features, complex
  scripts; and right to left (Arabic, Hebrew), in the order Unicode's bidirectional algorithm
  gives, each paragraph the way its first letter goes. The Unity and Unreal libraries are
  built with it, and so is the web package's `zuri-shaped.wasm` (docs/user/web.md); a
  subset font keeps the ligatures of the letters it keeps.
- **TextInput**: text that can be typed into, as Rive's. Set as a Text in one Run (`asset`,
  `size`, `width`, `align`, `lineHeight`, `letterSpacing`, `weight`, `axes`), painted by its
  Fill/Stroke children, in one line unless it is `multiline` (then it wraps at its `width`, and
  Enter makes a new line); `obscured` shows bullets; `maxCharacters` is the most it holds, and
  `maxLines` the most lines what is typed may set it in; a `height` is the box its lines are set
  in as `verticalAlign` says. In a Layout that scrolls its way (across for one line, down for
  many), that Layout keeps its caret in view as it moves. With a
  Focus child, a press on it gives it the focus and puts the caret there, and a press elsewhere
  takes it away; a press held and moved selects (once past the drag threshold), a second press
  within half a second selects the word there and a third its line. Then what the host types
  goes in (`type_text`, a paste too), and the arrows, Home, End, Backspace, Delete, Shift to
  select, Alt and an arrow (a word; with Ctrl too, a word's part: `HTML|Parser`), Cmd and an
  arrow (the line's end) and the system key's A work on it (`key_with` gives the keys held), as
  Rive's. A `Caret` child draws the caret with its own paints (blinking every half
  second), a `Selection` child what is selected, behind the letters. Its `text` is what is in
  it: a Bind with `"direction": "twoWay"` gives it to the view model, and text set from there is
  typed into afresh. Only in a build with text.
  ```json
  { "type": "TextInput", "name": "field", "asset": "Outfit", "size": 20, "width": 150, "children": [
    { "type": "Fill", "color": "#ffffff" }, { "type": "Focus" },
    { "type": "Caret", "children": [ { "type": "Fill", "color": "#ff0000" } ] },
    { "type": "Selection", "children": [ { "type": "Fill", "color": "#3355ff" } ] },
    { "type": "Bind", "source": "name", "property": "text", "direction": "twoWay" } ] }
  ```
- **Text on a path**: `"follow": "ring"` sets a Text along the outline of the Shape named
  `ring`, its baseline on the line and each letter turned to it. `position` (0..1) is
  where along the outline the text starts, or with `"align": "center"` / `"right"` where
  it is centered or ends; animate it to send the text along the path. A closed outline
  wraps; letters past the end of an open one are not drawn. `width` does not wrap it,
  and a second line runs beside the first at the same places along the path (so on a
  tight curve its letters crowd or spread). Mirrored, the text stays on its side of the
  line. See [`examples/badge.json`](../../examples/badge.json).
- **A Text's box.** With a `width` its lines wrap and `align` works within it
  (`justify`: each line a paragraph goes on after is as wide as the box, by its spaces
  before its last letter, with that letter's spacing left at the end, as Rive's; the
  paragraph's last, and one an ellipsis ends, are set from the left); with
  `"noWrap": true` they are not broken. With a `height` as well it has a box:
  `verticalAlign` (`top`, `middle`, `bottom`) says where the lines are in it, and
  `overflow` what becomes of what does not fit: `visible` (it runs out of the box),
  `hidden` (the lines that do not fit whole are left out; the first always stays),
  `clipped` (cut off at the box: below only, when it has no `width`), `ellipsis` (as
  `hidden`, and the last line ends in an ellipsis: the font's, or three full stops, in
  the size of what they follow; every line too wide for the box is cut short the same
  way, so a `noWrap` title with a `width` ends in one) and `fit` (set smaller, all of
  it, until it is in the box). `letterSpacing` puts more room between the letters of a
  line (none after its last; a Run can have its own), `paragraphSpacing` after each
  line that a newline ends. In a Layout a Text with a `height` takes that much room,
  and one that is `clipped` no more than its `width` across.
- A **Text** in one style has `text`, `asset`, `size` and `weight`. For several styles,
  give it **Run** children, each with its own `text`, `size` and `weight`:

  ```json
  { "type": "Text", "asset": "Outfit", "width": 240, "children": [
    { "type": "Fill", "color": "#c9d1e6" },
    { "type": "Run", "size": 17, "text": "Laid out " },
    { "type": "Run", "size": 17, "weight": 700, "text": "at run time", "children": [
      { "type": "Fill", "color": "#7af0c8" } ] } ] }
  ```

  The Runs are set one after another as one text: lines wrap between and inside them,
  and a line is as tall as the largest size on it. A Run with a Fill or Stroke of its own
  is painted by it, on top; the others by the Text's. A Run is set in the Text's font
  unless it names an `asset` of its own. Its `size` and `weight` are its own (16 and 400
  unless it says otherwise: it does not take the Text's), and the Text's `text` is not
  shown once it has Runs. A variable font's other axes are set by `axes`, each a tag of
  four letters and a number (`"axes": "opsz 14 slnt -10"`), on a Text or a Run; an axis
  not named is as the font has it, and a `wght` there wins over `weight`. A Run's are set
  over its Text's (what it names is its own, the rest its Text's), but for the Text's
  `wght`: a Run keeps its own `weight`. A Run's `text` can be bound and its `size` and `weight`
  animated, like any property.
- A **Modifier** child of a Text changes some of its letters where they stand: letters
  that come in one by one, a wave through a word, a line that slides in.

  ```json
  { "type": "Text", "asset": "Outfit", "text": "One by one.", "children": [
    { "type": "Fill", "color": "#e8ecf6" },
    { "type": "Modifier", "name": "unwritten", "units": "letters",
      "end": 1.25, "falloffFrom": 0.2, "opacity": 0, "y": 12 } ] }
  ```

  With its `shift` keyed from -0.25 to 1, the range goes from all of the text to none
  of it: what is in it is not written yet (faded out, and 12 lower), and the first
  fifth of the range is where a letter is on its way in.

  ```json
  { "type": "Track", "target": "unwritten", "property": "shift", "children": [
    { "type": "Key", "frame": 0, "value": -0.25 }, { "type": "Key", "frame": 110, "value": 1 } ] }
  ```

  Its **range** says which: `units` is what it counts (`characters`, every one of the
  text as it is written, so the same letter wherever the lines break; `letters`,
  without the spaces; `words`; `lines`, as the text is broken), and `start`
  and `end` are parts of the text from 0 to 1 (the default is all of it), or with
  `"byIndex": true` a count of units from 0 (`start` 1 and `end` 2 is the second word).
  `shift` moves the range along: key it, or bind it to a number, and the change runs
  through the text. A unit is in the range where its middle is, from `start` up to
  `end` and not at it, so two ranges that meet share nothing. A range that ends before
  it starts holds nothing (before 2026-12-01 it held the units between its end and its
  start).

  Its **change** is what a unit in the range gets: moved by `x` and `y`, turned by
  `rotation`, sized by `scaleX` / `scaleY`, faded to `opacity`. A unit is turned and
  sized as one, about a point of its own box (`originX` / `originY`, each from 0 to 1:
  the default is the middle of the word, or the letter, on its line). `strength` is how
  much of the change applies, and `"invert": true` gives it to what is outside the
  range and leaves what is inside.

  With `falloffFrom` and `falloffTo` (parts of the range, 0 to 1) the change comes in
  and goes out over some of the range instead of at its edges: `"falloffFrom": 0.25`
  lets it grow over the first quarter, `"falloffTo": 0.75` lets it go over the last,
  and both at 0.5 make a peak in the middle (so do two that cross: a unit gets the
  lesser of them). That is along a straight line, or with
  `"interp": "cubic"` along the curve of `easeX1` .. `easeY2`.

  Several Modifiers apply in order. One inside a Run is for that Run alone and counts
  its letters and words (lines are the Text's lines there too). The dots of an
  `ellipsis` are not counted: they go with the letter they follow. A Modifier moves ink, not room: the lines, the Text's box and what a
  Layout gives it stay those of the text without it, and letters that are faded out
  are still there to a Listener or a Clip. On a path (`follow`) a letter is moved from
  where it stands on the line, the line's way. See
  [`examples/typing.json`](../../examples/typing.json).

  Several ranges for one change, as Rive's ranges of one modifier group: a **Range** inside
  the Modifier has a range of its own (of its own `units`, or else the Modifier's: `start`, `end`, `shift`,
  `byIndex`, falloff, `strength`, `invert`) and a `mode` for how it comes into what the
  Modifier's own range and the Ranges before it hold: `add` (the default), `subtract`,
  `multiply`, `min`, `max`, `difference`; `"clamp": true` keeps that within 0 and 1 (on the
  Modifier, after its own range); a Range can be keyed and bound as its Modifier can:
  `{ "type": "Modifier", "units": "letters", "end": 0.5, "opacity": 0, "children": [
  { "type": "Range", "start": 0.25, "end": 0.75, "mode": "max" } ] }` fades the first three
  of four letters.

  For a Rive file's modifiers: its Offset is `shift`; its opacity modifier hides what
  is outside the range unless inverted, which here is `"opacity": 0` with
  `"invert": true`. Not there yet: a variable font's axes, and a path of the Modifier's own.

- A **ScriptedNode** draws what its `script` (a ScriptAsset, in a build with scripting: see
  Data binding) draws, as Rive's scripted drawable: each frame its `advance(self, seconds)`,
  then its `draw(self, renderer)`, where `renderer:drawPath(path, paint)` draws a `Path` (`Path.new()`, then
  `moveTo`, `lineTo`, `quadTo`, `cubicTo` and `close` of points `Vector.xy(x, y)`, and `reset`)
  with a `Paint` (`Paint.new()`, or `Paint.with{ style = "fill" | "stroke", color =
  0xAARRGGBB, thickness, cap = "butt" | "round" | "square", join = "miter" | "round" | "bevel" }`),
  in the node's own place, in the order drawn (4096 paths a frame at most). Its
  `ScriptInput` children are its inputs (not named `init`, `advance`, `draw` or `update`).
  A build that runs no scripts draws nothing of it; a runtime from before 2026-12-09 skips it.
  Not yet: gradients, a blend mode, clipping, `save`/`restore`/`transform`, pictures and text;
  an outline of its own (what it draws is not hit by the pointer, shields none as `opaque`,
  and takes no room in a Layout).

- A **ScriptedLayout** in a Layout is a ScriptedNode that is laid out as its script says, as
  Rive's scripted layout: its box (from its own place) is the size its `measure(self)` gives
  back, a `Vector` (none, 0 by 0, or a failure takes no room, nor a gap), asked whenever its Layout is arranged or
  an input of its own changed; its `resize(self, size)` is told the size it came to where that
  changed, before it draws. It is pressed within its box. Its inputs are not named `init`,
  `advance`, `draw`, `update`, `measure` or `resize`. A build that runs no scripts gives it no
  room. Not yet: the room a Layout has does not limit what it measures, and it does not grow,
  shrink or stretch (as a Text does not); `resize` is given no display scale.

- A **ScriptedPathEffect** in a Fill or a Stroke (one to a paint) changes the outline it
  paints, as Rive's scripted path effect: its script's `update(self, path)` is given the
  outline (after the paint's trim, before a dash) as a `Path` whose `cmds` are its verbs (0
  `moveTo` x y, 1 `lineTo` x y, 4 `close`; curves come as the lines they are painted with),
  and gives back the `Path` that is painted (as a ScriptedNode's). Given nothing back, or
  failing, or an outline of more than 2^18 numbers, the outline is painted as it is. It is
  asked again only where the outline or its inputs have changed (its inputs are set on its
  `self` each time; its `update` is the effect). Its `ScriptInput` children are its inputs (not named `init` or
  `update`). A build that runs no scripts paints the outline as it is; a runtime from before
  2026-12-09 skips it. Not yet: with a Text whose letters fade one by one, it is left out.

## Layout

A **Layout** arranges what is inside it in a row or a column, like a CSS flex container,
and can paint its own box:

```json
{ "type": "Layout", "name": "button", "padding": 9, "gap": 6, "radius": 8, "alignItems": "center", "children": [
  { "type": "Fill", "color": "#4f7cff" },
  { "type": "Shape", "children": [ ... an icon ... ] },
  { "type": "Text", "asset": "Outfit", "text": "Open", "size": 13, "children": [ ... ] } ] }
```

- Its children that are drawn (Shapes, Texts, Images, Models, NestedArtboards, Nodes and
  other Layouts) stand one after the other along `flow` (`row`, the default, or
  `column`), `gap` apart, `padding` in from the edge (`paddingLeft`, `paddingTop`,
  `paddingRight` and `paddingBottom` add to it on one side: `"padding": 6, "paddingLeft": 8`
  is 14 on the left and 6 elsewhere). Each takes the room of its own
  box: what it draws, turned and scaled as it is. A Text takes the room of its lines
  (so a label keeps its height whatever its letters are), and one set along a path
  takes none. A Layout starts at its top-left corner.
- With `width` (or `height`) 0 a Layout is as large as what it holds, so a button fits
  its label and grows when the label does. With a size of its own there may be room to
  spare along the flow: `justify` puts the children at the `start`, the `center` or the
  `end` of it, or spreads them out (`spaceBetween`). Across the flow, `alignItems` puts
  each at the `start`, `center` or `end`.
- `minWidth`, `maxWidth`, `minHeight` and `maxHeight` hold a Layout's size, whatever
  it holds and whatever `grow` or `stretch` would give it: with `"minWidth": 100` a
  Layout that fits 80 of content is 100 wide and has 20 to spare for `justify`; with
  `"maxWidth": 50` one that grows stops at 50 (the room it leaves is not handed to the
  others that grow). Where a `max` is under its `min`, the `max` wins, and a `max` of 0
  is 0: key `maxHeight` down to it to fold a Layout away. They hold the Layout's own
  box only: a Text inside keeps the width it has.
- With `"wrap": true`, a child that does not fit along the flow starts a further line:
  a row below (or, in a column, a column to the right), `gap` away. Each line is as
  tall as its tallest child, the lines start at the top (the left, in a column), and
  `justify`, `alignItems` and `grow` work line by line; `alignContent` puts the lines
  together in the middle of the room across (`center`) or against its end (`end`). The room is the Layout's own
  size along the flow, or the one its parent gives it with `grow` or `stretch` (a row
  of tags in a column that stretches it, say); a Layout that fits its content has one
  line, unless a `maxWidth` (`maxHeight`, in a column) stops it short.
- With `"scroll": true` a Layout shows its children inside its box only, and what does
  not fit along the flow can be scrolled into it: a list is a column with a `height`
  (or a `maxHeight`) and more rows than fit. A press inside the box takes hold of the
  content and a drag moves it, as far as it goes; `scrolled` is how far that is, in
  the Layout's units, and can be keyed or bound
  (`{ "type": "Bind", "source": "pos", "property": "scrolled", "direction": "twoWay" }`
  lets the host read where a drag left it, and set it:
  `scrolled` is always kept between 0 and what does not fit). The wheel scrolls it
  too, where the host passes it on (the web player, the Unity views and the Unreal
  widget do): the innermost Layout under the pointer that has further to go that way
  moves, and one that scrolls the other way around it has what is across; the row
  that the wheel brings under the pointer is entered, and the one it takes away is
  left, without the pointer moving (to the Listeners it is a move: one for `move`
  on that row hears it). A Layout whose `scrolled` is keyed by what is
  playing (the animation, or the state a layer is in) is where its keys say, and
  neither a drag nor the wheel moves it: in a state that does not key it, they do. A Layout that wraps
  scrolls its lines instead (a row of chips scrolls down). A strip that scrolls
  sideways inside a list that scrolls down: a press on the strip holds both, and each
  follows the pointer its own way. What is scrolled out of the box cannot be pressed,
  rows that are NestedArtboards included.
- Let go of, the content stops where it is, unless the Layout says otherwise.
  `"momentum": 0.5` lets it go on the way it was going and slow to rest (the number is
  in seconds: it goes as far again as its speed would take it in that long, and covers
  about two thirds of what is left in each such time; 0.5 is like a phone's list). It
  stops at either end, unless it is `elastic`: `"elastic": 0.66` (Rive's) lets a drag,
  or its momentum, take it past an end, less and less (what is past the end, to that
  power; 1 goes with the pointer), and let go it springs back; it bounces where it all
  fits too, and its `scrollProgress` stays at 0 or 1 meanwhile (the wheel stops at the
  ends). `"snap": true` brings it to rest with a child at the Layout's
  start: the child nearest to where it was let go, or with `momentum` to where it
  would have stopped (pages, a carousel). A press on it while it is still going stops
  it, and so does the wheel (a Layout that snaps comes to rest at its nearest child once
  the wheel has been still for 0.15 s);
  set somewhere else meanwhile (a key, a Bind, the host), it is there. What it brings
  under a mouse that stays where it let go is entered, and what it takes away is left.
  `scrollProgress` says what `scrolled` says as a part of the way, from 0 to 1: bind
  it for a page indicator, or set it. `scrollIndex` says it by the children: which is at the
  start, and how far toward the next (1.5 is halfway from the second to the third; in a row
  that wraps, a line counts as its first child); set it to bring a child to the start.
  `"loops": true` makes a carousel: past its last child comes its first again, a gap on, and
  it scrolls on either way without end (not one that wraps); it snaps round, its `scrollIndex`
  goes round with it, and its `scrollProgress` stays 0. Each child shows once, so give it
  enough children to fill its box and more. A scroll bar's thumb is a Layout inside its track (a
  Layout: the thumb takes room in it as any child does, so keep it the only one there, or
  make it `absolute`) with `"scrollBar": "list"`: it goes along its track as
  far as the list has gone and is as long as the part of the list that shows (`"ownLength":
  true` keeps its own). Dragged, it takes the list with it; a press on its track beside it brings
  its middle there. What is inside it is laid out at its own size (paint it with a Fill and a
  Stroke). See
  [`examples/pages.json`](../../examples/pages.json).
- A tap is not a scroll, and a scroll is not a tap. The content stays where it is
  until the pointer has gone further than the drag threshold along the Layout (8 pixels
  of the surface until the host sets it; see the host guides), and from there
  on goes with it (nothing jumps). A press that has moved a Layout, in this artboard
  or in one nested at any level,
  is a scroll: from then until it is let go the pointer is on nothing, for every
  Listener of every artboard in the instance (an `up` Listener of what was pressed
  fires, what was hovered is left, nothing is clicked). The Layouts held go on
  following meanwhile, wherever the pointer goes. A press against the end of a list,
  which moves nothing, stays a press. A Layout whose `scrolled` is bound from a
  Property one way is where the Property says, and a press does not take hold of it.
  The scene has one pointer and one button, and the runtime keeps to them whatever the
  host has: a press begins when a primary button goes down and ends when it goes up or
  its pointer leaves, and meanwhile no other pointer (a second finger, a mouse beside a
  finger) is the scene's, nor is another button. The host reports, for every press, its
  release or the pointer leaving.
  Let go, the pointer is on what is under it again. Against an end of the list the
  threshold is not spent: a press there that comes a little way back is still a press
  (not on one that is `elastic`, which goes past it).
- Not there: a list inside a nested artboard
  moves together with one around it that scrolls the same way, where the inner one
  should go first. A `scrolled` that is keyed is put back by the key every frame, and
  a press that goes along such a Layout is lost to what is in it. See
  [`examples/list.json`](../../examples/list.json).
- A child with `"absolute": true` takes no room and is not placed: it stays where its
  own `x` and `y` put it, from the Layout's corner, and does not go with what scrolls
  (a badge on a card, a header over a list). A Layout that scrolls still cuts it to
  its box, and a press on it there can still drag the Layout. It is for a direct
  child of a Layout: anywhere else it is a compile error. One that is a Layout stands
  each way as its `placeX` and `placeY` say: from the corner (`start`, the default),
  against the far side (`end`: `x` back from it with a negative number), or where the
  parent's `justify` and `alignItems` put what it holds (`flow`); `x` and `y` move it
  from there.
- A Layout inside a Layout keeps its margins clear about it (`margin`, and `marginLeft`
  ... `marginBottom` added to it): it takes that much more room in the flow and stands
  that far in, as CSS's margin; stretched, it is the room less its margins.
- A Layout inside a Layout can take the spare room: `grow` is its share of it (an empty
  Layout with `"grow": 1` is a spacer), and `"alignItems": "stretch"` on the parent
  makes it as large as the room across, whatever its own size. Where a line is too long
  for its room, the Layouts with `shrink` take the difference back, each by its `shrink`
  times its size, as a flexbox shrinks them; those without keep theirs. (Not in a Layout
  that scrolls, where a flexbox does; nor below what a child holds, where one stops.) Only Layouts change size, and only upright ones (a turned Layout keeps its
  size); a Shape is as large as its geometry says.
- Fill and Stroke children paint the box (`radius` rounds its corners). It can be
  clicked (a Listener's `target`), clipped to (a Clip's `source`) and followed like a
  Shape. To cut off what sticks out of the box, give the Layout a Clip that names it:
  `{ "type": "Clip", "source": "card" }` inside `card`.
- Inside a Layout, the `x` and `y` of a child that is not `absolute` move it from the
  place the Layout gives it,
  without moving its neighbours: animate them for a nudge on hover.
- See [`examples/card.json`](../../examples/card.json) and, for wrapping,
  [`examples/chips.json`](../../examples/chips.json).

## Animation

```json
{ "type": "Animation", "name": "bounce", "fps": 60, "duration": 60, "loop": "pingpong", "children": [
  { "type": "Track", "target": "ball", "property": "y", "children": [
    { "type": "Key", "frame": 0, "value": 90, "interp": "cubic", "easeX1": 0.55, "easeY1": 0, "easeX2": 1, "easeY2": 0.45 },
    { "type": "Key", "frame": 60, "value": 210 } ] } ] }
```

- An Animation with **`"quantize": true`** goes a whole frame (of its `fps`) at a time, as
  a flipbook does, not smoothly between them (Rive's quantize).
- An Animation's **`speed`** multiplies its time (a State's `speed` multiplies it again).
  Below 0 it plays backwards: a one-shot starts at its end and ends at its start (the
  scene then settles), a loop and a pingpong run the other way; a seek goes to that
  time of the timeline, and it plays on backwards from there; a State's `exitTime`
  counts what has been played, either way.
- A **Track** can also key a view-model Property: its `target` is the Property's name and
  its `property` `value` (a number, a bool as 0 or 1, a color as `"#rrggbb"`, a string
  (one that begins with `#` as `textValue`), an enum's place; not a trigger; each key of
  the Property's own kind); a Bind carries it on, into a nested artboard too. In a
  cross-fade a number or a color goes from what it was as the fade began, and in a blend
  it is mixed as any value is (Rive's do the same; a color in a `direct` state, or a
  blend stacked as Rive's, mixes over what it is each frame); a bool, an enum or a string
  is whole from half way.
- A **Track** animates one property of one object. Any number or color property can be
  animated, including gradient stops, trim values, 3D rotation, shader parameters and font weight.
  The property has to be one the `target` has, and one that holds a value: a Stroke
  has no `opacity` (its Shape has), and an `asset` names another object. The compiler
  says so and lists what the object does have.
- `duration` is in frames; `loop` is `oneshot`, `loop` or `pingpong`.
- A **Key**'s `interp` governs the segment that starts at it: `linear`, `hold`,
  `cubic` (CSS cubic-bezier control points; `easeY1` / `easeY2` outside 0..1 make it
  overshoot) or one of the elastic ones, which swing past the next key's value and
  back like a spring, each swing smaller (by 2^-10t, as Rive's), and there at the end:
  `{ "type": "Key", "frame": 0, "value": 0, "interp": "elasticIn", "amplitude": 2, "period": 0.3 }`.
  `elastic` swings on arriving, `elasticIn` on leaving, `elasticInOut` both (half the
  distance each way). `period` is how long one swing takes, as a part of the way to
  the next key (0.5 by default, and for 0); `amplitude` is how far it goes (1 by
  default; under 1 the first swing still goes all the way, the rest so far). A color does not go past the next key's: it waits there while the curve is beyond.
  A `script` (a ScriptAsset, in a build with scripting: see Data binding) eases it in
  place of its `interp`, as Rive's interpolator does: its `transform(self, t)` is given how
  far the segment has gone (0 to 1) and gives how far its value is (a number past 0 or 1
  overshoots); its `ScriptInput` children are its inputs (not named `init`, `transform` or
  `update`). Anything but a number, a frame's time for scripts spent, or a build that runs
  no scripts: at a constant rate. A Transition's `script` eases its fade the same way (held
  to 0 to 1). A runtime from before 2026-12-08 refuses a file with one.
- `value` may be a number, a `#color`, or a string. Keying a Path's `d` morphs the path
  when both keys have the same commands.
- A **Cue** reports an Event when playback passes its frame:
  `{ "type": "Cue", "frame": 18, "emit": "landed" }`. It fires on every lap of a loop and
  in both directions of a pingpong, at most once per `advance`, and not when time runs
  backwards (a negative `speed`) or when the host seeks. In a state machine the current
  state reports its cues (in a blend state, the animations that have weight); a state
  that is being faded out is silent.
- A Cue with an `input` fires that trigger Property when playback passes its frame (for
  the whole of the next frame, as a Transition's Action does; a Bind takes it on into a
  nested artboard): `{ "type": "Cue", "frame": 4, "input": "poke" }`.
- A **Joystick** poses the scene with a handle:
  `{ "type": "Joystick", "name": "look", "xAnimation": "lookAcross", "yAnimation": "lookDown" }`.
  Its `handleX` and `handleY` go from -1 to 1, and each says how far into its animation
  the scene is: -1 is the animation's first frame, 0 its middle, 1 its last (beyond
  them the first or last key holds). One axis is enough. `"invertX": true` or
  `"invertY": true` runs that axis the other way. Move the handle by keying
  `handleX` and `handleY` in the animation that plays, or with a Bind inside the
  Joystick (`{ "type": "Bind", "source": "gaze", "property": "handleX" }`) so the host
  steers it through the view model.
  - The animations a joystick scrubs are poses: nothing plays them unless asked to by
    name, and one that is being played by name is left to play (so it can be watched
    and edited). They cannot key a joystick's handle.
  - What a joystick poses is applied after the state machine or animation that is
    playing and after the binds, in document order, and the Cues of its animations are
    not reported. Keep the properties it poses to itself: one that the playing
    animation also keys is written twice a frame (the joystick wins), and such a scene
    never comes to rest.
  - A handle can follow an object: `"handleSource": "aim"` puts the handle where that
    object is drawn (with what its parents, a Layout and its Constraints do to it) in
    the Joystick's box, which is `width` by `height` about its `x`, `y`
    (`originX` / `originY`, 0.5 by default, say which point of the box that is): -1 at
    the left or the top edge, 1 at the right or the bottom, and no further. An axis the
    box has no size along is left as it is (a slider has one). With a Listener that
    moves the object to the pointer (`alignTarget`), the pointer steers the joystick.
    A Joystick in a group (a Node, a Shape or a Bone) has its box in the group's space,
    and the box goes with the group as it moves, turns or is sized.
  - See [`examples/joystick.json`](../../examples/joystick.json) (keyed) and
    [`examples/look.json`](../../examples/look.json) (a face that looks at the pointer).

## State machines

A state machine decides which animations play, in response to data.

```json
{ "type": "StateMachine", "name": "Button", "children": [
  { "type": "Layer", "name": "interaction", "children": [
    { "type": "State", "name": "entry", "kind": "entry", "children": [ { "type": "Transition", "to": "idle" } ] },
    { "type": "State", "name": "idle", "animation": "idle", "children": [
      { "type": "Transition", "to": "hovered", "blend": 0.15, "children": [
        { "type": "Condition", "input": "hover", "op": "eq", "value": 1 } ] } ] },
    { "type": "State", "name": "hovered", "animation": "hover", "children": [ ... ] } ] },
  { "type": "Listener", "target": "body", "event": "enter", "input": "hover", "action": "set", "value": 1 },
  { "type": "Listener", "target": "body", "event": "exit",  "input": "hover", "action": "set", "value": 0 } ] }
```

- **Layers** run at the same time; later layers override earlier ones on the same property.
- **States**: `animation` (plays one), `entry` (where a layer starts), `any` (its
  transitions apply from every state), `exit`, `blend` (mixes its `BlendAnimation`
  children along a number `input`).
- A **Transition** fires when all its **Conditions** hold. `blend` is the cross-fade in
  seconds. `exitTime` (0..1) waits for that fraction of the source animation first.
  A trigger condition is true in the frame the trigger fired, and each trigger drives at
  most one transition per layer per frame.
  During a cross-fade the state being left keeps playing underneath. A transition that
  fires while a cross-fade is on screen fades from the picture as it is at that moment:
  the two states that were mixing stop there, and what the new state does not animate
  stays where it stopped.
- A cross-fade is linear unless the Transition says otherwise: `"interp": "cubic"` with
  `easeX1` .. `easeY2` eases it, `"interp": "hold"` switches at the end. `"pause": true`
  freezes the state being left for the length of the fade.
- **Action** children of a Transition (or a Listener) change view-model properties when
  it fires: `{ "type": "Action", "input": "score", "action": "add", "value": 1 }`. A
  trigger fired by a Transition's Action fires on the next frame, for every layer.
  One with a `script` (a ScriptAsset, in a build with scripting: see Data binding) runs the
  script's `performAction(self)` instead, and does nothing else; its `ScriptInput` children
  are its inputs (not named `init`, `performAction` or `update`). The context its `init` is
  given reads and writes the view model as Rive's does: `context:viewModel()`, then
  `getNumber(name)`, `getString`, `getBoolean`, `getColor` (a number, `0xAARRGGBB`),
  `getEnum` (an Option by name) and `getTrigger` give the Property of that name and kind
  (nil where there is none), whose `value` is read and written (a trigger's `fire()`)
  within `performAction` (the view model is the action's: a converter's or a condition's
  context gives none).
  What it wrote is written when it ends, to the (first) Property of its name, where it can hold it (an enum also
  takes an Option's position; what one cannot hold is said), even where it then failed; what
  it fired fires (a Transition's on the next frame). A script's context is its own, reading
  through to the runtime's, which none can change. A build that runs no scripts
  passes such an Action by; a runtime from before 2026-12-08 refuses a file with one.
  **Emit** children report more Events: a Transition or Listener reports its own `emit`,
  then each Emit's, in order (`{ "type": "Emit", "emit": "chime" }`). A runtime from before
  Emit skips it, and so its Event, and plays the file all the same.
- A **Condition** compares its `input` with `value`, or with another Property:
  `{ "type": "Condition", "input": "health", "op": "lt", "with": "threshold" }`. A string
  or a color is `eq` or `ne` a string or a `#color` value, or a Property of its kind
  (`{ "type": "Condition", "input": "mode", "value": "go" }`; a string that begins with `#`
  is spelled `textValue`, as a Key's is); `lt` and the rest of them are false, as in Rive.
  One that says neither (a number `value`, none, or a number Property, as files made
  before 2026-12-02 have) compares the string's or the color's number, as it did.
  One with a `script` (a ScriptAsset, in a build with scripting: see Data binding) holds
  where the script's `evaluate(self)` gives back `true`, asked each time its Transition is
  weighed, and compares nothing else; its `ScriptInput` children are its inputs, as a
  Bind's are (not named `init`, `evaluate` or `update`). Anything else it gives back, an
  error, a script past its time limit, or a build that runs no scripts: it does not hold.
  As Rive's, it is asked only where the Conditions before it hold. (A runtime from before
  2026-12-08 refuses a file with one: it needs an `input`.)
  `{ "type": "Condition", "script": "over", "children": [ { "type": "ScriptInput", "name":
  "n", "source": "n" } ] }`.
- `chance` makes a choice random: when the first Transition that could fire has a
  `chance`, one is drawn from those that could fire and have one, in proportion (1 and 3
  = one time in four, three in four). The draw is repeatable: the same file and the same
  calls give the same sequence.
- A `direct` State mixes its **BlendAnimation** children independently: it starts from
  the design values (what the document says, before any animation) and lays each
  animation over them in order, at its own weight: `value`, or a number Property named
  by `input` (0..1). Like any state it replaces what earlier layers set on the
  properties it animates, so put a base animation first, at weight 1, if there is one.
- A blend or direct State's **`stack`** says how its animations are laid together.
  `none` (the default) is the above. `frame` is Rive's: each animation in turn, at its
  weight, over what is there, which the frame before left (a blend lays the lower of the
  two around its input, then the higher): the result hangs on their order and settles
  over frames (two at half and half come to a third and two thirds). `design` is Rive's
  1D blend with its Reset: the same, over the design values. The `.riv` importer writes it when
  asked to (`zuri import --rive-blend`, or the editor's question).
- A **Listener** turns a pointer event on a `target` (`enter`, `exit`, `down`, `up`,
  `click`, `move`) into a change of a view-model property (`set`, `toggle`, `fire`, `add`).
  Omit `target` to listen on the whole artboard. An `up` Listener also fires when the
  pointer leaves the surface in the middle of a press that began on its `target`, so
  that what `down` set does not stay set; that was the release, and it is not told
  again if the pointer comes back and is let go.
- An `event` Listener hears an Event reported: the one named by `hears`, of what its
  `target` (a NestedArtboard, any copy of it) plays, or with no `target` of this artboard
  (a Cue, a Transition or a Listener of it), as the step it was reported in ends (Rive's
  hears a nested artboard's in its frame). What a Listener reports between steps (the
  pointer's) is heard by none.
- A `drag` Listener fires at every move of the pointer after it was pressed on the
  `target`, wherever the pointer has gone since, until it is let go or leaves the
  surface: also in a nested artboard, and past the edge of a list that it is a row of.
  Where a press could be a drag and the scroll of a Layout as well (a slider in a list,
  a row to swipe aside), the way the pointer sets off decides, once it has gone further
  than the drag threshold: further across the Layout than along it, the press is the
  drag's for good and the Layout lets go; along it, the Layout scrolls and the drag is
  over. To keep a Layout from ever taking the press on something, make that `opaque`.
- A Listener for a pointer event can move an object to the pointer: `"alignTarget":
  "ring"` sets that object's `x` and `y` (within its parent) each time the Listener
  fires. With `move` on the whole artboard that is a cursor of your own; with `drag` it
  is something to drag about. `"preserveOffset": true` keeps the object as far from the
  pointer as it was when the Listener began to fire (for a `drag`, at the press), so a
  card taken by its corner is not pulled to its middle. The Listener still does the
  rest of what it says (an `input`, an `emit`). A Listener that fires as the pointer
  leaves the surface (`exit`, or an `up` for a press that left) moves nothing: there is
  no pointer to go to. What an animation keys, or a Bind
  writes, wins as it always does: move something that neither does. See
  [`examples/drag.json`](../../examples/drag.json).
- A pointer event is for everything under the pointer: every Listener whose `target`
  is there hears it, and so does every nested artboard there. `"opaque": true` on
  something drawn (Rive's "Opaque Target") keeps the pointer from what is drawn under
  it (in the order things are drawn: a `drawAt` that draws a group over something puts it
  over that for the pointer too): where the pointer is on it, the Listeners of what is under hear the pointer leave
  (a press of theirs that is open stays open), a nested artboard under it has none of
  the pointer, and a Layout under it is not scrolled, by a drag or by the wheel: not
  even the Layout it is in (a header over a list). On a group it is that of everything
  in the group; on a NestedArtboard, of its box; inside a nested artboard it shields
  what the artboard around has under that. What is not drawn shields nothing (an
  `opacity` of 0, what an artboard cuts off at its box). A Listener hears a press on
  what is opaque in its own `target`, and one without a `target` hears regardless.
- What an artboard cuts off at its box (it clips unless it says `"clip": false`) is
  not there to be touched: outside the box a Listener's `target` is not hit, nor is
  anything in an artboard nested there, and a Layout is not scrolled.
- A Listener with `"event": "gamepad"` reacts to a gamepad the host reports (Rive's), while
  the focus is on its `target` (which has a Focus) or inside it, heard from the focus outwards
  (each such Listener on the way hears it: none takes it). Its GamepadInput children say what:
  `"gamepad": "button"` with a `slot` (the standard gamepad's: 0 south, 1 east, 2 west, 3 north,
  4 and 5 the shoulders, 6 and 7 the triggers, 8 back (select), 9 start, 10 and 11 the sticks
  pressed, 12 to 15 the pad's up, down, left and right, 16 home) and its `phase` (`down`, a value of half
  or more; `up`; `both`); `"gamepad": "axis"` (0 and 1 the left stick across and down, 2 and 3
  the right, 4 and 5 the triggers), each change; `connected` or `disconnected`. With `"raw":
  true` the slot is the device's own. With none, it hears every gamepad event:
  `{ "type": "Listener", "event": "gamepad", "target": "menu", "input": "go", "action": "fire",
  "children": [ { "type": "GamepadInput", "gamepad": "button", "slot": 0 } ] }`. With a
  `padValue` its `set` or `add` takes a value of the gamepad it heard in place of its `value`:
  `pressed` (its button `padIndex`, 1 or 0), `button` (that button's value), `axis` (its axis
  `padIndex`) or `changed` (the value that changed), the device's own numbers, as Rive's: a stick
  driving a Property. Each Action of the Listener can read one of its own (or keep its `value`);
  into a bool, a value of half or more is 1.
- A Listener with `"event": "keyDown"` (or `keyUp`) reacts to a key the host reports:
  `{ "type": "Listener", "event": "keyDown", "key": "Enter", "input": "submit", "action": "fire" }`.
  `key` is the key's name as the web's `KeyboardEvent.key` gives it (`"Enter"`,
  `"Escape"`, `"ArrowLeft"`, `" "` for space, or the character typed); leave it out to
  react to any key. Nested artboards hear keys too.
- **Focus**, as Rive's FocusData: a `Focus` inside an object lets it have the keyboard's
  focus. Tab goes from one to the next in the document's order (the host calls
  `focus_next`; the web player does it for Tab and Shift-Tab), passing by one whose
  Focus says `"traverse": false`; past the last, the focus leaves the scene and the
  host moves its own on. A Focus with others inside it is a scope for them: its `edge`
  says what Tab does past the last of them (`parent`, on to what follows; `loop`, back to
  the first; `stop`, stays), and with `"canFocus": false` it is only that. A key
  Listener with a `target` (which has a Focus) hears keys only while the focus is on
  it or inside it, and a key goes from the focus outwards, as Rive's: the first object
  with a Listener that hears it takes it (each of its Listeners hears it; nothing around
  it does, the artboard's own of no target last). With `"capture": true` a key Listener is
  heard first, outermost first; naming its key, it takes it (one of any key only watches).
  A pointer Listener with `"capture": true` is heard before the rest, nested artboards
  inside its target too; with `"stopPropagation": true` (on `down`) a press it hears is its
  own till it is let go: nothing inside its target, nor in a nested artboard there, hears the
  pointer till then (a field's own `down` and `up`, say, when its slot drags it).
  `focus` and `blur` Listeners hear the focus come onto their `target`
  and leave it; a Listener's `focus` moves it when it fires (`target`, its own target;
  `next`, `previous`, `clear`), which is how a press gives an object focus:
  `{ "type": "Listener", "event": "down", "target": "field", "focus": "target" }`; and `left`,
  `right`, `up`, `down` move it to the nearest object that way on the screen (one whose box
  lies past the focus's on that side: the least gap to it, and how far across, counted
  twice, as Rive's arrow navigation; inside a scope whose `edge` is `loop` or `stop`, among
  what is in it; by where the last `advance` put things), so a key Listener maps the
  arrows: `{ "type": "Listener", "event": "keyDown", "key": "ArrowRight", "focus": "right" }`
  (the host's `focus_toward(dx, dy)` does the same) (a `focus` or
  `blur` Listener does not move it: Rive's does, a frame later). `focus_next` is true while
  the focus is in the scene after it (a `stop` keeps it), false where it left. An object
  that is no longer shown (a `solo` turned away) loses the focus, and its scopes hear `blur`. The
  focus goes into nested artboards, as Rive's: Tab goes on into each copy (from its first, or with
  Shift-Tab its last) and out after it; a press or a key there that gives something the focus
  puts it there (off any other copy); and there its key, `focus` and `blur` Listeners hear it, and
  a Listener with a `target` around the NestedArtboard hears its keys after it (those it does not take; its capture Listeners first). (The arrows keep to the
  copy the focus is in; `focused` names what has it there, by the copy's own names; `focus`
  names only the artboard's own.) A Transition can wait on the focus: a
  Condition with `"focused": "field"` (in place of an `input`) holds while the focus is on
  `field` or inside it, and with `"op": "ne"` while it is not (a focus ring as a state); in
  a nested artboard, the focus in that copy.
- `emit` on a Transition or Listener reports a named **Event** to the host.

## Data binding

The **view model** is the contract between a scene and the app that hosts it.

```json
{ "type": "ViewModel", "name": "vm", "children": [
  { "type": "Property", "name": "hover",  "valueType": "bool",    "value": false },
  { "type": "Property", "name": "clicks", "valueType": "number",  "value": 0 },
  { "type": "Property", "name": "accent", "valueType": "color",   "value": "#4f7cff" },
  { "type": "Property", "name": "title",  "valueType": "string",  "value": "Zuri" },
  { "type": "Property", "name": "pulse",  "valueType": "trigger" } ] }
```

- The host reads and writes properties by name (`setColor('accent', ...)`).
- Conditions test them; listeners change them.
- A **Bind** copies a property into a scene property every frame:
  `{ "type": "Bind", "source": "accent", "property": "color" }` as a child of the object to
  drive, which has to have that property (the compiler refuses one it does not have, or
  one that names another object and holds no value).
  `"whenChanged": true` writes only when what it writes changes (at first, and after a play
  or a seek), and before the keys, so what an animation keys wins and stays, as Rive's binds do. A color's alpha is scaled by `mul` where the Bind writes only to the object
  (`"mul": 0.5` draws it half as opaque). Numbers can be scaled: `"mul": 3.6, "add": 0`, kept in a range after
  that (`"mul": 2, "add": 10, "min": 20, "max": 100` turns 0..60 into 10..130 and holds
  it within 20..100), and made whole last of all: `"round"` is `nearest` (a half goes
  away from 0), `down` or `up`. `"mul": -1, "add": 1` turns a Bool round. A Bind that
  writes to its source shapes the number in the same way; one that goes both ways hands
  the value on as it is.
- A number bound to a text is written with `decimals` digits, inside `format` if there
  is one: `{ "type": "Bind", "source": "score", "property": "text", "format": "Score: {}" }`.
  Before it goes into the `format` the text can be finished: `"trimZeros": true` drops
  the zeros that end its decimals (2.50 is `2.5`, 3.00 is `3`); `"commas": true` sets
  off the thousands (`1,234,567`); `"pad": 3` fills it to three characters, with zeros
  in front (`007`, and `-07`: after the sign) unless `padWith` says what with;
  `"padEnd": true` fills after it, with spaces unless told. A clock:
  `{ "type": "Bind", "source": "minutes", "property": "text", "pad": 2, "format": "{}:00" }`.
  A string bound to a text can be padded too (with spaces unless told), and
  `"trim": true` takes the blanks off its two ends. All of this is on the value's way
  to the text: a Bind that writes to its source, or goes both ways, hands the text on
  as it is. On a Bind that writes no text the compiler refuses these.
- `"smooth": 0.3` on a Bind of a number or a color has the object go to a new value of
  the Property in that many seconds, evenly, in place of jumping there: a bar that
  grows to its new length, a tint that turns. Changed on the way, it goes on from where
  it is. (To the object only, and a number or a color only: elsewhere the compiler
  refuses it.)
- `direction` turns a Bind around. `toSource` copies the scene property into the
  Property, which is how the host (or a Condition) reads an animated value. A number
  it writes is shaped as one written the other way is: times `mul`, plus `add`, kept
  within `min` and `max`, made whole by `round` (a thumb's `x` from 0 to 200 becomes a
  value from 0 to 100 with `"mul": 0.5, "min": 0, "max": 100`: see
  [`examples/slider.json`](../../examples/slider.json); there the value is the thumb's
  to say and the host's to read: what a host sets is written over at the next frame). `twoWay`
  copies whichever side changed since the last frame; if both did, the Property wins
  (a number goes as it is both ways: what one way did, the other would have to undo).
  Animation runs before binds, so a value an animation keys comes back on the next frame.
  A Bind that writes back needs a Property that can hold the value: a number or bool
  for a number, a color for a color, a string for a text (not an enum or a trigger).
- An **enum** Property holds one of its Options:
  `{ "type": "Property", "name": "mode", "valueType": "enum", "value": 0, "children": [
  { "type": "Option", "name": "idle" }, { "type": "Option", "name": "busy" } ] }`. It is a
  number (the Option's position, from 0) wherever numbers are used: Conditions, Actions,
  binds to numbers. Bound to a text it is the Option's name, and the host can set and
  read it by name. Its `value` may be a position or a name (`"value": "busy"`), and it
  never leaves its Options: a host's out-of-range value is refused, an Action's is
  clamped. Passed `into` a nested artboard, both enums must list the same Options.
- A Listener with `"event": "change"` and `"with": <a Property>` runs when that Property
  gets a new value (or, for a trigger, fires): it can change other Properties with
  Actions and `emit` an Event. That is how a scene tells the host that its data changed.
  It runs once a frame, before the layers; a trigger it fires is heard on the next frame.
- A Bind's value can go through a **script**, a converter written in Luau (a build of
  Zuri with scripting: the `zuri` command, the desktop editor's build, the engine
  plugins' desktop libraries and every web build but the lite (in the page's sandbox,
  since 2026-12-09: see the web package's Scripts); the lite build refuses a file with a
  script;
  [the design](../dev/scripting.md)):
  ```json
  { "type": "ScriptAsset", "name": "lives", "code": "return function(context) return { convert = function(self, n) return tostring(n) .. ' lives' end } end" },
  ...
  { "type": "Bind", "source": "lives", "property": "text", "script": "lives" }
  ```
  The script's top level gives back a function that makes its `self` (once for each Bind
  that uses it); `init(self, context)`, where there is one, is called then, and turns the
  script off for that Bind if it gives back false. `convert(self, value)` is called with
  the Property's value when it changes (a number; a bool; a string; an enum's Option by
  name; a color as a number, `0xAARRGGBB`), and what it gives back goes on as the Bind's
  value (a number to a number or a color, which wraps round; a string to a text; a bool
  as 1 or 0 to a number), through the Bind's own `mul`, `decimals`, `format` and the
  rest; what the property cannot hold is said, and the value goes on unconverted. A
  Bind that writes back (`direction`) calls the script's `reverseConvert(self, value)`
  with what the object holds (a number, a color as a number, a string) when that
  changes, and what it gives back goes into the Property, which then need not be of
  the object's kind (a number, shaped by the Bind's `mul`, `add`, limits and `round`,
  or a bool as 1 or 0, to a number or a bool; a number to a color; a string to a
  string; an Option's name or position to an enum); where it gives back nothing the
  Property can hold (a number that is not finite is none), the Property stays as it
  is (said, where something came back). Both ways, what the Property wrote out is not
  turned back into it. Each Bind's script has globals of its own. A Bind with a script writes to a property of its object: not `into` a
  nested artboard, or to a list's `count`, yet.
  A script's **inputs** are `ScriptInput` children of its Bind, each a field of its
  `self` by `name`, set before `init`: a value of its own (`"value": 2`, a string, a
  `"#color"` as a number `0xAARRGGBB`; a string that begins with `#` is a `textValue`),
  or a view-model Property's (`"source": "k"`), which is set again when it changes:
  then the script's `update(self)` is called, where it has one, and the Bind's value is
  converted afresh. An input is one or the other, not both; not a trigger's (yet); and
  not named as a method the runtime calls (`init`, `convert`, `reverseConvert`, `update`).
  `{ "type": "Bind", "source": "n", "property": "x", "script": "scale",
  "children": [ { "type": "ScriptInput", "name": "k", "source": "k" } ] }`. The code is compiled when the file is
  loaded: a file whose script does not compile is refused, with Luau's message. Each
  call may run for 200 ms and an instance's scripts may
  hold 16 MB (and as much more for each artboard nested in it that runs some); a script that fails, runs past either, or gives back nothing passes the
  value on unchanged, and the instance keeps what went wrong (its nested artboards' too)
  for the host to read, with what its scripts `print` (`zuri render` shows both).
  Scripts run in Luau's sandbox, with its table, string, utf8, bit32, math and buffer
  libraries: no files, no system, no network, no coroutines; `collectgarbage` answers
  `"count"` only. A script that runs past its time limit is turned off. A host can set
  the limits (a call's time, a frame's time for an instance's scripts and those nested in it, the memory of all
  a file's): [time and memory budgets](../dev/scripting.md#time-and-memory-budgets).
  A host decides which scripts run (none, those from source, or only those signed with
  `zuri sign` by a key it trusts): [a host's policy](../dev/scripting.md#a-hosts-policy).

## Assets

```json
{ "type": "FontAsset",  "name": "Outfit", "bytes": "@assets/Outfit.ttf" },
{ "type": "MeshAsset",  "name": "rings",  "bytes": "@assets/rings.glb" },
{ "type": "ImageAsset", "name": "logo",   "bytes": "@assets/logo.png", "width": 256, "height": 256 },
{ "type": "ShaderAsset","name": "plasma", "wgsl": "fn shade(uv: vec2f) -> vec4f { ... }" },
{ "type": "AudioAsset", "name": "click",  "bytes": "@assets/click.wav" },
{ "type": "ScriptAsset","name": "lives",  "code": "return function(context) return { ... } end" }
```

**Sound.** An Event with an `asset` plays that AudioAsset each time it is reported:
`{ "type": "Event", "name": "tapped", "asset": "click", "volume": 0.8 }` (`volume` is
0..1, 1 by default). `"pitch": 2` plays it twice as fast, an octave up (0.25 to 4);
`"loop": "loop"` plays it over and over; an Event with `"stops": true` and the same `asset`
stops it wherever it plays (each time it was started), instead of starting it (every host does all three since 2026-12-08, and stops what plays over and over when it is
muted, the web player when it is paused too, and plays it again when it is unmuted (or plays
again); gone, it is gone; Unreal's pitch goes as far as the project's audio settings let it, 0.4 to 2 by default). The runtime makes no sound itself: it tells the host which sound and
how loud, and the host decodes and plays it. The web player does (any format the browser
decodes: WAV, MP3, OGG, AAC; a browser plays nothing until the person has touched the
page or pressed a key). In Unity the player plays it through an `AudioSource`: an
uncompressed WAV or FLAC, or an MP3 or Ogg
Vorbis that Unity decodes in the background as the player starts (not on WebGL). In Unreal, importing the file makes a Sound Wave of each
sound and the instance plays it in a game world (WAV, MP3 and Ogg Vorbis are tested, in
the macOS editor; the importer's converter takes others too). Each host can be muted. WAV, MP3 and Ogg Vorbis are
the formats all three play (Unity on WebGL WAV only; the web player as far as the browser
decodes them, which for Ogg Vorbis an older Safari does not).
An AudioAsset is embedded whole, so keep sounds short. See
[`examples/sound.json`](../../examples/sound.json).

**An address to open.** An Event with a `url` asks the host to open it each time it is
reported: `{ "type": "Event", "name": "more", "url": "https://example.org/more", "urlTarget": "blank" }`
(`urlTarget`, for a browser: `blank`, a new tab, which it is unless said; `self`;
`parent`; `top`). The runtime opens nothing: it tells the host, and a host opens the
address only where it was told it may (the web player's `openUrls`, Unity's
`ZuriPlayer.OpenUrls`, Unreal's `bOpenUrls`: all off unless set), and then only an
`http` or `https` address. A file does not send anyone anywhere by itself; a host
that was told it may trusts the file to: an Event is reported whenever the scene says
so (a Cue on a loop too), with or without a click. An address is made of letters,
digits and the marks of an address (`-._~:/?#[]@!$&()*+,;=%`): one with a space or a
quote in it is not reported as one (write a space as `%20`). See
[`examples/link.json`](../../examples/link.json): its left button asks for a page,
its right one for a `mailto:`, which a host reports and does not open.

A font is embedded whole unless its FontAsset has `glyphs`. With it, the build keeps only
the glyphs for the characters the document's own texts use, plus the characters listed:
`{ "type": "FontAsset", "name": "Outfit", "bytes": "@assets/Outfit.ttf", "glyphs": "0123456789" }`
(`"glyphs": ""` keeps only the document's). `examples/text.json` goes from 111 KB to 30 KB
this way. Text the host sets at run time can only show characters that were kept, so
list what it may need. Variable fonts stay variable. Fonts with CFF outlines (most
`.otf`) are embedded whole for now, and so is a font whose text a shaper would change (a
combining mark; Arabic, Hebrew, an Indic script and the like): what is drawn of it is more than
its characters' own glyphs. The subsetting is done by
`zuri build` and the editor's export; compiling in the browser (`Runtime.compile`)
embeds the whole font. The built file no longer says `glyphs`: a `.zur` that is dumped
and rebuilt keeps the font it has.

`zuri build` leaves out an asset that nothing refers to (an image no Image shows, a font
no text is set in, a sound no Event plays): it would only weigh on the file.

`"@path"` embeds a file at build time, relative to the JSON file. A 3D file (`.obj`,
`.gltf`, `.glb`, `.fbx`) referenced this way is converted to Zuri's mesh format by the
build. Without `@`, `bytes` is base64. Assets live at the top level and are shared by
all artboards.

## Constraints

A **Constraint** child makes its parent follow another object, after animation has run:

```json
{ "type": "Node", "name": "eye", "children": [
  { "type": "Constraint", "constrain": "distance", "target": "socket", "distance": 6 },
  { "type": "Shape", "children": [ ... ] } ] }
```

- `constrain`: `translation`, `rotation`, `scale` or `transform` (all three) copy that
  part of the target's place in the artboard; `distance` keeps the object within
  `distance` of the target (`"limit": "closer"`, the default), outside it (`further`) or
  exactly on it (`exact`); `followPath` puts it at `position` (0..1) along the outline
  of a target Shape, facing along the path unless `"orient": false`.
- A `translation` or `scale` Constraint takes both axes, or one with `"axis": "x"` /
  `"y"`: a shadow that follows an object's x and stays on the ground. `min` and `max`
  limit what a `translation`, `rotation` or `scale` Constraint takes from its target: a
  position in artboard units, a rotation in degrees, or a size (a mirrored target stays
  mirrored). With two Constraints, one per axis, each axis gets limits of its own. A
  rotation is copied as the number the target's own `rotation` makes it (350 is 350,
  not -10, and two turns are 720), so limits and a `factor` see it turn steadily; a
  target whose parent spins, or is mirrored, still reads between -180 and 180 and
  makes a limited or slowed follower jump when it passes 180.
  The other kinds of Constraint do not read `axis`, `min` or `max`.
- `factor` multiplies what a `translation`, `rotation` or `scale` Constraint copies:
  `"factor": 0.5` follows at half the rate (a far layer in a parallax), `-1` goes the
  other way (a gear turning against its neighbour). With `"offset": true` the object's
  own `x` / `y` (or `rotation`) is added to what is copied, and its own scale
  multiplied in (a flipped object stays flipped), so it sits that far from the target
  instead of on it. The limits apply to what comes out:
  `{ "type": "Constraint", "constrain": "translation", "target": "leader", "factor": 2, "max": 100 }`
  goes twice as far as `leader` and stops at 100. A `transform` Constraint copies
  everything as it is and reads neither.
- A copy (`translation`, `rotation`, `scale`, `transform`) is on the artboard unless it
  says otherwise: the object ends up where its target is, whatever their parents do.
  `"sourceSpace": "local"` reads the target's own place, turn and size within its
  parent instead; `"destSpace": "local"` puts what is copied within the object's parent,
  as if it were written into its own `x`, `y`, `rotation` and scale (two dials in
  differently turned housings then turn alike, and an `offset` runs along the parent's
  axes); `"minMaxSpace": "local"` measures `min` and `max` within the object's parent
  (a thumb kept between the ends of a track that is itself turned or scaled). Each is
  `world` by default, and they can be mixed: where the limits are measured somewhere
  else than the copy is put, the value is taken there, kept in, and brought back, and
  with one `axis` copied the limits are on that axis of the space they are measured
  in. "Within its parent" is where an object's own `x` and `y` count from: a Bone in a
  Bone still starts at its parent's far end, and a Layout's child at its place there.
  The other kinds of Constraint are always on the artboard.
- A `transform` Constraint puts the object at its target's own position; with `originX`
  / `originY` (0 to 1) at that point of the target's box instead: `"originX": 0,
  "originY": 0` is its top left corner, `1` and `1` its bottom right, and one given
  alone leaves the other at the middle. Which of the two it is, the document says: an
  origin that it gives can be keyed or bound, and one that it does not give is not
  brought in by a key. A `followPath` Constraint with `"offset": true`
  keeps the object as far from its place on the path as its own `x` / `y` say.
- `strength` (0..1) blends the constraint in. It and `position` can be animated or bound,
  like any number: key `position` from 0 to 1 to send something along a path.
- A **Bone** is a joint of a skeleton. It carries what is inside it, as a Node does, and a
  Bone inside a Bone starts at its parent's far end (`length` along its x axis), so a
  chain is written as bones inside bones. Hang Shapes or Images on bones for a cut-out
  character.
- `"constrain": "ik"` on a Bone turns that bone and its parents (`bones` of them in all,
  2 by default) so that its far end reaches the `target`: put it on the forearm, point it
  at a hand target, and the elbow bends. Out of reach, the chain points straight at the
  target. The elbow bends to the side it bends to in the animated pose (to the other
  with `"invert": true`), and the answer is
  exact, so the same pose and target always give the same picture. A Bone can be faded
  (`opacity`), reordered (`order`), clipped and listened to like a Node.
  See [`examples/arm.json`](../../examples/arm.json).
- A **Skin** inside a Path binds the path to a Bone, so that the outline bends when the
  bone moves: `{ "type": "Skin", "target": "forearm", "weights": "1 1 0.5 0 0 0.5" }`.
  Write one Skin per bone. `weights` has one number from 0 to 1 per point of the path, in
  the order of the path data: a line has one point, a curve three (its two handles, then
  its end). Write a skinned path with `M`, `L`, `C` and `Z`, where every pair of numbers
  is a point; the other commands are turned into those (`S`, `Q` and `T` into one curve
  each, an arc `A` into one curve per quarter turn), so their points are not the ones you
  wrote. A point held by several bones goes where each would take it, in proportion to
  their weights; a point no bone holds stays put, and so does a point that a keyed `d`
  adds beyond the weights. Without `weights` the bone holds every point alike. With
  `"weights": "auto"` on each of a Path's Skins the numbers are worked out when the file
  is built (`zuri build`, the editor's preview and export): a point is held by each bone
  the more the nearer the bone is to it, as one over the square of the way to the
  bone's line, so a point beside one bone is nearly all that bone's and a point at a
  joint is shared. A Path's Skins are then all `auto` (the numbers are shares of a
  point, so one written by hand beside them is refused). The built file has the numbers
  (`zuri dump` shows them), and they are a place to start from: copy those of all the
  Path's Skins into the source to adjust any. The path fits its bones in the pose the document's own values describe
  (`x`, `y`, `rotation`, `length`, before Constraints, animation and Binds), so draw it
  over the bones as they are written; or a Skin says how it was bound with `bind`, six
  numbers `a b c d tx ty` of the matrix that takes a point of the path, in its own
  space as it was then, into the bone's as it was then (what an importer writes, from
  a file that keeps a bind pose of its own). See [`examples/tail.json`](../../examples/tail.json).
- Several constraints on one object apply in order. An object is constrained after what
  it follows, wherever the two are in the document: a constraint reads its target where
  the target's own constraints, and those of the groups it is in, have brought it (a
  bone that an `ik` constraint turns, what such a bone carries, and an outline that
  bones bend, once those chains are solved). Two `ik` chains that turn the same bone go
  in the order of the document: the later one has the last word, and what stands on
  such a bone or aims at it waits for both. Two objects that
  follow each other, or one that follows what is inside it, make a ring, which has no
  right order: it is cut at the one that is reached first (the first of them in the
  document, unless something before them follows another of them), and what follows
  that one reads it as it is before its own constraints.

## Components (nested artboards)

A `NestedArtboard` is a live instance of another artboard. It runs its own state machine,
takes pointer input, and its events reach the host.

```json
{ "type": "NestedArtboard", "artboard": "Meter", "x": 20, "y": 20, "play": "logic", "children": [
  { "type": "Bind", "source": "cpu", "into": "level" },
  { "type": "Bind", "source": "ping", "into": "bump" } ] }
```

- `play` names the StateMachine or Animation of the nested artboard to run. Without it
  the first state machine plays, or failing that the first animation (that no Joystick scrubs).
  `"play": ""` plays nothing: the nested artboard stands as its artboard has it. (Before
  2026-12-01 `""` was the same as no `play`, the first. This is the NestedArtboard's
  property alone: what a host's own `play` on an instance does is in that host's docs.)
- `speed` is how fast time goes in the nested artboard (default 1): for what it plays and
  for all else in it. At 0 it holds where it is (an animation at the frame it is at, its
  first until it has played); below 0 is 0. Key it to start, stop or speed up what a
  nested artboard plays: `{ "type": "Track", "target": "wheel", "property": "speed", ... }`.
- A **Play** child plays one more Animation of the nested artboard, laid over what `play`
  plays (and the Plays before it), from its start on a clock of its own (since 2026-12-11):
  `{ "type": "Play", "name": "blink", "play": "blink", "speed": 1 }`. Its `speed`, which can
  be keyed by its name, is times the NestedArtboard's: 0 holds it, and below 0 it goes back
  from where it is (a one-shot stays at its end, or at its start going back; one whose
  Animation's own speed is below 0 starts at its end). Its Cues report their Events.
- A **Bind** with `into` writes a view-model Property of this artboard into the nested
  artboard's Property of that name, every frame. The two must have the same `valueType`.
  A trigger fired here fires there in the same frame. With `"direction": "twoWay"` it also
  takes back what the nested artboard writes there itself (a Listener's or Transition's
  Action, a Cue, a key, a Bind back to the Property): that comes up before the next frame's
  state machine here looks, and a trigger fired there fires here; `"toSource"` only takes
  back. So a host and what it nests share a Property, as a Rive nested artboard shares its
  host's view model.
- A **Start** gives a nested artboard's Property a value it starts with, once, when the
  nested artboard is made: `{ "type": "Start", "into": "level", "value": 0.5 }`. After
  that the value is the nested artboard's own: its listeners and state machine change
  it, and nothing writes it back (a Bind `into` writes every frame instead). `value` is
  a number, a bool, an enum's Option (by position or name), a #color or a string, as
  the Property is; a trigger has none. In a list, it starts every copy as it is made,
  or with `"copy": 2` the second only (1 is the first), which a copy starts with in
  place of one for every copy. A string that begins with `#` is a `textValue` (a
  `value` that does is a color). The file is refused where the Property is not
  there, the value is not of its kind (a bool's is true or false, 1 or 0), or two
  Starts give one Property to the same copy.
- The host sets the outer artboard's properties and the data flows down. It can also
  reach a nested artboard's own view model, by the NestedArtboard's `name` and a `/`:
  with the example's Meter nested as `cpuMeter`, `cpuMeter/level` is that Meter's
  `level` to every call that takes a property name (set, get, fire), and
  `card/badge/count` goes two levels down. The host can list what is there (see each
  wrapper's docs). A Property that a Bind writes `into` is
  written again every frame, so a host that sets it by path is refused: set those
  through the outer artboard. Because of the
  `/`, a Property's or a NestedArtboard's name cannot have one in it, and two
  NestedArtboards of one artboard cannot share a name.

### Lists

A NestedArtboard with a `count` is a list: that many copies of the artboard, one after
the other along its `flow` (`row`, the default, or `column`) with its `gap` between them.

```json
{ "type": "NestedArtboard", "name": "rows", "artboard": "Row", "flow": "column", "gap": 8, "children": [
  { "type": "Bind", "source": "items", "property": "count" } ] }
```

- `count` is a number like any other: write it, key it, or bind it to a number Property
  as above, and the host sets how long the list is. A part of one is none (2.9 is two
  copies), and less than none is none.
- An instance holds 4096 nested instances in all, at every level together. A list
  stops growing there and grows again when another gives up room; the lists take what
  there is in the order they are written, and a copy made as the room runs out may
  lack what is nested in it. When a file is instantiated, a list that does not fit is
  an error.
- A Bind of `count` from a Property is what counts, whatever `count` is written beside
  it. (One that writes back, `toSource` or `twoWay`, is followed at an advance like
  any other.)
- Each copy is a live instance with a view model of its own. The host reaches it by the
  copy's position, from 0: `rows/2/title` is `title` in the third Row, and `rows/title`
  is the first one's. That is where the items' data goes; a Bind with `into` writes the
  same value into every copy.
- An event that a copy reports comes up to the host with where it came from: the copy's
  path, `rows/2` for the third (always with the number; `card/0` for a single nested
  artboard called `card`, and further down `rows/2/badge/0`). It is a path the host can
  write to, so a row that was pressed is answered in that row. A NestedArtboard
  without a `name` (or with an empty one) has no path: what it reports counts as its
  parent's own.
- A copy can know which one it is: `{ "type": "Bind", "into": "number", "index": true }`
  in the NestedArtboard writes each copy's position (from 0) into its number Property
  `number`, in place of a `source`. What the row binds to that Property (a label with
  `"add": 1`, a colour picked by a state machine, a delay) then differs from row to
  row with no host involved. Like anything bound `into` a copy it is written every
  frame, so a host that sets it by path (`rows/1/number`) is refused: what it set
  would not last. A `change` Listener in the row hears it at the first frame where it differs
  from the Property's own value in the document: give that a value no row has (`-1`)
  for every row to hear its position.
- One Bind writes a value into a Property of a copy: two Binds `into` the same one are
  refused (two triggers into one trigger are not: either fires it). And `mul`, `add`,
  `min`, `max`, `round`, `direction`, `format` and `decimals` shape what a Bind gives a
  `property`; set on a Bind without one they are refused (shape the value in the copy,
  where it is bound to something).
- When the list gets longer the copies that are there keep what they hold and the new
  ones start as the document has them; when it gets shorter the last ones go.
- A new instance has the list at the length the document gives it, also through a Bind
  (`items` is 3 in the example, so `rows/2/title` is there at once), and a list whose
  `count` is bound follows the Property as soon as the host sets it: after setting
  `items` to 6 it can write `rows/5/title` straight away. That holds further down too,
  where the Property is bound `into` a component whose list is as long as it says. A
  `count` that changes while the scene runs (a key, an Action, a Listener) is followed
  at that advance.
- The copies stand from the NestedArtboard's own place, each as wide (or as tall) as
  that copy's artboard is. Inside a `Layout` the whole list takes room as one child, so
  a Layout that scrolls around it is a scrolling list.
- `"wrapAfter": 3` makes a grid of them: three copies to a line along the `flow`, then
  the next line across it, `gap` away (rows of three; with a column `flow`, columns of
  three). Each line is as large across as its largest copy. `"maxWidth": 320` makes a
  grid that fills a width: a copy that would end past it starts the next line, and a
  line has one copy at the least (in a column `flow` it is `maxHeight`). Bind it to a
  number the host sets, and the grid follows the room there is. With both, a line ends
  at whichever comes first. (A list is told its room: it does not take it from the
  Layout it is in.)
- Because a number in a path is a position, a NestedArtboard's name cannot be one.

[`examples/rows.json`](../../examples/rows.json) is a scrolling list of rows that are
chosen with a click, each with its own number: `zuri render examples/rows.json --set
items=6 --set rows/1/title=Second --set rows/2/chosen=true -o rows.png`.

The full example of components is [`examples/components.json`](../../examples/components.json).

## Names and references
A referenced name must be unique among objects of its kind within the artboard (a State
and an Animation may share a name). Assets and artboards are visible from everywhere.

Two more rules, both checked by the compiler:
- What a host finds by name is unique whether or not anything refers to it: Artboards in
  the file, and Animations, StateMachines, view-model Properties (across all of its
  ViewModels) and Events in an artboard.
- A reference must reach the right kind of object: an Image's `asset` is an ImageAsset
  (Text: FontAsset, Model: MeshAsset, ShaderPaint: ShaderAsset), a Listener's `target` is
  something the pointer can hit (Node, Shape, Text, Image, Model), and a Clip's `source`
  has an outline or holds Shapes (Shape, Text, the box of an Image or Model, or a group).

## The binary format, briefly
`.zur` is: the bytes `ZURI`, a major and minor version, a table of contents listing every
property key used with its storage type, then a flat list of objects. A runtime skips
properties and objects it does not know, so newer files still load in older runtimes
(within a major version). Compiling is deterministic: the same source always gives the
same bytes. Details: [`crates/zuri-core/src/format.rs`](../../crates/zuri-core/src/format.rs).

## Limits today
See [feature parity](../parity.md) for what is not implemented yet (meshes, scrolling,
audio, scripting, and more).

A file is refused where it nests deeper than 256 levels, counted down through its nested
artboards too (each nested artboard's own depth adds to where it is, 8 levels of them,
as if each were made: one whose `count` is 0 counts too): drawing and laying out go
that deep, and the web players' stack (256 KB) is sized for it. A JSON source may nest as deep
as a file: one nested past 520 brackets (twice a file's levels, an object and its
`children` to a level, and a few for the document and for properties that hold lists) is
refused before it is read ("the source nests deeper than a file may"), and one a level or
two deeper than a file, within those, is refused as a file is. Compiling and decompiling a
source that deep takes 256 KB of stack in a release build (measured 2026-12-03, natively and
in the editor's wasm, which has that much); an unoptimized build takes about 2 MB, more than
Windows gives a program's main thread (1 MB).
