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
- **Bounds.** Luau's sandbox; no `coroutine`, `debug`, `require` of anything but another
  ScriptAsset of the file, no network, no files. Every call has a time limit (Rive's
  200 ms) and the VM has a memory limit; no `getfenv` or `setfenv`; an error, or a call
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

## The first slice (built 2026-12-02)

A converter, as `docs/user/format.md` (Data binding) has it: `script.rs`, the `scripting`
feature of `zuri-core` (on in the `zuri` command), `features.rs:
a_bind_goes_through_its_script`.

Then `reverseConvert`, on a Bind that writes back (built 2026-12-02, the same tests).

Then a script's inputs (built 2026-12-02: `a_script_has_inputs`).

Then the C ABI (built 2026-12-02): `zuri-ffi`'s `scripting` feature, and
`zuri_instance_poll_script_messages` / `zuri_instance_script_message` for what the scripts
said (`abi.rs: what_a_script_says_is_polled`).

Not yet: a script `into` a nested artboard or on a list's `count`, the host's own time
limit, the hosts (the engine plugins and the web packages are built without scripting:
a native library grows by about 940 KB with it, and links the system C++ runtime), the editor's preview (its wasm has none), then a condition, an
action, a node that draws, a layout, a path effect, an interpolator, the web build, and
the importer's answer for a `.riv`'s scripts.
