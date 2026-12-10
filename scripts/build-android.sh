#!/usr/bin/env bash
# Builds the Zuri runtime for the Android library (integrations/android) with the NDK: a static
# archive per ABI, with zuri.h, in
#   integrations/android/zuri/libs/{arm64-v8a,x86_64}/libzuri.a, libs/include/zuri.h
#
#   bash scripts/build-android.sh
#   (needs: the NDK zuri/build.gradle names (`ndkVersion`), in $ANDROID_HOME/ndk; rustup target add
#   aarch64-linux-android x86_64-linux-android)
#
# Not committed (as the engines' libraries). Run in CI (the owner's choice: no SDK on the Mac);
# Gradle then links them into the library (src/main/cpp/CMakeLists.txt).
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
# (The library's NDK, not whichever the environment names: its libc++ is linked with these.)
VERSION="$(grep -o "ndkVersion '[^']*'" "$ROOT/integrations/android/zuri/build.gradle" | cut -d"'" -f2)"
NDK="${ANDROID_HOME:?set ANDROID_HOME to the Android SDK}/ndk/$VERSION"
[ -d "$NDK" ] || { echo "no NDK $VERSION in $ANDROID_HOME/ndk (sdkmanager --install 'ndk;$VERSION')" >&2; exit 1; }
BIN="$(echo "$NDK"/toolchains/llvm/prebuilt/*/bin)"
LIBS="$ROOT/integrations/android/zuri/libs"
API=24  # the library's minSdk

rm -rf "$LIBS" && mkdir -p "$LIBS/include"
cp "$ROOT/crates/zuri-ffi/include/zuri.h" "$LIBS/include/zuri.h"
for pair in aarch64-linux-android:arm64-v8a x86_64-linux-android:x86_64; do
    triple="${pair%%:*}" abi="${pair##*:}"
    # (Luau's C++ by the NDK's clang for this ABI and API; an archive needs no linker.)
    var="${triple//-/_}"
    export "CC_$var=$BIN/$triple$API-clang" "CXX_$var=$BIN/$triple$API-clang++" "AR_$var=$BIN/llvm-ar"
    bash "$ROOT/scripts/cargo-ship.sh" rustc --manifest-path "$ROOT/Cargo.toml" -p zuri-ffi --release --features scripting,shaping,flac --target "$triple" --crate-type staticlib
    mkdir -p "$LIBS/$abi"
    cp "$ROOT/target/$triple/release/libzuri.a" "$LIBS/$abi/libzuri.a"
    bash "$ROOT/scripts/cargo-ship.sh" --scrub "$LIBS/$abi/libzuri.a"
    bash "$ROOT/scripts/cargo-ship.sh" --check "$LIBS/$abi/libzuri.a"
done
find "$LIBS" -name libzuri.a -exec ls -l {} +
