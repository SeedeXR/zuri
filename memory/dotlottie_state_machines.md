# dotLottie state machines (and themes) into Zuri

Begun 2026-12-11, in the importers phase (the owner's order: mobile wrappers, then the importers).
Why first: the owner's sample (`sample_files/sample_animation.lottie`, made by
`@lottiefiles/creator@1.94.0`) is interactive ("Tap to flip") through `s/StateMachine1.json`,
and that is the most visible thing its import still lacks.

## The sample's state machine

- `initial: idle`; states `idle` (PlaybackState, `Main Scene`, segment `idle`, autoplay, loop)
  and `flip` (segment `Flip`, autoplay, no loop).
- `idle -> flip` on Event `clickEvent`; `flip -> idle` on Event `flipComplete`.
- Interactions: `Click` (no layer: the whole animation) fires `clickEvent`; `OnComplete` of
  `flip` fires `flipComplete`.
- Segments are the Lottie's markers (`markers: [{cm, tm, dr}]`), by `cm`.

## Mapping (stage 1)

- Each segment a state plays: an Animation of its own (the timeline's Tracks, their Keys
  shifted by the marker's `tm` less the root's `ip`), duration `dr`, its state's loop.
- Inputs: Properties (Event: trigger; Boolean: bool; Numeric: number; String: string).
- StateMachine, one Layer: an entry State to `initial`; a State per PlaybackState; a
  Transition per transition, a Condition per guard (Event: the trigger; others by
  `conditionType`).
- Interactions: Click / PointerDown / PointerUp / PointerEnter / PointerExit (no
  `layerName`: the whole artboard) as Listeners; OnComplete as a Cue at the end of the
  state's Animation firing the input (if a Cue at the very end fires: check first).
- Actions: Fire, SetBoolean / SetNumeric / SetString, Toggle, Increment / Decrement. The
  rest said.

## Stage 2: themes (planned 2026-12-11)

What the sample has: root `slots` (`{ "<id>": { "p": <property> } }`, 20 of them) and 54
properties marked `"sid": "<id>"` (Fill colors; gradients' `g.k`); themes `t/Vogue.json` and
`t/Funk.json` with `rules` of type Color and Gradient by slot id. lottie-web's SlotManager:
a property with a `sid` takes the slot's `p` over its own (`Object.assign(data, slot.p)`);
the sample's own values and its slots' differ only slightly (20 of 54, stop offsets).
The importer reads neither today.

Mapping:
- 2a (colors): each slot of a solid color a view-model color Property (its start the slot's
  value), and a Bind on each Fill / Stroke whose color names it; themes an enum Property
  `theme` (an Option for the slots as they are, then each theme by id); a theme an Animation
  keying the Properties it changes; a Layer in each StateMachine (or a StateMachine of its
  own where there is none) going to that theme's state when `theme` says it; `SetTheme` sets
  `theme`.
- 2b (gradients): a gradient slot's stops each a color (and position) Property, bound to
  its GradientStops.
- 2c: Scalar / Position / Vector / Text / Image rules; keyframed rules; `animations`
  scoping; expressions. Said until then.

## Open / later

- Themes (`t/*.json`: rules by slot `id`, Color / Gradient / ...): stage 2.
- A `layerName` on a pointer interaction (a Listener's target by the layer's name).
- Text animators (the sample has one at rest but for `fs`/`fb` 100, which lottie-web takes as
  +100 %: red; likely the Creator's absolute defaults; not imported, said).

## Status

- Stage 1: done 2026-12-11 (`crates/zuri-import/src/dotlottie.rs`; the sample's machine plays:
  `a_dot_lottie_state_machine_plays_its_states`).
- Stage 2a: done 2026-12-11 (themes of solid colors: `dotlottie.rs: themes`, `theme_layer`;
  `lottie.rs: color` binds a slotted color; `a_dot_lottie_theme_changes_the_colors_of_its_slots`).
- Stage 2b: done 2026-12-11 (gradient slots: each stop's color and place a Property; the
  sample's Vogue and Funk themes render in full, looked at).
- Stage 2c: numbers, places, sizes done 2026-12-11 (`lottie.rs: set` binds a slotted number;
  Scalar / Position / Vector rules). Left: Text and Image rules, keyframed rules, expressions.
