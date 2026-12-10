#!/usr/bin/env bash
# The Flutter plugin's gate (integrations/flutter), the part that needs no device: the runtime
# built for this host as a shared library, then `flutter analyze` and `flutter test` with it
# (ZURI_LIBRARY): the Dart API and the widget. Needs Flutter: run in CI (the owner's choice, no
# Flutter on the Mac), where the job `flutter` also runs the example's integration test on an
# Android emulator (the packaging).
#
#   bash scripts/verify-flutter.sh
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"
cargo build -q -p zuri-ffi --release --features scripting,shaping,flac
case "$(uname -s)" in
    Darwin) lib=libzuri.dylib ;;
    Linux) lib=libzuri.so ;;
    *) lib=zuri.dll ;;
esac
cd integrations/flutter
flutter pub get
flutter analyze
ZURI_LIBRARY="$ROOT/target/release/$lib" flutter test
echo "OK (Flutter: the Dart API and the widget on the host)"
