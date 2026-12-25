#!/usr/bin/env bash
# The gate, and the loop: run it after every change and before every commit.
#
# Deterministic: it uses no network and no LLM, so the same tree always gives the same
# verdict. Work is not done until this exits 0. Each step names what it proves.
#
#   bash scripts/verify.sh          # everything
#   bash scripts/verify.sh --fast   # Rust only (format, lint, tests): the inner loop
set -euo pipefail
cd "$(dirname "$0")/.."
FEATURES="zuri-core/json,zuri-core/text,zuri-ffi/json,zuri-ffi/scripting,zuri-ffi/flac"
# On a Mac whose display has gone to sleep the sound output stands still, and what waits
# for a sound to end waits for good (seen 2026-11-29: `afplay` of 60 ms did not return).
# Wake the display as a key would, and keep it awake for as long as this runs.
if command -v caffeinate >/dev/null; then
    caffeinate -u -t 1
    caffeinate -d -w $$ &
fi
step() { printf '\n\033[1m== %s\033[0m\n' "$*"; }

step "format: code is rustfmt-clean"
cargo fmt --all -- --check

step "lint: clippy with warnings as errors"
# (`--locked`: a Cargo.lock that is behind a Cargo.toml fails here, and is not mended in passing.)
cargo clippy --locked --workspace --all-targets --features "$FEATURES" -- -D warnings

step "rust tests: format, schema, geometry, raster, runtime goldens, C ABI, importers"
# Quiet when green; everything when red (a failure's reason is in the lines the summary drops).
if out=$(cargo test --workspace --features "$FEATURES" -q 2>&1); then
  grep -E "^test result" <<<"$out"
else
  echo "$out"
  exit 1
fi
# The player build (no features) is what ships in engines and the lite wasm; the workspace
# run above only ever sees the authoring build, because cargo unifies features.
cargo test -p zuri-core --lib -q 2>&1 | grep -E "^test result|FAILED|panicked|^error" ; [[ ${PIPESTATUS[0]} == 0 ]]
# A player with scripting and no authoring (no property names): it builds.
cargo check -q -p zuri-core --lib --features scripting
# Luau in the WebAssembly sandbox (`scripting-isolated`): the same script tests, run in it,
# and its own; lint-clean; and no native Luau in that build.
cargo clippy -q -p zuri-core --all-targets --features scripting-isolated,json,text -- -D warnings
if out=$(cargo test -p zuri-core --features scripting-isolated,json,text --lib --test features --test script_fuzz -q 2>&1); then
  grep -E "^test result" <<<"$out"
else
  echo "$out"
  exit 1
fi
# (The tree is read whole first: a `grep -q` that stops early would leave cargo a broken pipe.)
tree=$(cargo tree -q -p zuri-core --features scripting-isolated -e normal --prefix none)
if grep -q '^mlua' <<<"$tree"; then
  echo "error: the scripting-isolated build links native Luau (mlua)"; exit 1
fi
# And the editor's wasm build (authoring, without scripting): it keeps a scene's scripts.
cargo test -p zuri-core --lib --features json -q 2>&1 | grep -E "^test result|FAILED|panicked|^error" ; [[ ${PIPESTATUS[0]} == 0 ]]
# Shaped text (`shaping`, rustybuzz): lint-clean, and the text tests with its own goldens where they differ.
cargo clippy -q -p zuri-core --all-targets --features shaping,json -- -D warnings
cargo test -p zuri-core --features shaping,json --lib --test runtime --test features -q 2>&1 | grep -E "^test result|FAILED|panicked|^error" ; [[ ${PIPESTATUS[0]} == 0 ]]

if [[ "${1:-}" == "--fast" ]]; then
  printf '\n\033[32mOK (fast)\033[0m\n'
  exit 0
fi

step "examples: every scene in examples/ builds"
bash scripts/build-examples.sh

step "docs: the schema reference matches the code"
target/release/zuri schema --markdown | diff -u docs/reference/schema.md - \
  || { echo "docs/reference/schema.md is stale. Run: target/release/zuri schema --markdown > docs/reference/schema.md"; exit 1; }

step "web: wasm builds, TypeScript compiles, wasm output matches the native goldens"
pnpm install --frozen-lockfile --silent
pnpm --filter @seedexr/zuri build
pnpm --filter @seedexr/zuri test
pnpm --filter @seedexr/zuri-react build

step "docs site: every page builds, and every link in it leads somewhere"
node scripts/build-docs.mjs

step "engines: the scenes they ship and test with are what their sources compile to"
bash scripts/build-engine-scenes.sh --check

step "ship: --scrub writes over a built object's path in place, and not a source's"
# (MSVC's archives name Luau's objects by their whole path: see cargo-ship.sh.)
root="$(cygpath -w "$PWD" 2>/dev/null || echo "$PWD")"
mkdir -p target/scratch
built=target/scratch/scrub-built.bin source=target/scratch/scrub-source.bin
printf 'obj\0%s/target/release/build/x/out/a.o\0end' "$root" > "$built"
printf 'obj\0%s/target/release/build/x/out/a.o\0%s/crates/a.rs\0end' "$root" "$root" > "$source"
size=$(wc -c < "$built")
bash scripts/cargo-ship.sh --scrub "$built" "$source"
[[ $(wc -c < "$built") == "$size" ]] && bash scripts/cargo-ship.sh --check "$built" \
  || { echo "--scrub left $built unlike it was, or with a path"; exit 1; }
! bash scripts/cargo-ship.sh --check "$source" 2>/dev/null || { echo "--scrub wrote over a source's path"; exit 1; }

step "brand: the icons the engines ship are the logo"
cmp brand/zuri-logo-128.png integrations/unity/Editor/Icons/Zuri.png
cmp brand/zuri-logo-128.png integrations/unreal/Zuri/Resources/Icon128.png

step "browser: player, pointer input, WebGL2 shader paints, text, 3D, custom element, React bindings (headless Chrome)"
node packages/web/test/browser.mjs
node packages/react/test/browser.mjs

if [[ -f apps/editor/package.json ]]; then
  step "editor: typecheck, unit tests, production build, and the editor driven in headless Chrome"
  pnpm --filter ./apps/editor run --if-present test
  pnpm --filter ./apps/editor build
  node apps/editor/test/browser.mjs
fi

if [[ -x integrations/unity/Tests~/DotnetHarness/run.sh ]] && command -v dotnet >/dev/null; then
  step "unity: C# bindings drive the native library (plain dotnet)"
  cargo build -q -p zuri-ffi --release
  integrations/unity/Tests~/DotnetHarness/run.sh
fi

step "graph: refresh the code knowledge graph (graphify, AST only)"
if command -v graphify >/dev/null; then
  graphify update . >/dev/null 2>&1 && echo "graphify-out/ updated (query it with: graphify query \"...\")"
else
  echo "graphify not installed; skipping (pip install graphifyy)"
fi

printf '\n\033[32mOK\033[0m\n'
