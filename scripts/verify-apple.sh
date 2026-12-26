#!/usr/bin/env bash
# The Swift package's gate (integrations/apple), on a Mac with Xcode:
#   1. builds ZuriC.xcframework (scripts/build-apple.sh: every slice);
#   2. runs its tests on macOS (`swift test`);
#   3. runs them on an iOS simulator, the first iPhone one available; where none is (a Mac without
#      the simulator's runtime), builds them for it and says it did not run them. CI sets
#      ZURI_SIMULATOR=1: there a missing simulator fails the gate. So too the view's UI tests
#      (uitest/: an app whose lists hold scenes, dragged as a finger does).
#
#   bash scripts/verify-apple.sh
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"
bash scripts/build-apple.sh
cd integrations/apple
swift test

device=$(xcrun simctl list devices available | grep -m1 -oE 'iPhone[^(]*\([0-9A-F-]{36}\)' | grep -oE '[0-9A-F-]{36}' || true)
if [ -n "$device" ]; then
    xcodebuild test -scheme Zuri -destination "id=$device" -derivedDataPath "$ROOT/target/apple/dd" -quiet
    xcodebuild test -project uitest/List.xcodeproj -scheme List -destination "id=$device" -derivedDataPath "$ROOT/target/apple/dd-ui" -quiet
    echo "OK (Swift: macOS and the iOS simulator)"
elif [ "${ZURI_SIMULATOR:-}" = 1 ]; then
    echo "FAILED: no iOS simulator available" >&2
    exit 1
else
    xcodebuild build-for-testing -scheme Zuri -destination 'generic/platform=iOS Simulator' -derivedDataPath "$ROOT/target/apple/dd" -quiet
    xcodebuild build-for-testing -scheme Zuri -destination 'generic/platform=iOS' -derivedDataPath "$ROOT/target/apple/dd" -quiet
    xcodebuild build-for-testing -project uitest/List.xcodeproj -scheme List -destination 'generic/platform=iOS Simulator' -derivedDataPath "$ROOT/target/apple/dd-ui" -quiet
    echo "OK (Swift: macOS; iOS built, not run: no simulator on this Mac)"
fi
