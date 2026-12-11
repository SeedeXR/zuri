# A nested artboard that plays several things (plan, 2026-12-11)

The owner chose the engine route on 2026-12-11 (auto-memory `owner-decisions-2026-12-11`). It
costs lite bytes: raise LITE_LIMIT for it, and ask before the lite passes 100 KB.

**Why:** in studiorun, nest 13839 plays a state machine and also animation 62. Its host keys
animation 62's speed on its own (`LOADING`: 1 then 0; `jump`: -1 then 1) and its play
(`jump_delay`), while the machine goes on at its own speed. Zuri's NestedArtboard plays one thing,
at one `speed`.

## Design

- **Schema:** a new scene type `Play`, not drawn, inside a NestedArtboard.
  - `play`: the name of an Animation of the nested artboard.
  - `speed`: number, 1 by default, keyable.
  - Each Play's animation is laid over what the NestedArtboard's own `play` plays, in order,
    each frame, at its own clock (dt × the NestedArtboard's `speed` × its `speed` × the
    Animation's speed).
  - A Play of a StateMachine: not taken (an error). YAGNI until a file wants it.
- **file.rs `build_nests`:** each Play child goes to `Nest.also: Vec<(node, anim)>`. A name that
  is not an Animation of that artboard is an error.
- **instance.rs:** the nested Instance keeps `also: Vec<(anim, time, speed)>`, started at 0
  wherever its `play` starts. Before each copy's step, the host writes each Play's `speed` from
  its node. In `advance`, after the main player, each one moves on and is applied (`apply(a,
  frame, 1.0)`), and is active while not finished. Restarts reset the times.
- **riv.rs:** of a nest's said plays, the first stays `play`. Each further NestedSimpleAnimation
  becomes a Play, named, with speed `pace` (0 where it holds). The host's keys of its speed (199)
  and play (201) key that Play's `speed`, generalising `paced`. A further NestedStateMachine is
  said.
- **Checks:** a features.rs test (a Play moving something while the main animation moves another,
  its speed keyed by the host); an import test; studiorun's three notes gone; lite measured.

## Status

- [x] schema + file.rs (type 69, `Nest.also`)
- [x] instance.rs (`also`, `pace_plays`, `play_also`; a Play's Cues fire nothing: ponytail)
- [x] riv.rs (`Riv::also`, Plays named, `paced` by what has the speed)
- [x] docs (schema text, format.md, parity row, importing.md), tests, lite: 99,899 on macOS
  (from 99,226); the owner allowed past 100 KB, `LITE_LIMIT` 100,200
