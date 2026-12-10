# Zuri for React Native

Play [Zuri](https://github.com/SeedeXR/zuri) interactive vector animations (`.zur` files) in
React Native: state machines, data binding, touch input and events, in a `<Zuri>` view.

It is a native view for the New Architecture (React Native 0.76 or newer; Fabric, by codegen)
over the Zuri libraries for [Swift](../apple/README.md) on iOS and [Android](../android/README.md).
No other dependency.

## Install

iOS 16 and Android 7.0 (API 24, 64-bit) or newer. The native libraries are not in the
repository: build them, copy them into the package, then install it into your app from a packed
tarball (it is not on npm yet).

```sh
bash scripts/build-apple.sh && bash scripts/build-android.sh    # see the Swift and Android READMEs
bash scripts/build-react-native.sh apple android                # into integrations/react-native/vendor
cd integrations/react-native && npm pack                        # seedexr-zuri-react-native-0.1.0.tgz
cd <your app> && npm install <path>/seedexr-zuri-react-native-0.1.0.tgz
```

Raise your app's iOS deployment target to 16.0 (`ios/Podfile` and the Xcode project), then
`pod install`.

## Quick start

```tsx
import { Zuri, type ZuriHandle } from '@seedexr/zuri-react-native';

const ref = useRef<ZuriHandle>(null);
<Zuri ref={ref} base64={buttonBase64} style={{ width: 320, height: 160 }} onEvent={(name) => console.log(name)} />;
// later: ref.current?.setNumber('clicks', 0)
```

`base64` is the `.zur` file's bytes (read with a file system library, or fetched from where
you keep it). The view advances the scene every frame, draws it at the screen's pixels, and
passes touches to its state machine.

## API overview

- Props: `base64`, `artboard` (0 by default), `fit` (`'contain'`, `'cover'`, `'fill'`, `'none'`,
  `'width'`, `'height'`, `'scaleDown'`), `alignment` (`'center'`, `'topLeft'`, ...), `onEvent`.
- A ref's methods: `fire(name)`, `setNumber`, `setBool`, `setString`, `setColor(name, 0xAARRGGBB)`
  for view-model properties by name or path (`"card/title"`); `pointer(kind, x, y)` in the view's
  points, what a touch does (for tests and remote controls).

## Limitations

- The New Architecture alone (the old bridge is not supported).
- Drawn on the CPU, as the Swift and Android libraries draw.
- No property values read back, nor sounds, keys or text input, through the component yet.

## Tests

CI runs `scripts/verify-react-native.sh android` and `ios`: an app made from React Native's
template with the package from `npm pack`, built in Release and run on an emulator and a
simulator, where it taps the button by command and waits for its event in the log.
