#!/usr/bin/env bash
# Builds the Zuri static library for the Unreal plugin and copies it, with zuri.h, into
#   integrations/unreal/Zuri/Source/ThirdParty/ZuriLibrary/{include,lib/<Platform>}
#
#   bash scripts/build-unreal-libs.sh              # this host's platform
#   bash scripts/build-unreal-libs.sh mac win64    # explicit list: mac | win64 | linux
#
# mac    universal (arm64 + x86_64) libzuri.a. Needs a Mac (lipo).
# win64  zuri.lib for x86_64-pc-windows-msvc.
# linux  libzuri.a for x86_64-unknown-linux-gnu.
#
# A Rust staticlib is an archive, so no linker runs; but the Mac and Win64 ones hold Luau
# (scripting), whose C++ `cc` compiles for the target: Win64 needs MSVC (or clang-cl) on
# the host, so build it on Windows. Linux's, without scripting, builds on any host with
# the Rust target (rustup target add <triple>). Only the Mac library has been linked into
# Unreal and run; build and test the others on their own hosts in CI.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
PLUGIN="$ROOT/integrations/unreal/Zuri"
DEST="$PLUGIN/Source/ThirdParty/ZuriLibrary"

# build <rust-triple> [features]: builds the archive into target/<rust-triple>/release, run as a
# command of its own (in a `$(...)` its failure would not stop the script).
# Every one shapes text (`shaping`). Luau scripting is in the Mac and Win64 libraries; not yet
# in Linux's: `cc` builds Luau against libstdc++, and Unreal's Linux toolchain links a libc++
# of its own (untried).
build() {
    bash "$ROOT/scripts/cargo-ship.sh" rustc --manifest-path "$ROOT/Cargo.toml" -p zuri-ffi --release --features "${2-scripting,shaping}" --target "$1" --crate-type staticlib
}
built() { echo "$ROOT/target/$1/release"; }

if [ $# -eq 0 ]; then
    case "$(uname -s)" in
        Darwin) set -- mac ;;
        Linux) set -- linux ;;
        *) set -- win64 ;;
    esac
fi

rm -rf "$DEST/include"
mkdir -p "$DEST/include"
cp "$ROOT/crates/zuri-ffi/include/zuri.h" "$DEST/include/zuri.h"

for platform in "$@"; do
    case "$platform" in
        mac)
            rm -rf "$DEST/lib/Mac" && mkdir -p "$DEST/lib/Mac"
            build aarch64-apple-darwin
            build x86_64-apple-darwin
            lipo -create "$(built aarch64-apple-darwin)/libzuri.a" "$(built x86_64-apple-darwin)/libzuri.a" -output "$DEST/lib/Mac/libzuri.a"
            ;;
        win64)
            rm -rf "$DEST/lib/Win64" && mkdir -p "$DEST/lib/Win64"
            build x86_64-pc-windows-msvc
            cp "$(built x86_64-pc-windows-msvc)/zuri.lib" "$DEST/lib/Win64/zuri.lib"
            ;;
        linux)
            rm -rf "$DEST/lib/Linux" && mkdir -p "$DEST/lib/Linux"
            build x86_64-unknown-linux-gnu shaping
            cp "$(built x86_64-unknown-linux-gnu)/libzuri.a" "$DEST/lib/Linux/libzuri.a"
            ;;
        *)
            echo "unknown platform '$platform' (expected mac, win64 or linux)" >&2
            exit 1
            ;;
    esac
done

# The scenes the plugin's automation tests load, rebuilt here so they track the file format
# (with the Unity package's: one list, in one place).
bash "$ROOT/scripts/build-engine-scenes.sh"

find "$DEST/lib" -type f -exec bash "$ROOT/scripts/cargo-ship.sh" --scrub {} +
find "$DEST/lib" -type f -exec bash "$ROOT/scripts/cargo-ship.sh" --check {} +
find "$DEST/include" "$DEST/lib" -type f -exec ls -l {} +
