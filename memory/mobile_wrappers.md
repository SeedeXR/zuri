# Mobile wrappers (Milestone 3): the plan

The owner's order (2026-12-10): mobile wrappers, then the importers. Where: **Android, Flutter and
React Native's Android side in CI only** (the owner's choice: the disk was 97 % full, the Android
SDK, NDK, an emulator image and Flutter would have taken 10 to 13 GB). Nothing of those is
installed here. **iOS: built here, its simulator tests in CI** (this Mac has Xcode 27.2 but no
simulator runtime, another 7 to 8 GB: the same reasoning; the owner was told). The Swift package's
tests run here on macOS (`swift test`).

## Decisions

- **One surface: the C ABI** (`crates/zuri-ffi/include/zuri.h`), as the engines have it. Each
  wrapper is a thin layer of its language over it; no second Rust API (no `jni` crate, no
  `uniffi`): what a wrapper needs that the ABI lacks goes into the ABI, for every host.
- **Libraries built by scripts, never committed** (as the engines'): `scripts/build-apple.sh`
  makes `integrations/apple/ZuriC.xcframework` (static: macOS and the iOS simulator each arm64 +
  x86_64, iOS arm64; built for macOS 13 and iOS 16, `MACOSX_DEPLOYMENT_TARGET` and
  `IPHONEOS_DEPLOYMENT_TARGET`, which Luau's C++ needs too); Android's `.so`s by `cargo ndk` in CI.
- **Features as the engines'**: `scripting,shaping,flac` (Luau links libc++, which iOS and the
  NDK have). Sizes measured per platform at each stage.
- **Drawing: the CPU's render into the platform's image first** (CGImage, Bitmap), as the Unity
  and Unreal players began; the GPU compositor on Metal / GLES / Vulkan is a later stage, after
  the wrappers exist (`ponytail:` note where the image is made).
- **Tests**: each wrapper has its own, run by a script and in CI: the file loads, an artboard
  renders the pixels the CPU does, a state machine plays, a pointer press fires its event, a
  property set changes the picture: the engines' first tests again.

## Stages

1. **Apple (Swift)**: `integrations/apple`: a Swift package `Zuri` (iOS 16, macOS 13): `ZuriFile`,
   `ZuriInstance`, `ZuriView` (SwiftUI, both systems: a timeline that advances and draws the
   render's CGImage; pointer by a drag gesture). Tests: `swift test` on macOS (here and in CI's
   macOS job), `xcodebuild test` on an iOS simulator (CI's macOS job alone).
2. **Android (Java)**: `integrations/android`: a Gradle library (AAR): a C JNI shim over the C
   ABI (CMake, the NDK), `ZuriFile`, `ZuriInstance`, `ZuriView` (a View drawing a Bitmap). Java,
   not Kotlin: Kotlin uses it as it is, and the Java layer and shim are then tested on any host's
   JVM (`scripts/verify-android.sh`, no SDK), the rest instrumented on an emulator in CI.
3. **Flutter**: `integrations/flutter`: a plugin over `dart:ffi` (the C ABI straight), a
   `ZuriWidget`; Android packaging (a `libzuri.so` per ABI linked whole from stage 2's archives).
   Tests: `flutter test` on Linux in CI against the host's `libzuri.so`; an example app's
   integration test on the emulator (the packaging). **3b**: iOS and macOS packaging (the
   XCFramework is static: the plugin must keep the symbols `DynamicLibrary.process()` looks up,
   which the linker drops unreferenced); an integration test on the simulator.
4. **React Native** (the owner's choice, 2026-12-10: bare, the New Architecture, no Expo):
   `integrations/react-native`: a Fabric view `ZuriView` by codegen (props: the file's bytes in
   base64, the artboard, fit, alignment; an event `onZuriEvent`; commands to set properties and
   fire triggers), over stage 1 (iOS: the Swift package's sources and XCFramework in the pod, an
   Objective-C++ component view hosting a Swift view) and stage 2 (Android: the Java library's
   sources and JNI shim in the library's Gradle build, a ViewManager). Tests: an example app
   (React Native's template, the package from `npm pack`) built in Release for Android and iOS in
   CI and run on the emulator and simulator, where it taps the button by command and logs what it
   heard (`scripts/verify-react-native.sh`). (No Jest test: that run covers the JS.)

## Status

- Stage 1 (done 2026-12-10): `integrations/apple` (`Zuri.swift`, `ZuriView.swift`, 7 tests),
  `scripts/build-apple.sh` (5 slices; deployment targets set: without them Luau's C++ was built
  for the building Mac's macOS 27.2), `scripts/verify-apple.sh`, CI job `apple` (the simulator
  run there). Images: ImageIO draws premultiplied only, the ABI takes straight: unpremultiplied
  with vImage (`testATranslucentImageIsPremultipliedOnce`). The view's press: `@GestureState`
  resets when the system takes the touch away (no onEnded): a press still open leaves; on iOS
  an up is followed by an exit (no hover). Sizes: iOS 11.9 MB static archive (arm64), simulator
  and macOS 23.6 / 23.9 MB (two architectures each), before an app's linker strips them.
- Stage 2 (done 2026-12-10: CI's first run built it and passed, the host test and 3 tests on an
  emulator, API 34; archives 18.3 MB arm64-v8a, 18.3 MB x86_64):
  `integrations/android` (`Native`, `ZuriFile`, `ZuriInstance`, `ZuriImages`, `ZuriView`,
  `zuri_jni.c`, CMake, Gradle: AGP 8.7.3, Gradle 8.11.1, compileSdk 35, minSdk 24, NDK
  27.0.12077973 pinned in `zuri/build.gradle` and read by `scripts/build-android.sh`; arm64-v8a
  and x86_64; `c++_static`; 16 KB pages). `host-test/HostTest.java` on this Mac's JDK 25 (and
  CI's 17). CI job `android`: host test, NDK installed, archives, emulator API 34 x86_64,
  `connectedDebugAndroidTest`. On review: `setImage` sizes checked in 64 bits (the old 32-bit
  check let 65536 x 16384 wrap to 0: a SIGSEGV, the host test has it); events polled with no
  listener; frames only while seen (`onVisibilityAggregated`); the press follows its finger.
- Stage 3 (done 2026-12-10, main eec45a9: CI's `flutter` and `flutter-apple` green: 8 host
  tests, the example's integration test on an Android emulator, on macOS with static pods, on an
  iOS simulator, and a macOS release build keeping the names):
  `integrations/flutter` (`lib/zuri.dart`, `lib/src/bindings.dart`, `lib/src/widget.dart`;
  Android packaging: `src/CMakeLists.txt` links the Android library's archive whole into
  libzuri.so), `test/zuri_test.dart` (host, `ZURI_LIBRARY`), `example/` (its `android/` made
  by `flutter create` in CI, minSdk raised to 24) with an integration test on the emulator;
  `scripts/verify-flutter.sh`. One question the host test settles: that `decodeImageFromPixels`
  takes premultiplied pixels (the widget gives them so). On review: the Ticker was a lazy
  `late final` (never started: started in `initState` now); a mouse dragged out leaves the
  press; a hover is left on a new instance or dispose; asset bytes read by offset and length.
  CI's first runs: `material.dart` is deprecated in current Flutter (the example uses widgets
  alone); the widget test read the picture before its decode finished (its frames reordered).
  7 of the 8 host tests passed on the first run, the premultiplied question among them: Flutter's
  `decodeImageFromPixels` takes premultiplied pixels.
- Stage 3b (written 2026-12-10, CI's job `flutter-apple` its first run): `darwin/` (one folder
  for iOS and macOS): `zuri.podspec` vendors ZuriC.xcframework (copied from integrations/apple);
  the app's link keeps every function the package looks up (`-Wl,-u,_name`, read by the podspec
  from the Dart lookups), and the app's Strip Style is non-global, so `DynamicLibrary.process()`
  finds them in a release build too: checked here (an executable with `-dead_strip`, then
  `strip -x`: 3 of 3 found with the flags, 0 without). (A C file referring to them, the first
  try, worked in a framework pod alone: in a static pod's archive nothing refers to it, and CI's
  macOS run with static pods failed so.) The runtime archive is `libzuri_runtime.a` (the pod's
  own is `libzuri.a`: linked statically one hid the other). `scripts/flutter-example.sh` makes and patches
  the example's platform folders (minSdk 24, iOS 16, macOS 13). CI: macOS with static pods, the
  iOS simulator with Flutter's frameworks.
- Stage 4 (done 2026-12-10, main d6fa590: "the button clicked" on an Android emulator and an iOS
  simulator, Release builds of React Native's template app; three CI runs: ReactPackage's raw
  list, fbjni asking compileSdk 36 (the app's taken now), and Macs cancelled while waiting: the
  Apple jobs made one, `apple`): `integrations/react-native` (codegen spec, `<Zuri>`, iOS: `ZuriRNView.swift` hosting the
  Swift package's view and `ZuriViewComponentView.mm`; Android: `ZuriViewManager`, `ZuriPackage`;
  podspec; Gradle), `scripts/build-react-native.sh` (vendor/: a package from npm has nothing
  outside itself; the Swift copies without `import ZuriC`, zuri.h a header of the pod's own),
  `scripts/verify-react-native.sh` (the template's app, the package from `npm pack`, Release,
  "ZURI_OK clicked" logged as an error: Release drops less). On review: values from plain JS
  defaulted (Swift traps on a negative; the Swift package's artboard guarded too); a recycled
  view lets its scene go; a failed Android load closes its file and is not retried; the safe
  area ignored; the Swift header imported for framework pods too.
