// Builds the four wasm variants and compiles the TypeScript wrapper into dist/.
//   zuri-lite.wasm    shapes, animation, state machines, data binding (no text)
//   zuri.wasm         + text                                  (the default player)
//   zuri-shaped.wasm  + text shaped as HarfBuzz shapes it, right to left too (complex scripts)
//   zuri-editor.wasm  + shaping, JSON source compile / decompile / schema (authoring tools: its
//                     preview draws text as the engines' libraries do)
import { execFileSync } from 'node:child_process';
import { copyFileSync, mkdirSync, readFileSync, rmSync } from 'node:fs';
import { brotliCompressSync } from 'node:zlib';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const pkg = join(dirname(fileURLToPath(import.meta.url)), '..');
const repo = join(pkg, '..', '..');
const dist = join(pkg, 'dist');
rmSync(dist, { recursive: true, force: true });
mkdirSync(dist, { recursive: true });

// (Raised from 91,000 on 2026-12-02 for Start, a value a nested artboard starts with:
// 91,523 then, a player feature. Raised from 92,000 the same day: Start's checks (two of
// one copy, a bool's value) and the refusal of a script in a player without scripting
// made it 91,902 here and 92,027 in CI, whose build is about 125 bytes larger. Raised
// from 93,000 on 2026-12-03 for the keyboard's focus, a player feature: 94,328 here. Raised
// from 95,000 the same day for the wheel's snap and a Transition's condition on the focus:
// 94,938 here, 95,019 in CI. Raised from 95,600 the same day for arrow keys that move the
// focus: about 750 bytes (a loop, where iterator chains were a third more), 95,674 here.
// Raised from 96,400 the same day for Rive's draw rules: 97,498 here, cut from 98,903.
// Raised from 97,900 the same day for a Layout's margins and absolute places by its
// parent's end or flow: 98,014 here, cut from 98,066. Lowered to 96,200 the same day: the
// player's HashMaps became sorted lists (`file::Ids`), 2.3 KB of hashing gone, as fast:
// 95,763 here; with a Track that keys a view-model Property (cut from 96,171) 96,028 in
// the gate, so 96,400, as CI's builds run about 125 bytes larger. Raised from 96,400 on
// 2026-12-04 for a Bind `into` a nested artboard that takes back what it writes (Rive's nested
// artboard shares its host's view model, which an imported menu needs to work): 96,591 in the
// gate, cut from 96,684 (a string compared by where it is, not cloned). Raised from 96,800
// on 2026-12-04 for Listeners that hear an Event reported (Rive's event listener: 100 of
// the samples' listeners; about 550 bytes in each of five forms measured, against 96,570
// before; savings found that day, 2026-12-04, came to 133 and 39 bytes and are in): 97,127
// here. Raised from 97,400 the same day for a Rectangle's corners each a radius of their own
// (hard-choice keys them apart): about 160 bytes, 97,311 here; a corner's fallback to the first
// moved into the JSON compiler to keep it out of the player, and a loop for the four corners
// measured larger. Raised from 97,600 on 2026-12-05 for keys of a color or a string Property
// (Rive's keyed custom colors and strings: futuristic keys 7) and a color's place in a fade's
// start pose, as Rive's AnimationReset keeps colors: 97,600 here, against 97,385 before, so
// over in CI's build. Forms measured: helpers that read and write a Property of any kind,
// 97,853; the pose filtered for stacked states, 97,752; the pose's color guarded by the
// state's kind, 97,600 (in); the color left out of the pose, 97,472, a fade of a color then
// chasing itself, unlike Rive's.) Raised from 97,800 on 2026-12-05 for a feather's offset in
// the artboard's space (`featherWorld`, Rive's world-space feathers: hard-choice's 4): 97,729
// here against 97,625 before (one Bool, and the view the player keeps), over in CI's build.
// Raised from 97,900 on 2026-12-05 for Rive's dashes, `dashRound` (the pattern from its offset
// round once, a dash across a closed path's start one: futuristic's dashed rings): 98,037 here
// against 97,629 before. Forms measured: Rive's way for every stroke, 97,821 (with a length of
// its own, 97,897), which changed SVG's and Lottie's dashes; so a flag, and the join. The
// owner's call that day: Milestone 1's gaps go on, each raising this with its reason, until the
// 100 KB budget is spent. Raised from 98,200 the same day for a Bind's `whenChanged` (Rive's
// bind writes when its Property changes, and what an animation keys stays until then:
// futuristic's 3): 98,211 here against 98,037, what it writes compared with what it last wrote
// (the two-way Bind's record); other forms, 98,247 and 98,312.
// Raised to 98,600 the same day: that Bind writes before the keys, as Rive's binds update
// before its layers apply, again after a play or a seek, and what an Action set after it is
// written at the next advance (an Action leaves the scene unsettled): 98,419 here against
// 98,257 (with the reset inlined in its three callers, 98,578; the same code with its lines
// moved measured 98,383 and 98,532: brotli moves by ±150 here with the line numbers).
// Raised to 98,700 the same day: each Shape of a group that clips is wound the same way round,
// so that two meeting edge to edge, wound opposite ways, leave no seam (character-selection's
// left card): 98,590 here against 98,419 (without keeping `clockwise` as it was, 98,470); and
// 98,432 once a `smooth` Bind set off from what the object holds (one `mixed` the fewer).
// Raised to 98,900 the same day for a gradient's `straight` (Rive mixes its stops as they are:
// hard-choice's soft-light shades, 1.72 % of the pixels off against Rive's canvas, now 0.53 %):
// 98,582 here against 98,432, and 98,731 once rustfmt had moved its lines (CI measures about
// 125 more); mixed to whole 8-bit values, 98,438, but that lost the fraction `fill` dithers
// with (banding); each channel worked out alone in f32, 98,684.
// Raised to 99,000 on 2026-12-06: a `straight` gradient of two stops alike is one flat color
// again (not speckled by the dither), its alpha between the two's whole values: 98,849 here.
// Lowered to 89,900 the same day: built with the pinned nightly (below), 89,606. Raised to 90,500
// for the focus through nested artboards (Tab into each copy and out, a press or a key there):
// 90,270 with what its review added; with a sort of the stops in place of inserting the nests
// where they go, 91,953. Raised to 90,900 for Rive's capture and bubbling of keys (a key goes
// from the focus outwards, the first object that hears it takes it; `capture` first): 90,591,
// 90,696 with what its review added. Raised to 91,300 for the pointer's capture phase and a
// capture press's `stopPropagation` (on 2026-12-07): 90,833, and 91,072 with its review's
// (outermost first, the hold ending however the press does, what is held skipped). Raised to
// 91,600 for an `ik` chain on top of the other Constraints of its bones (on 2026-12-07, Rive's
// order): 91,440 turning about the bone's start in three products, 91,364 turning the linear
// part alone in one. Raised to 92,400 for gamepad Listeners (on 2026-12-08, Rive's: what a
// Listener's GamepadInputs hear, read with the file): 92,041, 578 more, before the C ABI's
// entry points for them (the host's gamepads) are in; with room for CI's Windows build, which
// measured 159 more than here (91,622 for 91,463). Raised to 92,600 for a gamepad's values in
// a Listener's acts (`padValue`, each act's own): 92,205, 85 more. Raised to 93,900 for the C
// ABI's three gamepad calls (the host's gamepads, 2026-12-08): 93,529, 1,324 more, the gamepad
// Listeners' hearing and the gamepads' state now reached (left out of the lite till called).
// Raised to 94,100 for a gamepad change saying whether the scene hears that button or axis
// (down or up), so a host keeps it from its own navigation (2026-12-08): 93,700, 188 more.
// Raised to 94,500 for a Layout's `elastic` ends (Rive's ElasticScrollPhysics, 2026-12-08):
// 94,237, 537 more; with `f32::powf` 94,836, with `f64::powf` 95,192 (libm's pow), so the
// power is `geom::pow`'s two fitted polynomials (189 bytes of it). Raised to 94,700 for its
// reviews' fixes (an elastic Layout that fits leaves a press to one around it; the wheel past
// an end): 94,380, 143 more than 94,237; CI's Windows build measures about 160 more. Raised
// to 94,900 for a scroll bar's thumb (`scrollBar`, placed and sized in the layout pass): 94,512,
// and 94,621 with its reviews' fixes (its margin, its own place, a thumb longer than its room).
// Raised to 95,300 for `scrollIndex` (the children's lines found, read and set in the layout
// pass, 2026-12-08): 95,062 after its reviews (94,621 before it; brotli moves by about 150 with
// the code's layout alone). Raised to 95,700 for `loops` (a carousel: its ends gone, its children
// placed round, snapped round, 2026-12-08): 95,472; with `f32::rem_euclid` 95,939 (libm's fmodf),
// so a time round is taken off by `floor`, which wasm has. Raised to 96,000 for its reviews'
// fixes (an index set round, the padding, the line after the last): 95,686. Raised to 96,200 for
// the Layouts let go of as a list (each goes on, not one each way): 95,813. Raised to 96,400
// for the pointer by draw rules' order (`veil` walks what `painted` lists): 95,953. Raised to 96,800
// for a scroll bar's thumb dragged and its track pressed (2026-12-08): 96,458, about 500 more.
// Raised to 97,200 for IK chains that overlap in Rive's order (a bone's own chain's turn apart
// from those it passes on) and the thumb's reviews' fixes (the drag threshold, an `elastic` list
// held where it is): 96,867, 409 more than 96,458. Raised to 97,700 for Rive's Yoga's two
// passes in a line (one a share would take past its least or most, or below its padding, held
// there and the rest shared again; what is left `justify`'s, 2026-12-08): 97,322 after its reviews (97,341 before), 543 more than
// 96,779 (a list of the flexible children, once, came to more: 97,490).
// Raised to 97,900 for a Condition with a script (2026-12-08; in the lite, one that never holds,
// its fields and checks compiled out: 97,323) and Rive's order of asking (the wait and a plain
// Condition's test shared by the two passes over a step's transitions): 97,510.
// Raised to 98,700 for coverage by tiles (2026-12-09: rows' 16-pixel tiles no edge crosses are
// one value; a fill passes over the empty and copies an opaque color into the whole; renders
// at 2000 px about 40 % faster): 98,519, from 97,900.
// And to 99,100 for the platforms' brotli (2026-12-09, CI on Node 24): the same 297,412 bytes come
// to 98,612 on macOS (Node 26 here too), 98,698 on Windows, 98,746 on Linux; room above the
// largest for a comment's or a line's moving (about 150).
// Raised to 99,500 for 3D models' textures and skeletons (2026-12-10: the lite paints neither,
// and only steps over their bytes, a mesh's layouts 2 to 4; a triangle past the camera left out,
// in every build): 99,198 on macOS, from 98,779;
// about 134 more on Linux, as above.
// Raised to 99,700 for models drawn on the GPU (2026-12-10: the lite draws them on the CPU, but the
// projection is shared: 99,240), and brotli's moves with code that moves (the raw wasm 70 bytes
// smaller, brotli 109 more: 99,349 on macOS, about 99,483 on Linux, too near 99,500).
// Raised to 100,200 for a nested artboard's Plays (2026-12-11: what it plays past its first thing,
// each at a speed of its own, with its Cues): 99,899 on macOS, from 99,226; about 100,033 on
// Linux. The owner allowed the lite past 100 KB for it the same day (to about 100,100).
// Raised to 100,600 for the audit's fixes (2026-12-25: a seek starts what is nested again at every
// level; a file of many artboards is read in time): 100,376 on macOS, from 99,973; about
// 100,510 on Linux. The owner allowed it the same day.
const LITE_LIMIT = 100_600; // bytes, brotli: a tripwire
// Every build but the lite runs scripts in the page's sandbox (`scripting-hosted`:
// luau-guest.wasm, copied beside them, fetched when a file first has a script).
const variants = [
  ['zuri-lite.wasm', ['--no-default-features']],
  ['zuri.wasm', ['--features', 'scripting-hosted']],
  ['zuri-editor.wasm', ['--features', 'json,shaping,scripting-hosted']],
  ['zuri-shaped.wasm', ['--features', 'shaping,scripting-hosted']],
];
// The wasm goes to npm: cargo-ship.sh keeps the build machine's paths out of it, and checks.
const ship = join(repo, 'scripts', 'cargo-ship.sh');
// A pinned nightly for the wasm only (the owner's, 2026-12-06): std built with the player and a
// panic a bare trap, as it already was in the browser, 9.2 KB less (rust-src: the web README).
// (Through ZURI_RUSTFLAGS: a second `--config build.rustflags` replaces cargo-ship's remap.)
// ponytail: a dated nightly; move it with CI's, and drop it when those flags are stable.
const NIGHTLY = 'nightly-2026-08-30';
const nightly = { ...process.env, RUSTUP_TOOLCHAIN: NIGHTLY, ZURI_RUSTFLAGS: '-Zlocation-detail=none -Zunstable-options -Cpanic=immediate-abort' };
// (Its sources too: without them the build fails with a -Z error that names neither.)
try {
  const sysroot = execFileSync('rustc', ['--print', 'sysroot'], { env: nightly, encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] }).trim();
  readFileSync(join(sysroot, 'lib', 'rustlib', 'src', 'rust', 'library', 'Cargo.toml'));
} catch {
  console.error(`The wasm is built with ${NIGHTLY} and its sources: rustup toolchain install ${NIGHTLY} --profile minimal --component rust-src`);
  process.exit(1);
}
for (const [name, flags] of variants) {
  // A target dir per variant keeps the builds from invalidating each other.
  const target = join(repo, 'target', 'wasm-' + name.replace('.wasm', ''));
  execFileSync('bash', [ship, 'build', '-p', 'zuri-ffi', '--profile', 'wasm', '--target', 'wasm32-unknown-unknown', '--target-dir', target, '-Zbuild-std=std,panic_abort', ...flags], { cwd: repo, stdio: 'inherit', env: nightly });
  const out = join(dist, name);
  copyFileSync(join(target, 'wasm32-unknown-unknown', 'wasm', 'zuri.wasm'), out);
  execFileSync('bash', [ship, '--check', out], { stdio: 'inherit', env: nightly });
  const wasm = readFileSync(out);
  const brotli = brotliCompressSync(wasm).length;
  console.log(`${name}: ${wasm.length} bytes (${brotli} brotli)`);
  // The budget for the player is 100 KB. This limit sits just above what it measures, so
  // that a jump is a decision: one `str::parse::<f32>` and one `f32::clamp` with a computed
  // bound cost 21 KB between them, and the math library's sine, cosine and remainder 4. Raise it with the feature that needs the room, and say
  // so in memory/todo.md.
  if (name === 'zuri-lite.wasm' && brotli > LITE_LIMIT) {
    console.error(`zuri-lite.wasm is ${brotli} bytes brotli, over the limit of ${LITE_LIMIT}: find what grew (twiggy top) or raise LITE_LIMIT in ${import.meta.filename}`);
    process.exit(1);
  }
}
// The scripts' sandbox, beside the builds that use it (as committed: scripts/build-luau-guest.sh).
copyFileSync(join(repo, 'crates', 'zuri-core', 'luau-guest.wasm'), join(dist, 'luau-guest.wasm'));
// Through node, not node_modules/.bin/tsc: that is a shell script, which Windows cannot spawn.
execFileSync(process.execPath, [join(pkg, 'node_modules', 'typescript', 'bin', 'tsc'), '-p', pkg], { cwd: pkg, stdio: 'inherit' });
console.log('built dist/');
