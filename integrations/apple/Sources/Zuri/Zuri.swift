import Accelerate
import CoreGraphics
import Foundation
import ImageIO
import ZuriC

/// What the runtime said went wrong (`zuri_last_error`).
public struct ZuriError: Error, CustomStringConvertible {
    public let description: String

    static func last(_ what: String) -> ZuriError {
        ZuriError(description: "\(what): \(text { zuri_last_error($0, $1) })")
    }
}

/// A string the C ABI writes out: measured first (its full length returned), then read; no terminator.
func text(_ read: (UnsafeMutablePointer<CChar>?, Int) -> Int) -> String {
    let count = read(nil, 0)
    return String(unsafeUninitializedCapacity: count) { bytes in
        bytes.withMemoryRebound(to: CChar.self) { min(read($0.baseAddress, $0.count), $0.count) }
    }
}

/// A string passed in: UTF-8 bytes and their length.
func with<R>(_ string: String, _ body: (UnsafePointer<CChar>?, Int) -> R) -> R {
    var string = string
    return string.withUTF8 { bytes in bytes.withMemoryRebound(to: CChar.self) { body($0.baseAddress, $0.count) } }
}

/// How the artboard is scaled into the picture (`ZURI_FIT_*`).
public enum ZuriFit: UInt32, Sendable {
    case contain = 0, cover, fill, none, width, height, scaleDown
}

/// Where the artboard sits in the room left over (`ZURI_ALIGN_*`).
public enum ZuriAlignment: UInt32, Sendable {
    case center = 0, topLeft, topCenter, topRight, centerLeft, centerRight, bottomLeft, bottomCenter, bottomRight
}

/// A pointer's event (`ZURI_POINTER_*`), at a place in pixels of the last render.
public enum ZuriPointer: UInt32, Sendable {
    case move = 0, down, up, exit
}

/// A loaded `.zur` file. Its images are decoded on load (ImageIO); an instance keeps its file.
public final class ZuriFile {
    let handle: OpaquePointer

    /// Loads a `.zur` file's bytes.
    public init(data: Data) throws {
        guard let handle = data.withUnsafeBytes({ zuri_file_load($0.baseAddress?.assumingMemoryBound(to: UInt8.self), $0.count) }) else {
            throw ZuriError.last("cannot load the file")
        }
        self.handle = handle
        for index in 0..<zuri_file_image_count(handle) {
            decode(zuri_file_image_id(handle, index))
        }
    }

    deinit { zuri_file_free(handle) }

    /// Its artboards' names, in order.
    public var artboards: [String] {
        (0..<zuri_file_artboard_count(handle)).map { index in text { zuri_file_artboard_name(handle, index, $0, $1) } }
    }

    /// An image asset's bytes decoded and handed back, straight RGBA8 rows from the top (the
    /// runtime premultiplies them); one that does not decode stays undrawn, as on every host.
    private func decode(_ id: UInt32) {
        var length = 0
        guard let bytes = zuri_file_image_bytes(handle, id, &length),
              let source = CGImageSourceCreateWithData(Data(bytes: bytes, count: length) as CFData, nil),
              let image = CGImageSourceCreateImageAtIndex(source, 0, nil) else { return }
        let (width, height) = (image.width, image.height)
        var pixels = [UInt8](repeating: 0, count: width * height * 4)
        let drawn = pixels.withUnsafeMutableBytes { buffer -> Bool in
            guard let context = CGContext(data: buffer.baseAddress, width: width, height: height, bitsPerComponent: 8, bytesPerRow: width * 4,
                                          space: CGColorSpace(name: CGColorSpace.sRGB)!, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else { return false }
            context.draw(image, in: CGRect(x: 0, y: 0, width: width, height: height))
            // (CoreGraphics draws only premultiplied: undone, in place.)
            var rgba = vImage_Buffer(data: buffer.baseAddress, height: vImagePixelCount(height), width: vImagePixelCount(width), rowBytes: width * 4)
            return vImageUnpremultiplyData_RGBA8888(&rgba, &rgba, vImage_Flags(kvImageNoFlags)) == kvImageNoError
        }
        if drawn {
            _ = zuri_file_set_image(handle, id, UInt32(width), UInt32(height), pixels)
        }
    }
}

/// A playing artboard: animations or state machines, view-model properties, pointer input,
/// events, and its picture. Not thread-safe: use it from one thread (the main one, for a view).
public final class ZuriInstance {
    let handle: OpaquePointer
    /// The file it plays (kept: the instance reads it).
    public let file: ZuriFile

    /// An instance of the artboard at `artboard`, playing what the file says plays first.
    public init(file: ZuriFile, artboard: Int = 0) throws {
        guard artboard >= 0, let handle = zuri_instance_new(file.handle, UInt32(artboard)) else {
            throw ZuriError.last("cannot make artboard \(artboard)")
        }
        self.handle = handle
        self.file = file
        zuri_instance_autoplay(handle)
    }

    deinit { zuri_instance_free(handle) }

    /// The artboard's size.
    public var size: CGSize { CGSize(width: CGFloat(zuri_instance_width(handle)), height: CGFloat(zuri_instance_height(handle))) }

    public var animations: [String] {
        (0..<zuri_instance_animation_count(handle)).map { index in text { zuri_instance_animation_name(handle, index, $0, $1) } }
    }

    public var stateMachines: [String] {
        (0..<zuri_instance_state_machine_count(handle)).map { index in text { zuri_instance_state_machine_name(handle, index, $0, $1) } }
    }

    /// Plays the animation or the state machine of that name instead; false where there is none.
    @discardableResult public func play(animation name: String) -> Bool {
        animations.firstIndex(of: name).map { zuri_instance_play_animation(handle, UInt32($0)) } ?? false
    }

    @discardableResult public func play(stateMachine name: String) -> Bool {
        stateMachines.firstIndex(of: name).map { zuri_instance_play_state_machine(handle, UInt32($0)) } ?? false
    }

    /// Moves it on by `seconds`; whether the picture changed.
    @discardableResult public func advance(_ seconds: Double) -> Bool { zuri_instance_advance(handle, Float(seconds)) }

    // View-model properties, by name or path ("card/title"): false where there is none of that type.
    @discardableResult public func set(_ name: String, number: Float) -> Bool { with(name) { zuri_instance_set_number(handle, $0, $1, number) } }
    @discardableResult public func set(_ name: String, bool: Bool) -> Bool { set(name, number: bool ? 1 : 0) }
    @discardableResult public func set(_ name: String, string: String) -> Bool {
        with(name) { n, nl in with(string) { zuri_instance_set_string(handle, n, nl, $0, $1) } }
    }
    /// A color as 0xAARRGGBB.
    @discardableResult public func set(_ name: String, color: UInt32) -> Bool { with(name) { zuri_instance_set_color(handle, $0, $1, color) } }
    @discardableResult public func fire(_ name: String) -> Bool { with(name) { zuri_instance_fire(handle, $0, $1) } }

    /// A number's (or a bool's, 0 or 1) value; nil where there is none.
    public func number(_ name: String) -> Float? {
        var value: Float = 0
        return with(name) { zuri_instance_get_number(handle, $0, $1, &value) } ? value : nil
    }

    public func string(_ name: String) -> String {
        with(name) { n, nl in text { zuri_instance_get_string(handle, n, nl, $0, $1) } }
    }

    /// A pointer's event at (x, y), in pixels of the last render, y down; whether it was the scene's.
    @discardableResult public func pointer(_ kind: ZuriPointer, x: Double, y: Double) -> Bool {
        zuri_instance_pointer(handle, kind.rawValue, Float(x), Float(y), 0, 0)
    }

    /// How far, in pixels of the last render, a press goes before it scrolls a Layout and is no tap: 8 until set.
    public func setDragThreshold(_ pixels: Double) {
        zuri_instance_set_drag_threshold(handle, Float(pixels))
    }

    /// Whether a drag could ever scroll something of the scene: where not, let what is around it scroll.
    public var canScroll: Bool { zuri_instance_can_scroll(handle) }

    /// The events fired since the last poll, by name.
    public func pollEvents() -> [String] {
        (0..<zuri_instance_poll_events(handle)).map { index in text { zuri_instance_event_name(handle, index, $0, $1) } }
    }

    /// Its picture at `width` by `height` pixels, drawn on the CPU (premultiplied, sRGB); nil where
    /// it cannot be drawn.
    // ponytail: the CPU's picture each frame, as the engines began; Metal by the stream compositor
    // (zuri_instance_record) when a profile asks.
    public func render(width: Int, height: Int, fit: ZuriFit = .contain, alignment: ZuriAlignment = .center) -> CGImage? {
        guard width > 0, height > 0 else { return nil }
        var pixels = Data(count: width * height * 4)
        let drawn = pixels.withUnsafeMutableBytes {
            zuri_instance_render(handle, $0.baseAddress?.assumingMemoryBound(to: UInt8.self), UInt32(width), UInt32(height), fit.rawValue | alignment.rawValue << 8, 0, true)
        }
        guard drawn, let provider = CGDataProvider(data: pixels as CFData) else { return nil }
        return CGImage(width: width, height: height, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: width * 4, space: CGColorSpace(name: CGColorSpace.sRGB)!,
                       bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.premultipliedLast.rawValue), provider: provider, decode: nil, shouldInterpolate: true, intent: .defaultIntent)
    }
}
