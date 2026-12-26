# Zuri for Android

Play [Zuri](https://github.com/SeedeXR/zuri) interactive vector animations (`.zur` files) on
Android: state machines, data binding, touch input and events, in a View.

The library is a thin Java layer over the Zuri runtime (Rust, through its C API and a small JNI
shim). The runtime draws on the CPU into a Bitmap each frame. Java, so Kotlin uses it as it is.

## Install

Requires Android 7.0 (API 24) or newer, 64-bit (arm64-v8a, and x86_64 for the emulator). The
runtime archives are not in the repository: build them once with the Android NDK and Rust, then
include the library (`integrations/android/zuri`) in your Gradle build.

```sh
rustup target add aarch64-linux-android x86_64-linux-android
bash scripts/build-android.sh   # with the NDK zuri/build.gradle names; writes zuri/libs
```

In your `settings.gradle`:

```groovy
include ':zuri'
project(':zuri').projectDir = file('<path to the repository>/integrations/android/zuri')
```

and `implementation project(':zuri')` in your app's dependencies.

## Quick start

```java
byte[] bytes = /* the .zur file, from your assets */;
ZuriInstance button = new ZuriInstance(ZuriImages.decode(new ZuriFile(bytes)), 0);

ZuriView view = new ZuriView(context);
view.setInstance(button);
view.setListener(name -> Log.i("zuri", "event: " + name));
```

`ZuriView` advances the instance every display frame, draws it at the view's pixels, and passes
touches (and a mouse's hover) to its state machine. A touch that ends or is cancelled leaves the
scene. In a list that scrolls, a drag over a scene that scrolls itself (`canScroll()`) is the
scene's; over any other it is the list's, and nothing in the scene is clicked. Keep the instance (and its file) for as long as the view shows it, and close them after.

## API overview

- `new ZuriFile(byte[])` loads a `.zur` file (a `ZuriException` says why one does not load);
  `ZuriImages.decode(file)` decodes its images with BitmapFactory; `artboards()`.
- `new ZuriInstance(file, artboard)` plays an artboard (its first state machine, or failing
  that its first animation): `animations()`, `stateMachines()`, `playAnimation`,
  `playStateMachine`, `advance(seconds)`.
- View-model properties by name or path (`"card/title"`): `setNumber`, `setBool`, `setString`,
  `setColor` (an Android color int), `fire`, `number` (null where there is none), `string`.
  Each setter returns false where there is no such property of that type.
- `pointer(kind, x, y)`, in pixels of the last render (y down); `setDragThreshold(pixels)`, how far
  a press goes before it scrolls a Layout (the view sets it at each press); `canScroll()`, whether
  a drag could scroll something of the scene; `pollEvents()`.
- `render(byte[] rgba, width, height, fit)`: premultiplied RGBA, an ARGB_8888 Bitmap's bytes.

An instance is not thread-safe: use it from one thread (the UI one, with a view).

## Limitations

- Drawn on the CPU; the engines' GPU compositor is not used here yet.
- No sounds, keys, text input, gamepads or scripts' messages through the Java API yet (the C
  API has them). No 32-bit ARM build.
- Tested on an emulator in CI; not yet on a phone.

## Tests

```sh
bash scripts/verify-android.sh
```

It builds the JNI shim for your computer and runs the Java layer's tests on its JVM (no Android
SDK needed). CI also builds the library with the NDK and runs `src/androidTest` on an emulator.
