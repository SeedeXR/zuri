# Trust: which scripts Zuri runs, and why

The owner's decision (2026-12-02): a `.riv`'s scripts, which are Luau **bytecode** that
Rive signs, are an **option a person has to accept, knowing the risk**; what Zuri runs by
default is **Zuri's own scripts**, as source; and Zuri has **a trust of its own**, its own
key pair, for bytecode it compiles and signs itself. This file is the whole process.
Nothing of it is built yet beyond what "Status" says.

Read with `docs/dev/scripting.md` (the scripting design) and the auto-memory
`scripting-luau-decision`.

## The risk, in one paragraph

A Luau script runs in Luau's sandbox, within a time limit and a memory limit
(`crates/zuri-core/src/script.rs`): from **source**, that is safe, because Zuri's own
compiler turns it into bytecode, and the compiler only writes bytecode the VM is built
for. **Bytecode** that comes from somewhere else is another matter: Luau's own
documentation says bytecode is hard to validate and that untrusted bytecode may lead to
exploits (luau.org/sandbox, as the owner's note quotes it). What such an exploit would
be (inferred, not tried): bytecode made by hand to step outside the sandbox, reading and
writing the memory of the program that runs it (the editor, a game, a browser tab's
wasm), and from there doing what that program can. The sandbox protects against what a script *says*; it does not
protect against bytecode that *lies about what it is*. So the question for any bytecode
is: who compiled it, and do we believe them?

## The three ways a script reaches Zuri

| | What it is | Who compiled it | Imported | Played |
|---|---|---|---|---|
| 1. Zuri source | A ScriptAsset's `code` | Zuri, when the file is loaded | always | **always** (a build with scripting) |
| 2. Rive-signed bytecode | A `.riv`'s ScriptAsset | Rive's export service, which signs it | only where a person accepts it | only where the signature holds **and** the host allows `rive` |
| 3. Zuri-signed bytecode | A ScriptAsset's `bytecode`, signed with Zuri's key | Zuri's own signing pipeline | always | where the signature holds (a host can refuse it) |
| Unsigned bytecode | | anyone | never | never |

### 1. Zuri source (the default, built)

What every Zuri file uses today: `{ "type": "ScriptAsset", "name": "lives", "code": "..." }`.
The runtime compiles `code` when the file is loaded and refuses a file whose script does
not compile. Nothing to trust but Zuri itself. This is what the editor writes and what
the docs teach.

### 2. Rive-signed bytecode (an option a person accepts)

**What a `.riv` holds** (checked 2026-12-02 against rive-runtime aa5f224b): a ScriptAsset's
FileAssetContents is a flags byte, then a 64-byte signature where bit 7 of the flags is
set, then Luau bytecode (`include/rive/signed_content_header.hpp`). The signature is
libhydrogen's (`hydro_sign_verify`, context `"RiveCode"`), checked against Rive's
32-byte public key, which is in rive-runtime's source
(`src/importers/text_asset_importer.cpp`, `g_scriptVerificationPublicKey`); rive-runtime
checks one signature over all of a file's signed contents together. Its shipping builds
run only scripts whose signature holds (`File::acceptsScript`).

**What the signature proves, and what it does not.** That Rive's export service produced
these bytes: they were compiled by Rive's compiler from the author's source, not crafted
by hand. It does **not** prove the script is harmless (a script can still do anything the
sandbox lets it), and it means **trusting Rive's key**: if Rive's private key ever leaked,
or Rive's service signed something it should not, Zuri would run it, and Zuri cannot
look inside bytecode to tell. Rive can also change its key; files signed with a new key
would then not be accepted until Zuri knew it.

**And a practical limit.** A Rive script calls Rive's API (`Path`, `Paint`, `Renderer`,
`context:viewModel()` and the rest: `docs/dev/scripting.md`). Zuri's API is its own. Rive's
bytecode would run, and fail at the first call Zuri does not have, until Zuri offers
those calls under Rive's names. So accepting Rive's bytecode is only worth it together
with that work.

**The process (to build):**

1. **Off unless asked.** `zuri import` leaves a `.riv`'s scripts out and says so (`notes`:
   "scripts (Luau bytecode Rive signs: --accept-rive-scripts to keep them)").
2. **Asked for, knowingly.** `zuri import --accept-rive-scripts`, or, in the editor, a
   dialog on import that says, in plain words: *"This file's scripts are compiled code
   signed by Rive. Zuri cannot check what compiled code does; it trusts Rive's signature
   that Rive's service compiled it. Keep them only for files from people you trust."*,
   with **Keep the scripts** and **Leave them out** (the default button).
3. **Checked when kept.** The importer checks Rive's signature (libhydrogen's scheme:
   a port of `hydro_sign_verify` to Rust, or libhydrogen itself, which is C, built like
   Luau; to be chosen and its size measured) and keeps only scripts whose signature
   holds; it writes them as `{ "type": "ScriptAsset", "name": ..., "bytecode": <bytes>,
   "signature": <64 bytes>, "signer": "rive" }`, so the file says, for anyone who opens
   it later, that it holds Rive's bytecode.
4. **Allowed by the host too.** A player runs signed bytecode only from signers its
   host trusts: Zuri's own key (3) unless the host says not, **Rive's never unless the
   host turns it on** (the web player's `trust: ["rive"]`, Unity's and Unreal's setting
   of the same name, `zuri_instance_trust`). The runtime checks the signature again when
   it loads the file (a file can be changed after import). A file whose signer the host
   does not trust loads with those scripts off, and says so.
5. **Two locks, on purpose:** the person who imported the file accepted it, and the
   program that plays it allows it. Neither alone is enough.

### 3. Zuri's own trust: our key pair (signing source built 2026-12-03)

**Built (2026-12-03), and how it differs from the design below.** What is signed is a
script's **source** (`ZuriScript/1`, its name, its `code`), not bytecode, and the keys are
**any a host trusts**, not one of Zuri's built in: a studio signs its own files with its own
key (`zuri keygen`, `zuri sign`) and its games trust that key and run only signed scripts
(`docs/dev/scripting.md`, "A host's policy"). That covers what this part was for (knowing
who wrote a script, and running nothing else) without a key of Zuri's that every player
would have to trust. Bytecode signed and shipped without its source, below, is still a
design, for a player without the Luau compiler, if that is ever wanted.

Why bytecode of our own at all: a player that loads bytecode needs no Luau compiler (a
player without it is smaller: by how much is to be measured), loading is faster, and a script package can be shipped without its source. Bytecode is only safe to
run if we know who compiled it; a signature is how we know.

**The key pair.**
- One **Ed25519** key pair (recommended over libhydrogen for our own: a standard
  scheme, with `ed25519-dalek`, pure Rust, which builds for every target Zuri has,
  wasm32 too). Made once, offline, by the owner: `openssl genpkey -algorithm ed25519
  -out zuri-signing.pem` (OpenSSL 1.1.1 or later), and the public key from it with
  `openssl pkey -in zuri-signing.pem -pubout`.
- The **private key** never goes into the repository, a document, a log or a chat. It
  lives in one place where signing happens: a GitHub Actions secret
  (`ZURI_SCRIPT_SIGNING_KEY`) for the release pipeline, and an offline copy kept by the
  owner (a password manager or a hardware key) to recover it. No agent reads or prints
  it.
- The **public key** goes into the runtime's source, `crates/zuri-core/src/trust.rs`, as a
  list of `(key id, 32 bytes)`: the list, not one key, so a key can be replaced.

**What is signed.** The bytes `"ZuriCode/1"`, the Luau bytecode version, then the
bytecode: the context string keeps a Zuri signature from being taken for any other
kind of signature, and the version keeps old bytecode from being run by a VM it was not
compiled for. The signature (64 bytes) and the key id go into the ScriptAsset:
`{ "type": "ScriptAsset", "name": ..., "bytecode": ..., "signature": ..., "signer": "zuri:1" }`.
A ScriptAsset may hold `code` too: then a runtime that does not trust the signature, or
whose Luau version differs, compiles the source instead.

**Who signs.** Only the pipeline that compiles: `zuri build --sign` reads the source,
compiles it with Zuri's compiler, and signs what it compiled. **We never sign bytecode we
did not compile ourselves**: signing is a promise about where the bytes came from, and
that is the only promise it makes.

**Checking.** When a file is loaded: a ScriptAsset with `bytecode` runs it only if its
signer is one the host trusts and the signature holds over (context, version, bytecode);
otherwise its `code` is compiled if it has some, and otherwise the script is off and the
instance says why. Unsigned bytecode is never run, from anyone.

**Other people's keys.** Players trust Zuri's key only; a studio's own key, when a
studio asks for one, is the same process with its pair.

**Changing a key, and if one leaks.** A new key gets a new id and is added to `trust.rs`
in a release; files are re-signed; the old key is removed in a later release, after
which files signed with it compile their source or turn their scripts off. If the
private key leaks: remove its public key from `trust.rs` and release at once, make a new
pair, re-sign, and say so in the release notes; any bytecode signed with the leaked key
is from then on refused by updated players. Signatures have no expiry date: a leak is
handled by removing the key, not by waiting.

## How safe a script is that Zuri runs (checked 2026-12-03)

The owner asked how a script is made safe and trustworthy, against Rive's and better.
What follows was observed: Zuri's bounds by running scripts that try to get out (a probe
of `crates/zuri-core/src/script.rs`, kept as `features.rs: a_bind_goes_through_its_script`),
Rive's by reading rive-runtime 016761e (`src/lua/rive_lua_libs.cpp`,
`include/rive/lua/rive_lua_libs.hpp`, `src/lua/lua_scriptnet.cpp`).

### What bounds a Zuri script today

| A script tries | What happens (seen) |
|---|---|
| `io`, `os`, `debug`, `coroutine`, `require`, `loadstring`, `load`, `dofile`, `getfenv`, `setfenv` | not there (nil; the last two since 2026-12-03) |
| changing `string.rep`, the string metatable, any of Luau's tables | "attempt to modify a readonly table" (Luau's sandbox) |
| its own globals | its own: each user (a Bind) has an environment of its own over Luau's |
| `while true do end`, also inside `pcall`, also one that swallows the error and loops | stopped at 200 ms, and since 2026-12-03 turned off for good: one time limit, not one each call |
| a pattern that backtracks (`string.find(("a"):rep(20000), ".-.-.-.-b")`), `gsub` alike | stopped at 200 ms: Luau's matcher checks the interrupt |
| `string.rep('x', 1e9)`, `buffer.create(1e9)`, ten 1 MB strings joined | "not enough memory": 16 MB an instance |
| `table.create(1e9)` | "table overflow" |
| endless recursion | "stack overflow", caught |
| `collectgarbage("collect"/"stop")` | refused: only "count" |
| `print` | to the host (`zuri_instance_poll_script_messages`), not the process |
| bytecode | never from a file: only Zuri's compiler writes the bytecode it runs |
| the network, files, the clock beyond the time limit | nothing in the API reaches them |

### Rive's, read in its source

- The same base: Luau, `luaL_sandbox`, a sandboxed thread for each module, `require` of
  the file's own modules.
- Libraries: base, table, math, **os** (Luau's: clock, date, difftime, time), string,
  utf8, buffer, bit32, and Rive's own; and **`fetch`** (`lua_scriptnet.cpp`, behind
  `WITH_RIVE_SCRIPTNET`): a script can make HTTP requests where a build has it.
- Time: 200 ms a call, 1000 ms for a module's top level. Its own comment says that the
  interrupt it installs for C++ hosts (`interruptCPP`) "does not stop a module that
  swallows the raise with pcall or that spins inside a C function such as a table.sort
  comparator or a string pattern match" (another binding has neither gap).
- Memory: **no limit**: its allocator is plain `realloc` (`l_alloc`).
- Trust: shipping builds run only bytecode Rive's service signed (above: "2.").

So, for a script from source, Zuri is bounded more tightly than Rive: a memory limit,
no network, no `os`, a time limit that `pcall` and C loops do not escape (seen), a script
that ran out of time turned off. Rive's trust rests on its signature: it vouches that
Rive compiled the bytecode, not that the script is harmless.

### What is left, and what would be better than Rive's

Risks that remain, in order:
1. **A bug in the Luau VM** (C++), which a script crafted for it could use to escape. Luau
   is built for untrusted source (Roblox runs strangers' scripts in it); its bugs are fixed
   in its releases. **Kept current** since 2026-12-03 (Luau 0.748, mlua 0.12.3; how, and how
   often: `docs/dev/scripting.md`, "Luau, kept current"), and Zuri's side **fuzzed**
   (`tests/script_fuzz.rs`, "Fuzzing" there).
2. **A file nobody chose** (a downloaded `.zur`) runs its scripts in every build with
   scripting, unless the host says otherwise: **a host's policy, built 2026-12-03**: `off`,
   `source` (the default), `signed` (only those signed by a key the host trusts). A game that
   plays only its own files can say `off` or `signed`.
3. **Time, though bounded**: 200 ms is a dropped frame or ten. **A host's own limit, and a
   budget a frame for an instance's scripts: built 2026-12-03** (`docs/dev/scripting.md`,
   "Time and memory budgets").
4. **Memory, though bounded**: 16 MB each instance, so a list of 1,000 copies with a script
   could hold more. **One budget for all of a file's instances: built 2026-12-03** (64 MB
   unless the host says; the 16 MB each stays; since 2026-12-25 an
   instance and all nested in it share one VM, held to 16 MB for each of them that runs a script).
5. **The strongest isolation**: Luau inside a WebAssembly sandbox, natively too: a VM bug
   then reaches only the sandbox's memory. **Built 2026-12-03 as the `scripting-isolated`
   build** (wasmtime's Pulley interpreter, no JIT; `docs/dev/scripting.md`, "Isolated"),
   off by default: about 37 times slower in a tight loop, and a larger library. Worth it
   where files come from strangers (a marketplace, user content); the plugins ship native
   until the owner says otherwise.
6. **Who wrote it**: signing (part 3) says Zuri compiled it, as Rive's says Rive did. Zuri
   can go further where it matters: a studio's own key (above), checked by its own games.

## Status (2026-12-02)

- Built: 1 (Zuri source, a converter and `reverseConvert`), bounded as "How safe a script
  is" says.
- Built too: the importer says a `.riv`'s scripts are left out.
- Built too: signed source and a host's policy (3, as its first paragraph says).
- Not built: 2, and 3's bytecode. 2 waits on Zuri offering Rive's API under Rive's names
  (without it, Rive's bytecode fails at its first call); then libhydrogen's check, the
  import option and dialog, the host's setting. Signed bytecode waits on a use for it.
