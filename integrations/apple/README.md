# Zuri for Swift

Play [Zuri](https://github.com/SeedeXR/zuri) interactive vector animations (`.zur` files) on iOS
and macOS: state machines, data binding, pointer input and events, in a SwiftUI view.

The package is a thin layer over the Zuri runtime (Rust, through its C API). The runtime draws
on the CPU into a `CGImage` each frame.

## Install

Requires iOS 16 or macOS 13, and Swift 5.9. The runtime library is not in the repository: build
it once on a Mac with Xcode and Rust, then add the package (`integrations/apple`) to your
project as a local package (Xcode: File > Add Package Dependencies > Add Local).

```sh
rustup target add x86_64-apple-darwin aarch64-apple-ios aarch64-apple-ios-sim x86_64-apple-ios
bash scripts/build-apple.sh     # writes integrations/apple/ZuriC.xcframework
```

## Quick start

```swift
import SwiftUI
import Zuri

struct ButtonView: View {
    // Made once and kept: an instance made again when SwiftUI rebuilds the view would start over.
    @State private var button: ZuriInstance?

    var body: some View {
        Group {
            if let button {
                ZuriView(button) { event in print("event:", event) }
            }
        }
        .frame(width: 320, height: 160)
        .task {
            let url = Bundle.main.url(forResource: "button", withExtension: "zur")!
            button = try? ZuriInstance(file: ZuriFile(data: Data(contentsOf: url)))
        }
    }
}
```

`ZuriView` advances the instance every display frame, draws it at the screen's pixels where
something changed (so leave `advance` to the view: it says so once), and passes touches (and on macOS the mouse, hover included) to its state machine. A touch that
ends, or that the system takes away (a scroll view around it), leaves the scene. In a list that
scrolls, a drag over a scene that scrolls itself (`canScroll`) is the scene's; over any other it
is the list's, and nothing in the scene is clicked. Events fired
while it plays reach `onEvent` after the frame is drawn.

## API overview

- `ZuriFile(data:)` loads a `.zur` file and decodes its images (ImageIO); `artboards` lists its
  artboards. A load that fails throws a `ZuriError` that says why.
- `ZuriInstance(file:artboard:)` plays an artboard (its first state machine, or failing that
  its first animation). `animations`, `stateMachines`, `play(animation:)`,
  `play(stateMachine:)`, `advance(_:)`.
- View-model properties by name or path (`"card/title"`): `set(_:number:)`, `set(_:bool:)`,
  `set(_:string:)`, `set(_:color:)` (0xAARRGGBB), `fire(_:)`, `number(_:)`, `string(_:)`. Each
  setter returns false where there is no such property of that type.
- `pointer(_:x:y:)`, in pixels of the last render (y down); `setDragThreshold(_:)`, how far a
  press goes before it scrolls a Layout (the view sets it at each press); `canScroll`, whether a
  drag could scroll something of the scene; `pollEvents()`.
- `render(width:height:fit:alignment:)` returns the picture as a `CGImage` (premultiplied sRGB).

An instance is not thread-safe: use it from one thread (the main one, with a view).

## Limitations

- Drawn on the CPU; the engines' GPU compositor is not used here yet.
- No sounds, keys, text input, gamepads or scripts' messages through the Swift API yet (the C
  API has them).
- Tested on macOS here and on an iOS simulator in CI; not yet on an iPhone.

## Tests

```sh
bash scripts/verify-apple.sh
```

It builds the library, runs the tests on macOS (`swift test`), and on an iOS simulator where
the Mac has one (CI's does). The test scenes are built by `scripts/build-engine-scenes.sh`.
