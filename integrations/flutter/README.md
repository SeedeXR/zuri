# Zuri for Flutter

Play [Zuri](https://github.com/SeedeXR/zuri) interactive vector animations (`.zur` files) in
Flutter: state machines, data binding, pointer input and events, in a widget.

The plugin calls the Zuri runtime (Rust) through its C API with `dart:ffi`. The runtime draws on
the CPU each frame.

## Install

Android (API 24 or newer, 64-bit), iOS 16 and macOS 13. The runtime is not in the repository:
build it once for the platforms you ship (Rust, and the Android NDK or Xcode), then depend on the
plugin by path.

```sh
# Android: the Android library's archives, which the plugin links
rustup target add aarch64-linux-android x86_64-linux-android
bash scripts/build-android.sh
# iOS and macOS: the Swift package's XCFramework, copied into the plugin
rustup target add x86_64-apple-darwin aarch64-apple-ios aarch64-apple-ios-sim x86_64-apple-ios
bash scripts/build-apple.sh && cp -R integrations/apple/ZuriC.xcframework integrations/flutter/darwin/
```

```yaml
dependencies:
  zuri:
    path: <path to the repository>/integrations/flutter
```

Your app's `minSdk` must be 24 or more (`android/app/build.gradle`), and its iOS and macOS
deployment targets 16.0 and 13.0 (its `Podfile`s and Xcode projects). On iOS and macOS the
plugin sets your app's Strip Style to Non-Global Symbols: the package finds the runtime's
functions by name in the app.

## Quick start

```dart
final data = await rootBundle.load('assets/button.zur');
final button = ZuriInstance(await ZuriFile.load(data.buffer.asUint8List(data.offsetInBytes, data.lengthInBytes)));

SizedBox(width: 320, height: 160, child: ZuriWidget(button, onEvent: (name) => print(name)));
```

Make the instance once and keep it (in a `State`, say): one made again when a widget rebuilds
starts over. `example/lib/main.dart` is a whole app.

`ZuriWidget` advances the instance every frame, draws it at the screen's pixels, and passes a
pointer's press (one at a time) and a mouse's hover to its state machine. In a list that scrolls, a
drag over a scene that scrolls itself (`canScroll`) is the scene's; over any other it is the
list's, and the scene's press is taken back, so nothing in it is clicked.

## API overview

- `ZuriFile.load(bytes)` loads a `.zur` file and decodes its images (a `ZuriException` says why
  one does not load); `artboards`.
- `ZuriInstance(file, artboard: 0)` plays an artboard (its first state machine, or failing that
  its first animation): `animations`, `stateMachines`, `playAnimation`, `playStateMachine`,
  `advance(seconds)`.
- View-model properties by name or path (`"card/title"`): `setNumber`, `setBool`, `setString`,
  `setColor` (a `Color.value`), `fire`, `number` (null where there is none), `string`. Each
  setter returns false where there is no such property of that type.
- `pointer(kind, x, y)`, in pixels of the last render (y down); `setDragThreshold(pixels)`, how far
  a press goes before it scrolls a Layout (the widget sets it at each press); `pollEvents()`.
- `render(width, height, fit:, alignment:)`: premultiplied RGBA bytes.

Files and instances are freed when nothing reaches them, or at once with `dispose()`.

## Limitations

- Drawn on the CPU; the engines' GPU compositor is not used here yet.
- No sounds, keys, text input, gamepads or scripts' messages through the Dart API yet (the C
  API has them).

## Tests

```sh
bash scripts/verify-flutter.sh
```

It builds the runtime for your computer and runs `flutter test` with it (the Dart API and the
widget). CI also runs the example's integration test on an Android emulator.
