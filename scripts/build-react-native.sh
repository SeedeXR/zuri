#!/usr/bin/env bash
# Puts what the React Native package builds with into integrations/react-native/vendor (not
# committed): a package installed from npm has nothing outside itself. From the Swift package
# (its sources, ZuriC.xcframework, zuri.h) and the Android library (its Java sources, the JNI
# shim and the runtime's archives).
#
#   bash scripts/build-react-native.sh apple     after scripts/build-apple.sh
#   bash scripts/build-react-native.sh android   after scripts/build-android.sh
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
VENDOR="$ROOT/integrations/react-native/vendor"
for platform in "$@"; do
    case "$platform" in
        apple)
            # (zuri.h a header of the pod's own, which its Swift sees: no `import ZuriC`, whose
            # module the XCFramework's headers may define too.)
            rm -rf "$VENDOR/apple" && mkdir -p "$VENDOR/apple"
            for swift in "$ROOT"/integrations/apple/Sources/Zuri/*.swift; do
                grep -v '^import ZuriC$' "$swift" > "$VENDOR/apple/$(basename "$swift")"
            done
            cp -R "$ROOT/integrations/apple/ZuriC.xcframework" "$VENDOR/apple/"
            cp "$ROOT/crates/zuri-ffi/include/zuri.h" "$VENDOR/apple/"
            ;;
        android)
            rm -rf "$VENDOR/android" && mkdir -p "$VENDOR/android/src/main"
            cp -R "$ROOT/integrations/android/zuri/src/main/java" "$ROOT/integrations/android/zuri/src/main/cpp" "$VENDOR/android/src/main/"
            cp -R "$ROOT/integrations/android/zuri/libs" "$VENDOR/android/"
            ;;
        *)
            echo "unknown platform '$platform' (apple or android)" >&2
            exit 1
            ;;
    esac
done
