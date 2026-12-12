# Path booleans in the Lottie importer (plan, 2026-12-12)

The owner chose on 2026-12-11 (auto-memory `owner-decisions-2026-12-11`) to add a pure-Rust
path-boolean crate to zuri-import only, never zuri-core or the lite.

**Crate:** `i_overlay` 9.3 (MIT OR Apache-2.0, no default features; deps i_float, i_shape,
i_tree, i_key_sort). It works on polygons, so curves are flattened first: `zuri_core::geom::
parse_svg_path` + `flatten` (a tolerance in document units, e.g. 0.05), and the result is
written back as `M … L … Z` path data. Fill rules: Lottie's shapes are nonzero; even-odd
where a fill says so.

## Uses, one unit each

1. **Merge paths (`mm`)**, said today: "shape modifiers other than trims, rounded corners and
   repeaters (merges, offsets and the like)". After Effects modes:
   - 1 merge: all as one outline;
   - 2 add: union;
   - 3 subtract: the first minus the rest;
   - 4 intersect;
   - 5 exclude intersections: xor.

   The paths before it in its group (stage 1: the plain shapes `rc`/`el`/`sr`/`sh` in the same
   list; paths inside groups before it are said) become one Path, painted by the styles after
   it. Keyed shapes: the outline at each frame from the first key to the last, thinned as
   outlines are (`sampled_at`, the outline budget).
   lottie-web ignores merge paths, so here Zuri follows After Effects, Skottie and
   lottie-android rather than lottie-web. Say so in docs/user/importing.md.
2. **Masks whose order matters** (said since 2026-12-11; `ponytail:` note in `masks`): build
   the masks' outline in Lottie's order (add = union, subtract = difference, intersect,
   difference/xor) as one Clip path.
3. **What is outside a matte with masks** (in MATTES): outside the matte ∩ masks is one
   outline, from the same helper.

## Status

- [x] dependency + `boolean.rs` helper (flatten, op, write), with a unit test
- [x] 1b. merge paths of keyed shapes, frame by frame (2026-12-12: `outline_at`, `Merged`, a held `d` Track)
- [x] 1. merge paths, still shapes in the list (2026-12-12: `lottie.rs: merge`, Skottie's left fold;
  keyed shapes, groups before it, trims and roundings said)
- [x] 2. masks in order, still ones (2026-12-12: `lottie.rs: in_order`; keyed ones keep the old
  approximation, said)
- [ ] 3. outside a matte with masks: deferred (2026-12-12). Exact would need the matte layer's
  geometry evaluated through its layer and group transforms (and keys) into polygons, and no
  sample has one. Drawing the content twice (outside A, then inside A and outside B) would
  duplicate the names Tracks target. Take it up when a file wants it.
- [x] 4. offset paths (`op`), still closed shapes (2026-12-12: `lottie.rs: offset`, `outline_of`;
  which way by the points' order, the mitre limit as lottie-web's distance; open paths and
  keys said)
