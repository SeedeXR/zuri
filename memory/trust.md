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

### 3. Zuri's own trust: our key pair (to build)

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

## Status (2026-12-02)

- Built: 1 (Zuri source, a converter and `reverseConvert`).
- Built too: the importer says a `.riv`'s scripts are left out.
- Not built: 2 and 3. 2 waits on Zuri offering Rive's API under Rive's names (without
  it, Rive's bytecode fails at its first call); then libhydrogen's check, the import
  option and dialog, the host's setting. 3 waits on a use for signed bytecode: players
  that ship without the Luau compiler (by how much smaller, to measure), or scripts
  shipped without their source; the owner's call. Until then 3 is this design.
