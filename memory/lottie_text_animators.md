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
- Hue / saturation / brightness (2026-12-12): after the fill color, in that order, each by
  RGB to HSV and back (`rgb_to_hsv`, `hsv_to_rgb`, as lottie-web's: black's saturation is lost
  on the way, so `fs` and `fb` 100 make black white, not red). In a file whose `meta.g` is
  LottieFiles' Creator, `fs` / `fb` are dropped: its defaults are 100 (as `s` and `o`), so it
  means 100 as none; the sample's title stays black (lottie-web would draw it white, unseen).
- Tracking `t` (2026-12-12): cumulative, from the second letter of each line where `j` is 0,
  from the first otherwise; centred / right lines moved back by half / all of their tracking,
  centred ones by each line's first letter's too (lottie-web's `animatorJustifyOffset`).
- Text on a path (2026-12-12, `Along`, `samples`, `walk`): lottie-web's walk over the mask path
  in 150 samples a piece (2 where straight), margin `f` (keyed), `r` reversed, `a` spread, `p`
  turned; animators' x and tracking go along it, y across it (turned with it); `l` is not read
  (nor is it by lottie-web). Only the first shape of a keyed path.
- Said: anchor, skew, 3D turns, stroke color / width; randomize; selectors other than range
  (expression selectors); grouping other than letters.

## Status

- Done 2026-12-11 (`lottie.rs: letters`, `share`, `animated`; the text test's typewriter, move,
  color, half a letter). Compared with lottie-web in pixels on 2026-12-12 (`target/scratch/ref/cmp.mjs`,
  its SVG drawn into a canvas, as its canvas draws no `chars` text): fill color, hue, saturation,
  brightness, tracking left / right / centred / on two lines / by a ramp: no pixel apart; on a
  path (line, arc, flat, reversed, spread, moved, centred, keyed margin): none on the line, 250
  to 360 on curves, the edges of turned letters (turned ones off a path: 600); grouping by words, lines or all
  (`m.g`) is taken as by letters, said.
