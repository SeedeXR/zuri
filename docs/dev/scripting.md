# Scripting

The design of scripting in Zuri: what a script is, what it can reach, how it is bounded.
The first slice, a converter, is built (2026-12-02): see the end.

## Decided

The owner's decisions (2026-12-02): scripts are **Luau**, behind an API that Zuri owns
and that does not depend on the VM (Rive's shape: scripts of a kind, a protocol, that the
runtime calls); a script's **source** is in the file and is compiled when the file is
loaded (Luau's docs: bytecode is hard to validate, and untrusted bytecode may be
exploited); **every call has a time limit**; scripting is **never in the lite build**;
formulas are a converter of their own, not a script.

Checked (2026-12-02, recorded in `memory/todo.md`):

- Luau (`mlua` 0.10, `luau`, `vendored`) builds and runs natively. It does not build for
  `wasm32-unknown-unknown` (no C++ standard library); for `wasm32-wasip1` with wasi-sdk 34
  it builds and runs under Node's WASI (1.0 MB). The web build with scripting is a WASI
  build with a shim in the browser: not yet tried in one.
- A native library grows by about 940 KB (macOS arm64, size-optimized, LTO, stripped) and
  links the system C++ runtime (`libc++` on macOS). Windows, Linux, Android and iOS are
  not measured.
- A `.riv` holds its scripts as Luau bytecode that Rive signs; what Zuri does with
  that, and its own trust: `memory/trust.md`.

## Rive's shape, which Zuri keeps

Read in rive-runtime at commit aa5f224b (`src/lua/lua_script_backend.cpp`, `src/scripted/`):

- A script's top level returns a function; the runtime calls it with a context and keeps
  the table it returns as the script's `self`. Each method is called as
  `self:name(...)`; a method that is not there does nothing.
- Its inputs are fields of `self`, set before `init` and again when they change; a trigger
  input calls the method of its name.
- `init(context) -> boolean` once (false, or an error, turns the script off for good),
  `advance(seconds) -> boolean` each frame, `update()` when an input has changed.
- The kinds: a **converter** (`convert(value)`, `reverseConvert(value)`), a **node** that
  draws (`draw(renderer)`, pointer methods), a **layout** (`measure() -> size`,
  `resize(size)`), a **path effect** (`update(path) -> path`), a transition
  **condition** (`evaluate() -> boolean`), a listener **action** (`performAction(event)`),
  an **interpolator** (`transform(t)`, `transformValue(from, to, t)`).
- Bounds: the Luau sandbox (`luaL_sandbox`), no `coroutine` or `debug` library, a time
  limit on every call (an interrupt; 200 ms by default, which the host can change), no
  limit on memory; an error is printed, the call gives its default, and the file goes on.

Zuri keeps the method names and the kinds, so that a script written for Rive needs few
changes; the objects a script reaches are Zuri's.

## Zuri's API

- **A script is in the document.** A `ScriptAsset`: `name` and `code` (its source, as a
  ShaderAsset holds its WGSL; reading it from a `.luau` file at build time is to come).
  The `.zur` holds the source, which the runtime compiles when the file is loaded,
  refusing one that does not compile with Luau's message (`zuri build` loads what it
  builds). What a script is (a converter, a node...) is said by what uses it.
- **What uses a script names it.** A Bind's `script` (a converter), a Transition's
  condition, a Listener's action, a `ScriptedNode`'s and a Layout's `script`, a path's
  effect. Its inputs are children of that object, `ScriptInput`s (`name`, a value, or a
  Bind from the view model), set as fields of `self`.
- **Handles, never references.** What a script holds of the scene is a handle: a number
  that the runtime looks up on each call and checks (a node of this instance, a Property
  by its path `rows/2/title`). A handle that no longer finds what it named does nothing,
  and the call says so. Values (a vector, a matrix, a color, a path, a paint) are the
  script's own, copied in and out.
- **What a script is given** goes through Zuri's own values (`script::Value`), not the
  VM's: reading and writing a Property by path, a node's transform, drawing a path with
  a paint, the artboard's size, as the kinds that need them come in.
- **Bounds.** Luau's sandbox; no `coroutine`, `debug`, `loadstring`, `getfenv`, `setfenv`,
  no network, no files; no `require` yet (to come: of another ScriptAsset of the file only). Every call has a time limit (Rive's
  200 ms) and the VM has a memory limit; an error, or a call
  past either limit, gives the method's default (a converter passes its value on, a
  condition is false, a node draws nothing), and a script that ran past its time limit
  is turned off for that user; the instance records the message
  (`zuri_instance_poll_script_messages`, the web player's console), and the file goes on.
- **Builds.** A `scripting` feature of `zuri-core` (and of `zuri-ffi`): in the `zuri`
  command and the engine plugins' desktop libraries (the owner's decision, 2026-12-02;
  `scripts/build-unity-plugins.sh`, `scripts/build-unreal-libs.sh`), never in the lite
  build. On the web, the default and editor builds become WASI builds (with a shim in the
  browser) once that is tried there; the plugins' mobile and WebGL builds, and Unreal's
  Linux library (Luau against libstdc++ in a link with Unreal's libc++: untried), once
  their C++ toolchains are tried.
  Or `scripting-isolated` in its place: the same, with Luau in a WebAssembly sandbox
  ("Isolated", below).

## Safety

What bounds a script, as tested, and how it compares with Rive's: `memory/trust.md`,
"How safe a script is that Zuri runs". The owner asked for all four of its options
(2026-12-03); each is below as it is built.

### Luau, kept current

Luau's VM is C++, and a bug in it is the one way a script could get out that Zuri's own
bounds do not cover; its releases fix such bugs. Zuri takes Luau through `mlua` (the
`luau` and `vendored` features), which vendors it as `luau0-src`. Now mlua 0.12.3 (Luau
0.748, since 2026-12-03; before, 0.10.5 and 0.663); `Cargo.lock` is the record.

To move to a newer one (once a month, and at once for a security fix): raise `mlua` in
`crates/zuri-core/Cargo.toml`, `cargo update -p mlua`, build the sandbox's guest again
(`bash scripts/build-luau-guest.sh`, "Isolated" below; CI fails until it is), and run
`bash scripts/verify.sh`.
Two tests stand between a new mlua and a script that reaches further:
`features.rs: a_bind_goes_through_its_script` asks that `io`, `os`, `coroutine`, `debug`,
`loadstring`, `require`, `getfenv` and `setfenv` are not there (mlua 0.11 began opening
`loadstring` and `require` of its own: that test caught it, and `script.rs` takes them
away again), and the fuzz test below.

### Fuzzing

`crates/zuri-core/tests/script_fuzz.rs` makes scripts at random from what most often
breaks a sandbox (huge strings, tables and buffers, metatables that recurse or throw,
errors in loops, patterns that backtrack, deep recursion, values a property cannot hold,
endless loops) and runs each as a converter for three frames: none may panic or run a frame
past a second (the time limit is 200 ms), and each leaves its property a value. The
gate runs 40 (about 3 s); a longer run:

```sh
ZURI_FUZZ=5000 cargo test -p zuri-core --features json,text,scripting --test script_fuzz
```

It is a property test with a fixed seed, so a failure is repeatable (and names its script). It
tries Zuri's side (the bounds, the values that cross); Luau's own VM is fuzzed by Luau's
project. A coverage-guided fuzzer (`cargo fuzz`, nightly) over the same entry points
would go deeper; not set up.

### A host's policy

Built 2026-12-03. A host says, for each file, which of its scripts may run:

| | What runs | For |
|---|---|---|
| `off` (`ZURI_SCRIPTS_OFF`) | none: a value a script would convert goes on as it is | a host that plays files it did not make and wants no code run |
| `source` (the default) | every script, compiled from its source when the file loads | files from people the host trusts, as before |
| `signed` | only a script whose `signature` holds for a key the host trusts | a game or an app that plays only its own studio's files |

A **signature** is Ed25519 over `ZuriScript/1`, a zero byte, the length of the script's
name (4 bytes, little-endian), its name, and its `code` (`script::signed`; the length so
that no other split of the same bytes into a name and a source signs the same): what is signed is the source Zuri compiles, so a
signature says who wrote the script, and a change to it after signing breaks it. It is
checked when a script is first made for a user (each Bind), not on each call. A script the
host does not let run is said once (`... scripts are off (the host's choice)`, `... not
signed, and the host runs only signed scripts`, `... not signed by a key the host
trusts`), and its Bind's value goes on unconverted.

The keys:
- `zuri keygen studio.key` makes one: 32 random bytes from the system, as 64 hex digits,
  in a file only its owner may read (0600 on Unix), never written over. It prints the
  **public key** (64 hex digits), which is no secret: it goes into the host.
- `zuri sign scene.json --key studio.key` signs every ScriptAsset of a source (before
  `zuri build`). Signing is done where the key is: a person's machine, or a release
  pipeline with the key in its secrets (see `memory/trust.md`, part 3).
- The **key file is the secret**: whoever has it can sign scripts the host will run. Keep
  it out of the repository, back it up offline (a password manager), and if it leaks,
  make a new one, sign again, and give the hosts the new public key in place of the old.

Where a host says it:

| Host | Policy | Trusted keys |
|---|---|---|
| C ABI | `zuri_file_set_scripts(file, ZURI_SCRIPTS_*)` | `zuri_file_trust_script_key(file, key32)` |
| Rust | `File::set_scripts(SCRIPTS_*)` | `File::trust_script_key([u8; 32])` |
| Unity | the `ZuriAsset`'s Scripts field, or `ZuriFile.SetScripts(ZuriScripts)` | its Trusted Script Keys, or `ZuriFile.TrustScriptKey(hex)` |
| Unreal | the `UZuriFile`'s Scripts property, or `SetScripts(EZuriScripts)` | its Trusted Script Keys, or `TrustScriptKey(hex)` |
| Web | `file.setScripts('off' \| 'source' \| 'signed')` | `file.trustScriptKey(hex)` |

Tests: `features.rs: a_host_says_which_scripts_run` (each choice; another key; a change
after signing), `render.rs: a_key_signs_scripts_that_a_host_then_runs_alone` (`keygen`,
`sign`, then the runtime), `smoke.c`, and each engine's.

### Time and memory budgets

Built 2026-12-03. A host sets, for each file (`File::set_script_limits`,
`zuri_file_set_script_limits`, and the wrappers below):

| Budget | Default | What happens past it |
|---|---|---|
| A call's time (`call_ms`) | 200 ms (Rive's) | the call fails, its value goes on unconverted, and the script is turned off for that Bind |
| The scripts of an instance the host made, and of all nested in it, in one frame (`frame_ms`) | 0: none | a Bind's script work (feeding its inputs, converting its value) waits for the next frame: the Bind is not written in this one (it keeps the value it had), and `advance` says there is more to come; a Bind that waited goes the next frame whatever is spent, so none is starved by those before it (its `reverseConvert` is not put off) |
| All of the file's instances' scripts' memory (`memory_mb`) | 64 MB | an allocation fails ("not enough memory") in the script that asked; an instance's own scripts are held to 16 MB as well, and to 16 MB more for each instance nested in it that runs some |

An instance the host made and all that is nested in it run their scripts in one VM
(`script::Seat`: each has its own `self`s and globals there, and they go with it), which, before Luau runs, sets its memory limit to what the file's budget
leaves (what the other instances' VMs hold is counted after each call, and given back
when an instance is dropped), and no more than 16 MB for each that runs some; and counts the time its calls take
in the frame; and, grown by more than a megabyte in a call, lets its garbage go before it
counts (no test separates it: Luau's own collector had let it go in the case tried). What a VM
takes to be there at all, about half a megabyte, is not held to the budget. What a copy that left held is let go at once where fewer than 16 are left,
else once half of them have left or memory runs short. Of messages 32 of each copy are kept, and 1,024 in all. (Until 2026-12-25 each nested
copy had a VM of its own: 4,000 in a list took 2,047 MB and 801 ms to make, and take 18 MB and 12 ms
now; `features.rs: a_list_of_scripted_copies_shares_a_vm`.) A
frame budget is for a host that would rather a script's result came a
frame late than a frame be late (a game at 60 fps might give scripts 4 ms).

| Host | Call | Fields |
|---|---|---|
| C ABI | `zuri_file_set_script_limits(file, call_ms, frame_ms, memory_mb)` | |
| Unity | `ZuriFile.SetScriptLimits(callMs, frameMs, memoryMb)` | the `ZuriAsset`'s Script Call Ms, Script Frame Ms, Script Memory Mb |
| Unreal | `UZuriFile::SetScriptLimits` | `ScriptCallMs`, `ScriptFrameMs`, `ScriptMemoryMb` |
| Web | `file.setScriptLimits({ callMs, frameMs, memoryMb })` | (a call past its time limit ends in the guest, by Luau: the page cannot stop one) |

Tests: `features.rs: a_host_sets_how_long_and_how_much_scripts_may_take` (a call of 20 ms;
a frame of 1 ms in which one of two Binds converts and the other the next frame, and, its
value changed every frame, still at least every other; two instances in 2 MB, and the
memory of those dropped given back; garbage not counted as held), `smoke.c`, the web's, and
each engine's.

### Isolated: Luau in a WebAssembly sandbox

Built 2026-12-03, as a build of its own, off by default: the `scripting-isolated` feature
(of `zuri-core`, or `zuri-ffi`) in place of `scripting`. The same scripts, the same API and
the same bounds; what changes is where Luau runs. Natively, a bug in Luau's VM that a script
was crafted for would reach the whole process. Isolated, Luau runs inside a WebAssembly
module, and such a bug reaches only that module's memory: to get further, a script would
need a bug in wasmtime as well (the Bytecode Alliance's runtime, fuzzed around the clock by
its project, with a security process of its own).

How it is made:
- **The guest**, `crates/zuri-core/luau-guest.wasm` (1.1 MB), is Zuri's own script code
  (`script::serve`, with native Luau inside) built for `wasm32-wasip1` by
  `crates/zuri-luau-guest`. `scripts/build-luau-guest.sh` builds it with wasi-sdk 34
  (pinned by checksum; Luau's errors are C++ exceptions, so its libc++ for wasm exceptions)
  and Rust's own library built again with unwinding (a script's error raised in a Rust
  callback, the time limit's, has to reach Luau's `pcall`). It is committed, and CI builds
  it again on Linux and fails if the bytes differ, so the binary is what its source makes.
- **The host**: `build.rs` precompiles the guest for Pulley, wasmtime's interpreter, at
  build time; the runtime embeds that and needs no compiler and no JIT (so it runs where
  making code at run time is not allowed: consoles, iOS).
- **Each instance** the host made gets a guest of its own for its scripts and those of all nested in
  it (`script/isolated.rs`): its memory held to 80 MB (64 MB for scripts, whatever the host's
  budget, and room for the guest's own); imports
  that give it the time and random bytes and nothing else (no files, no environment: every
  other WASI call fails as for a file that is not there, and an exit traps); and a deadline
  by epochs (a thread ticks every 10 ms) at twice the call's time limit and 40 ms (and 20 ms more for each megabyte
  held, which a collection goes through at some 4 ms each), for what
  Luau's own interrupt does not see (one long C call). The policy and the frame budget are
  the host's, as natively; the guest is told each call's time limit and what memory the
  file's budget leaves it, and says back what it holds.
- **What a guest says back is not trusted**: every length is checked against what is
  there (`script::In`), and its memory is read only through wasmtime's bounds. A guest that
  traps (its deadline, its memory, anything) is done with: that instance's scripts stop, and those of all nested in it,
  said once ("scripts: stopped, their sandbox trapped (...)"), and their values go on
  unconverted.

What it costs, measured 2026-12-03 (an Apple M-series, release builds):

| | Native | Isolated |
|---|---|---|
| A loop of 100,000 turns | 3 ms | 116 ms (about 37 times) |
| A scene's first script call (compile, then a VM) | 2 ms | 5 ms |
| The C library (`libzuri.dylib`, one Mac architecture) | 2.6 MB | 6.1 MB |

So it is for a host that plays files from people it does not know (a marketplace, user
content), where a script's speed matters less than what a bad one could reach. A converter
that formats a number costs microseconds either way.

To ship it in the engine plugins: `--features scripting-isolated` in place of
`--features scripting` in `scripts/build-unity-plugins.sh` and `build-unreal-libs.sh`
(the owner's call: they ship native now). With both features, the sandbox runs the scripts.

Tests: every script test runs in both builds (`verify.sh` runs `features.rs` and
`script_fuzz.rs` with `scripting-isolated` too, and checks that build links no native
Luau); `isolated.rs: a_guest_past_its_deadline_traps_and_is_done_with`;
`script.rs: a_short_or_lying_answer_reads_as_nothing`.

## The first slice (built 2026-12-02)

A converter, as `docs/user/format.md` (Data binding) has it: `script.rs`, the `scripting`
feature of `zuri-core` (on in the `zuri` command), `features.rs:
a_bind_goes_through_its_script`.

Then `reverseConvert`, on a Bind that writes back (built 2026-12-02, the same tests).

Then a script's inputs (built 2026-12-02: `a_script_has_inputs`).

Then the C ABI (built 2026-12-02): `zuri-ffi`'s `scripting` feature, and
`zuri_instance_poll_script_messages` / `zuri_instance_script_message` for what the scripts
said (`abi.rs: what_a_script_says_is_polled`).

Then a transition's condition (built 2026-12-08): a Condition's `script`, whose
`evaluate()` is asked each time its Transition is weighed (only `true` holds), with its
own ScriptInputs (`features.rs: a_condition_holds_as_its_script_says`). As Rive's, it is
asked only where its transition's wait is over and the Conditions before it hold; once a
frame's time for scripts is spent it says what it said last, and is asked in the next
frame whatever is spent. Its `self` is keyed after the Binds', by its place among the
artboard's script uses (`uses`: Conditions' and Actions').

Then a Listener's or a Transition's action (built 2026-12-08): an Action's `script`, whose
`performAction()` runs when it fires; through the context (`context:viewModel()`, Rive's
`getNumber(name).value` and the rest, `getTrigger(name):fire()`) it reads the view model as
it was copied in before the call (`script::Board`) and writes it, and what it wrote is
written after the call, by name (`features.rs: an_action_runs_its_script`). The view model
is an action's: its handles are made where the Property is (in an `init` too, which runs
within the first action), read and written within `performAction` alone, and outside an
action `getNumber` and the rest give nil. The context is made once for a VM (`CONTEXT`,
Luau), frozen, and each script's own reads through to it (what it keeps there is its); in the sandbox the call is a request of its own
(`ACT`), with the view model's values in and what was written and fired back. A Condition's
and an Action's scripts are an artboard's `uses`, their `self`s numbered after the Binds'.

Then an interpolator (built 2026-12-08): a Key's or a Transition's `script`, whose
`transform(t)` eases the segment or the fade (interp 6, its use's place in `ease[0]`; past a
frame's time for scripts, at a constant rate): `features.rs: a_script_eases_a_key_and_a_fade`.
Keys and Transitions are `uses` too.

## On the web (built 2026-12-09)

`scripting-hosted`: the web's builds but the lite run the same guest the isolated build does,
`luau-guest.wasm`, in a sandbox the page gives (`packages/web`: `Sandbox`), reached through what
`zuri-core` imports from `zuri` (`script_guest`, `script_ask`, `script_answer`, `script_drop`,
`script_clock`: `script/isolated.rs`, `hosted`). The page compiles the guest the first time a
file needs it (`Runtime.open`, or `Runtime.scripts()`), an instance's scripts and those of all nested in it in a guest of
their own with WASI's clock, zeros for random bytes and nothing else. What wasmtime's epochs do
in the isolated build (a deadline past Luau's own) a page cannot: a guest runs to the end of a
call, and Luau's interrupt, in the guest, is what ends a script past its time limit (code that
Luau does not interrupt, a long `string.rep`, or compiling a source, runs on). `runtime.test.mjs` (Node) and
`browser.mjs` (Chrome, on the main thread) run a converter so. The editor readies its sandbox
at startup (`apps/editor/src/runtime.ts`).

Then a node that draws (built 2026-12-09): a `ScriptedNode`, whose script's `advance` and
`draw(renderer)` run each frame while it is shown; `Vector`, `Path` and `Paint` are globals
(`DRAWING`, Luau, set before the sandbox), the renderer keeps each `drawPath` (a copy of the
path, its paint), and the runtime draws them in the node's place (`draw.rs: drawn_path`); in the
sandbox a request of its own (`DRAW`) brings back what was drawn, no more than 4096 paths
(`features.rs: a_scripted_node_draws_what_its_script_draws`, and on the web
`runtime.test.mjs`). A VM holds about half a megabyte of its own (Luau's libraries, the
context, the drawing globals), which a file's memory budget counts.

Then a layout (built 2026-12-09): a `ScriptedLayout`, a ScriptedNode in a Layout whose box is
what its `measure()` gives back (`Instance::script_size`, at the start of `lay_out`; its box is
its outline, so it is measured, pressed and bounded as a Layout is), and whose `resize(size)` is
told the size it came to where that changed (at the end of `lay_out`). An input of its own that
changes lays the artboard out again that frame. In the sandbox a request of its own (`SIZE`),
answered as a `DRAW` (`features.rs: a_scripted_layout_takes_the_room_its_script_measures`).

Then a path effect (built 2026-12-09): a `ScriptedPathEffect` in a Fill or Stroke, whose
`update(path)` is given the paint's outline (flattened, after its trim) as a `Path` and gives
back the one painted (`draw.rs: effect`). As Rive's, it is asked again only where its input
changed (the outline it was given, or its inputs: `Instance::effected` keeps both); in the
sandbox a request of its own (`EFFECT`) (`features.rs:
a_path_effect_paints_what_its_script_makes_of_the_outline`).

Not yet: a script `into` a nested artboard or on a list's `count`, the host's own time
limit, the hosts that run none (Unreal's Linux library, the mobile and WebGL builds), a
drawing's gradients, clipping and transforms, and the importer's answer
for a `.riv`'s scripts.
