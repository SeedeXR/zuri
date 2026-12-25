# Changelog

All notable changes to this package are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the package uses
[Semantic Versioning](https://semver.org/).

## [Unreleased]

### Added

- `ZuriCompositor`: draws a frame recorded as a stream (`ZuriInstance.Record`) into a `RenderTexture` on the GPU, with the runtime's own shader (`Resources/ZuriCompositor.shader`), within 2 levels of the CPU's `Render`; premultiplied or straight, into a UNorm or sRGB target. Metal for now.
- Shader paints: the importer makes a Unity shader of each shader asset's HLSL (`ZuriFile.ShaderCount`, `ShaderId`, `GetShaderHlsl`), and the player draws them: read back for the CPU's frame, a frame late, or into textures the GPU's compositor reads (`ZuriCompositor.Draw`'s `shaders`). `ZuriInstance.ShaderRequestCount`, `GetShaderRequest`, `SetShaderTexture`, `SetShaderDrawn` for drawing them yourself. Needs files built with `zuri build` since 2026-12-09 (their HLSL has its values as a loose array).
- `ZuriPlayer`'s **Gpu**: draws on the GPU where `ZuriCompositor.Supported` (a `RenderTexture`, sRGB in a Linear project); the CPU elsewhere.
- An event's sound at its `pitch`, over and over (`loop`), or stopped by an event that `stops` it: `ZuriInstance.GetEventSoundHow`; what plays over and over stops while `Muted` (the Inspector's box too) and plays again when unmuted.
- FLAC sounds, decoded at once by Zuri's library (`ZuriFile.TryDecodeFlac`).
- Sounds in MP3 and Ogg Vorbis, decoded by Unity in the background (`ZuriAsset.PrepareSounds`, which a player calls as it starts in play mode; `ZuriWav.Compressed`). The package now depends on `com.unity.modules.unitywebrequestaudio`.

### Fixed

- The script settings (**Scripts**, **Trusted Script Keys** and the limits) are the importer's, kept in the `.zur.meta`: on the imported asset they could not be changed, and an import would have lost them.
- `ZuriInstance.SetShaderTexture` refuses a size whose bytes do not fit 32 bits, and `TypeText` no longer keeps every text typed.

### Changed

- `ZuriPlayer.Texture` is a `Texture` (a `Texture2D` the CPU renders, or a `RenderTexture` the GPU draws), and `ZuriPointerSurface.ShowTexture` takes one: code that took it as a `Texture2D` casts it.
- Each sound of an event plays on an `AudioSource` of its own beside the player's `AudioSource`, set as it is when the sound starts (where it is, how loud, its mixer group and distances), so that an event can stop it; before, `PlayOneShot` on that source.
- `ZuriInstance.TryGetEventSound` is true for an event that stops its sound too: `GetEventSoundHow` says which (code that plays every sound it reports would play the sound such an event stops).

## [0.1.0] - 2026-11-15

### Added

- Bindings for the Zuri C API (ABI version 1) and the engine-independent wrappers `ZuriFile` and `ZuriInstance`.
- `.zur` importer producing `ZuriAsset`s with a thumbnail.
- `ZuriPlayer`: plays an artboard into a `Texture2D`, skipping the render while nothing changes.
- `ZuriRawImage` (uGUI) and `ZuriQuad` (world space): display and pointer input.
- Inspector for `ZuriPlayer` with artboard, state machine and animation dropdowns and live view-model controls.
- Key input: `ZuriInstance.Key` and `ZuriPlayer.Key` feed keyDown / keyUp listeners, and `ZuriPlayer.KeyName` names a `KeyCode` the way the runtime expects. Keys are not forwarded automatically.
- Enum view-model properties: `ZuriPropertyType.Enum` and `ZuriProperty.Options`; set and read by position with the number accessors or by name with the string accessors.
- Sounds: an event that names an `AudioAsset` plays it through the player's `AudioSource` (uncompressed WAV only); `ZuriPlayer.Muted`, `ZuriPlayer.AudioSource`, `ZuriAsset.GetSound`, `ZuriFile.SoundId` / `GetEncodedSound`, `ZuriInstance.TryGetEventSound`.
- Events that open an address: `ZuriInstance.TryGetEventUrl`, and `ZuriPlayer.OpenUrls` (off unless set; http and https only).
- View-model paths: every property name can be a path into a nested artboard (`card/title`); `ZuriInstance.TryGetPropertyType`.
- `ZuriInstance.SetDragThreshold`: how many texture pixels a press may go along a Layout that scrolls before it is a scroll. `ZuriRawImage` and `ZuriQuad` set it at every press from the EventSystem's `pixelDragThreshold`.
- One pointer, one button: `ZuriInstance.Pointer` and `ZuriPlayer.Pointer` take the pointer's id and button and return whether the event was the scene's; the runtime follows the pointer that pressed, by its left button. `ZuriRawImage` and `ZuriQuad` pass them on, and end a press that came through them when they are disabled.
- Which nested artboard reported an event: `ZuriInstance.GetEventSource(index)` and, while `OnEvent` is raised, `ZuriPlayer.EventSource` (a path such as `rows/2`).
- `PropertiesIn("rows")` lists what every copy of a list has, with each type, also while the list is empty. A setter returns false for a nested property that the artboard around it binds `into` (it was written over at the next advance): set the outer property.
- The Zuri logo as the editor's icon for `ZuriPlayer`, `ZuriRawImage`, `ZuriQuad` and a `ZuriAsset` without a thumbnail of its own.
- Native plugin for macOS (universal: arm64 and x86_64).
- "Basic" sample: an interactive button and a looping animation.
