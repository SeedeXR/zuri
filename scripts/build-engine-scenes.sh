#!/usr/bin/env bash
# The .zur files the Unity package, the Unreal plugin and the Swift, Android and Flutter libraries
# ship and test with. They are compiled from the examples and the fixtures, and tracked all the
# same: a package has to come with its sample, and a plugin's tests with their scenes. So they are
# made here and nowhere else:
#
#   bash scripts/build-engine-scenes.sh           # compile each into its place
#   bash scripts/build-engine-scenes.sh --check   # fail if one is not what its source compiles to
#
# (scripts/verify.sh runs the check; the two engines' build scripts run the first.)
set -euo pipefail
cd "$(dirname "$0")/.."

unity=integrations/unity
unreal=integrations/unreal
# source, then where it goes.
scenes=(
  "examples/button.json $unity/Samples~/Basic/button.zur"
  "examples/hello.json $unity/Samples~/Basic/hello.zur"
  "examples/button.json $unity/Tests/Editor/button.zur"
  "$unity/Tests~/Fixtures/image.json $unity/Tests/Editor/image.zur"
  "$unity/Tests~/Fixtures/enum.json $unity/Tests/Editor/enum.zur"
  "examples/sound.json $unity/Tests/Editor/sound.zur"
  "$unity/Tests~/Fixtures/sounds.json $unity/Tests/Editor/sounds.zur"
  "$unreal/fixtures/scroll.json $unity/Tests/Editor/scroll.zur"
  "$unreal/fixtures/script.json $unity/Tests/Editor/script.zur"
  "$unreal/fixtures/focus.json $unity/Tests/Editor/focus.zur"
  "$unreal/fixtures/typing.json $unity/Tests/Editor/typing.zur"
  "examples/gamepad.json $unity/Tests/Editor/gamepad.zur"
  "$unity/Tests~/Fixtures/hum.json $unity/Tests/Editor/hum.zur"
  "$unity/Tests~/Fixtures/flac.json $unity/Tests/Editor/flac.zur"
  "$unity/Tests~/Fixtures/composite.json $unity/Tests/Editor/composite.zur"
  "examples/model.json $unity/Tests/Editor/model.zur"
  "$unity/Tests~/Fixtures/shader.json $unity/Tests/Editor/shader.zur"
  "examples/button.json $unreal/Zuri/Resources/button.zur"
  "examples/sound.json $unreal/Zuri/Resources/sound.zur"
  "$unity/Tests~/Fixtures/sounds.json $unreal/Zuri/Resources/sounds.zur"
  "$unreal/fixtures/image.json $unreal/Zuri/Resources/image.zur"
  "$unity/Tests~/Fixtures/composite.json $unreal/Zuri/Resources/composite.zur"
  "examples/model.json $unreal/Zuri/Resources/model.zur"
  "examples/button.json integrations/apple/Tests/ZuriTests/Fixtures/button.zur"
  "$unity/Tests~/Fixtures/image.json integrations/apple/Tests/ZuriTests/Fixtures/image.zur"
  "integrations/apple/fixtures/translucent.json integrations/apple/Tests/ZuriTests/Fixtures/translucent.zur"
  "examples/button.json integrations/android/zuri/src/androidTest/assets/button.zur"
  "$unity/Tests~/Fixtures/image.json integrations/android/zuri/src/androidTest/assets/image.zur"
  "integrations/apple/fixtures/translucent.json integrations/android/zuri/src/androidTest/assets/translucent.zur"
  "examples/button.json integrations/flutter/test/fixtures/button.zur"
  "$unity/Tests~/Fixtures/image.json integrations/flutter/test/fixtures/image.zur"
  "integrations/apple/fixtures/translucent.json integrations/flutter/test/fixtures/translucent.zur"
  "$unreal/fixtures/scroll.json integrations/apple/Tests/ZuriTests/Fixtures/scroll.zur"
  "$unreal/fixtures/scroll.json integrations/android/zuri/src/androidTest/assets/scroll.zur"
  "$unreal/fixtures/scroll.json integrations/flutter/test/fixtures/scroll.zur"
  "examples/button.json integrations/flutter/example/assets/button.zur"
  "$unity/Tests~/Fixtures/shader.json $unreal/Zuri/Resources/shader.zur"
  "$unreal/fixtures/enum.json $unreal/Zuri/Resources/enum.zur"
  "$unreal/fixtures/keys.json $unreal/Zuri/Resources/keys.zur"
  "$unreal/fixtures/scroll.json $unreal/Zuri/Resources/scroll.zur"
  "$unreal/fixtures/script.json $unreal/Zuri/Resources/script.zur"
  "$unreal/fixtures/focus.json $unreal/Zuri/Resources/focus.zur"
  "$unreal/fixtures/typing.json $unreal/Zuri/Resources/typing.zur"
  "examples/gamepad.json $unreal/Zuri/Resources/gamepad.zur"
  "$unity/Tests~/Fixtures/hum.json $unreal/Zuri/Resources/hum.zur"
)

cargo build -q -p zuri-cli --release
mkdir -p target/scratch
stale=0
for scene in "${scenes[@]}"; do
  read -r from to <<<"$scene"
  if [[ "${1:-}" == --check ]]; then
    target/release/zuri build "$from" -o target/scratch/scene.zur >/dev/null
    cmp -s target/scratch/scene.zur "$to" || { echo "$to is not what $from compiles to"; stale=1; }
  else
    mkdir -p "$(dirname "$to")"
    target/release/zuri build "$from" -o "$to"
  fi
done
[[ $stale == 0 ]] || { echo "Run: bash scripts/build-engine-scenes.sh"; exit 1; }
