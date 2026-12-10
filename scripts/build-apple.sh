#!/usr/bin/env bash
# Builds the Zuri runtime for the Swift package (integrations/apple) as an XCFramework of static
# libraries, with zuri.h as the module ZuriC:
#   integrations/apple/ZuriC.xcframework   macOS and the iOS simulator (each arm64 + x86_64), iOS (arm64)
#
#   bash scripts/build-apple.sh    (needs: rustup target add x86_64-apple-darwin aarch64-apple-ios
#                                   aarch64-apple-ios-sim x86_64-apple-ios)
#
# Not committed (as the engines' libraries): built here and in CI. Luau's C++ is in it, so a
# program links libc++ (the package says so).
# (The simulator's x86_64 too: Xcode builds "any iOS simulator" for both.)
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
# The oldest systems the package is for (Package.swift's platforms): rustc and `cc` (Luau's C++)
# build for these, not for the Mac that builds.
export MACOSX_DEPLOYMENT_TARGET=13.0 IPHONEOS_DEPLOYMENT_TARGET=16.0
OUT="$ROOT/integrations/apple/ZuriC.xcframework"
WORK="$ROOT/target/apple"

# Each slice built and checked, each step its own command (in a `$(...)` a failure would not stop
# the script); lib <rust-triple> is then its archive.
lib() { echo "$ROOT/target/$1/release/libzuri.a"; }
for triple in aarch64-apple-darwin x86_64-apple-darwin aarch64-apple-ios aarch64-apple-ios-sim x86_64-apple-ios; do
    bash "$ROOT/scripts/cargo-ship.sh" rustc --manifest-path "$ROOT/Cargo.toml" -p zuri-ffi --release --features scripting,shaping,flac --target "$triple" --crate-type staticlib
    bash "$ROOT/scripts/cargo-ship.sh" --scrub "$(lib "$triple")"
    bash "$ROOT/scripts/cargo-ship.sh" --check "$(lib "$triple")"
done

rm -rf "$WORK" "$OUT"
mkdir -p "$WORK/headers" "$WORK/macos" "$WORK/simulator" "$WORK/ios"
cp "$ROOT/crates/zuri-ffi/include/zuri.h" "$WORK/headers/zuri.h"
printf 'module ZuriC {\n    header "zuri.h"\n    link "c++"\n    export *\n}\n' > "$WORK/headers/module.modulemap"

# (Named libzuri_runtime.a, not libzuri.a: the Flutter plugin's pod is `zuri`, whose own archive
# is libzuri.a; linked statically, an app would find one of the two.)
lipo -create "$(lib aarch64-apple-darwin)" "$(lib x86_64-apple-darwin)" -output "$WORK/macos/libzuri_runtime.a"
lipo -create "$(lib aarch64-apple-ios-sim)" "$(lib x86_64-apple-ios)" -output "$WORK/simulator/libzuri_runtime.a"
cp "$(lib aarch64-apple-ios)" "$WORK/ios/libzuri_runtime.a"
xcodebuild -create-xcframework -library "$WORK/macos/libzuri_runtime.a" -headers "$WORK/headers" -library "$WORK/ios/libzuri_runtime.a" -headers "$WORK/headers" \
    -library "$WORK/simulator/libzuri_runtime.a" -headers "$WORK/headers" -output "$OUT" >/dev/null
find "$OUT" -name libzuri_runtime.a -exec ls -l {} +
