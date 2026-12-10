#!/usr/bin/env bash
# Makes the Flutter example's platform folders (not kept: `flutter create` writes them) for the
# platforms given, raised to what the plugin needs: Android minSdk 24, iOS 16.0, macOS 13.0.
#
#   bash scripts/flutter-example.sh android
#   bash scripts/flutter-example.sh ios,macos
set -euo pipefail
cd "$(dirname "$0")/../integrations/flutter/example"
flutter create --platforms="$1" --project-name zuri_example . > /dev/null
# (GNU sed in CI's Linux, BSD sed on its Macs: perl edits in place on both.)
for f in android/app/build.gradle*; do
    [ -f "$f" ] || continue
    perl -pi -e 's/minSdk = flutter\.minSdkVersion/minSdk = 24/; s/minSdkVersion flutter\.minSdkVersion/minSdkVersion 24/' "$f"
    grep -q 'minSdk.* 24' "$f"
done
if [ -d ios ]; then
    perl -pi -e "s/^#? *platform :ios, '[0-9.]+'/platform :ios, '16.0'/" ios/Podfile
    perl -pi -e 's/IPHONEOS_DEPLOYMENT_TARGET = [0-9.]+;/IPHONEOS_DEPLOYMENT_TARGET = 16.0;/g' ios/Runner.xcodeproj/project.pbxproj
    grep -q "^platform :ios, '16.0'" ios/Podfile
fi
if [ -d macos ]; then
    perl -pi -e "s/^#? *platform :osx, '[0-9.]+'/platform :osx, '13.0'/" macos/Podfile
    perl -pi -e 's/MACOSX_DEPLOYMENT_TARGET = [0-9.]+;/MACOSX_DEPLOYMENT_TARGET = 13.0;/g' macos/Runner.xcodeproj/project.pbxproj
    grep -q "^platform :osx, '13.0'" macos/Podfile
fi
