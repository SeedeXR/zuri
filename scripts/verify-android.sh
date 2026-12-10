#!/usr/bin/env bash
# The Android library's gate (integrations/android), the part that needs no Android SDK: its Java
# layer and JNI shim built for this host (macOS or Linux, with a JDK) and its tests run on the
# host's JVM (host-test/HostTest.java). The library itself and its emulator tests are built
# and run in CI (.github/workflows/ci.yml, job `android`): the owner's choice, no SDK here.
#
#   bash scripts/verify-android.sh
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"
OUT="$ROOT/target/android-host"
LIB="$ROOT/integrations/android/zuri/src/main"
# (The JDK's headers: macOS's /usr/bin/javac is a stub, java_home says where the JDK is.)
JDK="${JAVA_HOME:-$(/usr/libexec/java_home 2>/dev/null || dirname "$(dirname "$(readlink -f "$(command -v javac)")")")}"
rm -rf "$OUT" && mkdir -p "$OUT/classes"

# The runtime as the Android library has it (a static archive, the same features), then the shim
# linked with it, and the C++ library Luau needs.
cargo build -q -p zuri-ffi --release --features scripting,shaping,flac
case "$(uname -s)" in
    Darwin) shim="$OUT/libzuri_jni.dylib"; os=darwin; cxx=(-lc++ -framework CoreFoundation) ;;
    *) shim="$OUT/libzuri_jni.so"; os=linux; cxx=(-lstdc++ -lm -ldl -lpthread) ;;
esac
cc -shared -fPIC -O2 -Wall -Werror -I"$JDK/include" -I"$JDK/include/$os" -Icrates/zuri-ffi/include \
    "$LIB/cpp/zuri_jni.c" target/release/libzuri.a "${cxx[@]}" -o "$shim"

# The Java layer without its Android parts (the view, the image decoder), and the test.
# (A JDK's "restricted" loadLibrary is a JDK 22+ notice: Android has no such thing. Off where
# the JDK knows it, and native access let where it asks: CI's JDK 17 knows neither.)
lint=all native=()
if javac --help-lint 2>&1 | grep -q restricted; then lint=all,-restricted native=(--enable-native-access=ALL-UNNAMED); fi
javac -Werror -Xlint:$lint -d "$OUT/classes" "$LIB"/java/com/seedexr/zuri/{Native,ZuriException,ZuriFile,ZuriInstance}.java \
    integrations/android/host-test/HostTest.java
java ${native[@]+"${native[@]}"} -Djava.library.path="$OUT" -cp "$OUT/classes" HostTest integrations/android/zuri/src/androidTest/assets
