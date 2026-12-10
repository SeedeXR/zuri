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
# (Each function the package looks up is one iOS and macOS keep, and only those: see
# darwin/Classes/zuri_keep.c.)
diff <(grep -oh "'zuri_[a-z_]*'" lib/src/bindings.dart lib/zuri.dart | tr -d "'" | sort -u) \
    <(grep -o '^KEEP(zuri_[a-z_]*)' darwin/Classes/zuri_keep.c | cut -d'(' -f2 | tr -d ')' | sort -u) \
    || { echo "darwin/Classes/zuri_keep.c does not keep what the package looks up" >&2; exit 1; }
flutter pub get
flutter analyze
ZURI_LIBRARY="$ROOT/target/release/$lib" flutter test
echo "OK (Flutter: the Dart API and the widget on the host)"
