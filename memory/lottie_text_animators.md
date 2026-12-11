# Lottie text animators (planned 2026-12-11)

After lottie-web 5.13.0 (`TextSelectorProperty.getMult`, `TextAnimatorProperty.getMeasures`,
`TextProperty.completeTextData`'s `anIndexes`), read from its npm package in the scratchpad.

## What lottie-web does

- A text layer's `t.a`: animators, each a range selector `s` and properties `a`.
- Selector: start `s`, end `e`, offset `o` (keyable), units `r` (1: percent of `totalChars`,
  2: index), based on `b` (1 characters, 2 characters but spaces, 3 words, 4 lines: a
  letter's index counts up as lottie-web's `anIndexes`, assigned before the count goes up),
  shape `sh` (1 square, 2 ramp up, 3 ramp down, 4 triangle, 5 round, 6 smooth; formulas in
  getMult), ease `xe` / `ne` (a bezier easer), smoothness `sm` (100: none), amount `a` (x0.01),
  randomize `rn` (said: random order).
- Per letter, per animator, `mult = getMult(index)`; then (non-path text): opacity times
  `1 + (o/100 - 1) * mult`; place plus `p * mult`; scale times `1 + (s/100 - 1) * mult`;
  turn plus `r * mult` (degrees); fill color mixed toward `fc` by `mult`. Scale and turn about
  the letter's middle on its baseline (`offf = an/2 - add` with grouping `m.g` 1).
- `fh` / `fs` / `fb` add to the fill's hue / saturation / brightness (x0.01): the sample's
  animator has `fs` and `fb` 100, which lottie-web would turn its black title red; likely the
  Creator's absolute defaults (made for dotLottie's player): those three stay said.

## Mapping

- A text with animators: each letter a Node (at its middle on the baseline) holding a Shape of
  its glyph's paths (moved back by the middle) in the text's fill and stroke; the Node's x, y,
  scaleX, scaleY, rotation, opacity and the Fill's color keyed where they change.
- Keyed selector or properties: sampled at each frame of the layer (`at`), the samples on a
  straight line between their neighbours dropped; through `self.track` (so retimed).
- Said: anchor, skew, 3D turns, stroke color / width, hue / saturation / brightness,
  tracking animators; randomize; selectors other than range (expression selectors); grouping
  other than letters; text on a path with animators.

## Status

- Done 2026-12-11 (`lottie.rs: letters`, `share`, `animated`; the text test's typewriter, move,
  color, half a letter). Not compared with lottie-web in pixels; grouping by words, lines or all
  (`m.g`) is taken as by letters, said.
