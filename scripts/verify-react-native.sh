#!/usr/bin/env bash
# The React Native package's gate (integrations/react-native), run in CI (the owner's choice: no
# Android SDK here; and no iOS simulator runtime): an example app made with React Native's
# template, the package installed into it from `npm pack` (as an app would have it), built in
# Release, run on the emulator or simulator that is up, where it taps the button by command and
# logs "ZURI_OK clicked" when the event comes back.
#
#   bash scripts/verify-react-native.sh android   (an emulator up; after build-android.sh)
#   bash scripts/verify-react-native.sh ios       (after build-apple.sh)
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
APP="$ROOT/target/rn-example"
platform="$1"
bash "$ROOT/scripts/build-react-native.sh" "$([ "$platform" = ios ] && echo apple || echo android)"
pack="$(cd "$ROOT/integrations/react-native" && npm pack --silent | tail -1)"
rm -rf "$APP"
npx --yes @react-native-community/cli@latest init ZuriExample --directory "$APP" --skip-git-init --install-pods false
cd "$APP"
npm install "$ROOT/integrations/react-native/$pack"
cp "$ROOT/integrations/react-native/example/App.tsx" App.tsx
echo "export default '$(base64 < "$ROOT/integrations/flutter/example/assets/button.zur" | tr -d '\n')';" > button.ts

# Waits up to 3 minutes for the line in a log file being written.
wait_for() {
    for _ in $(seq 180); do
        grep -q "ZURI_OK clicked" "$1" && { echo "OK (React Native on $platform: the button clicked)"; return 0; }
        sleep 1
    done
    echo "FAILED: no 'ZURI_OK clicked' in the app's log" >&2
    tail -40 "$1" >&2
    return 1
}

case "$platform" in
    android)
        (cd android && ./gradlew --quiet assembleRelease -PreactNativeArchitectures=x86_64)
        adb install -r android/app/build/outputs/apk/release/app-release.apk
        adb logcat -c
        adb logcat -v brief > "$APP/log.txt" &
        trap "kill $! 2>/dev/null || true" EXIT
        adb shell am start -n com.zuriexample/.MainActivity
        wait_for "$APP/log.txt"
        ;;
    ios)
        # (The package's runtime is built for iOS 16: the app raised to it.)
        perl -pi -e "s/^platform :ios, .*/platform :ios, '16.0'/" ios/Podfile
        perl -pi -e 's/IPHONEOS_DEPLOYMENT_TARGET = [0-9.]+;/IPHONEOS_DEPLOYMENT_TARGET = 16.0;/g' ios/ZuriExample.xcodeproj/project.pbxproj
        (cd ios && bundle install --quiet && bundle exec pod install)
        device=$(xcrun simctl list devices available | grep -m1 -oE 'iPhone[^(]*\([0-9A-F-]{36}\)' | grep -oE '[0-9A-F-]{36}')
        xcrun simctl boot "$device" || true
        xcodebuild -quiet -workspace ios/ZuriExample.xcworkspace -scheme ZuriExample -configuration Release -sdk iphonesimulator \
            -destination "id=$device" -derivedDataPath "$APP/build" build
        built="$APP/build/Build/Products/Release-iphonesimulator/ZuriExample.app"
        xcrun simctl install "$device" "$built"
        xcrun simctl spawn "$device" log stream --style compact --predicate 'eventMessage CONTAINS "ZURI_OK"' > "$APP/log.txt" &
        trap "kill $! 2>/dev/null || true" EXIT
        # (The stream a moment to begin: the app clicks as soon as it is up, and a line logged
        # before it listens is lost.)
        sleep 5
        xcrun simctl launch "$device" "$(/usr/libexec/PlistBuddy -c 'Print CFBundleIdentifier' "$built/Info.plist")"
        wait_for "$APP/log.txt"
        ;;
esac
