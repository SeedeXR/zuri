import CoreGraphics
import Foundation
import XCTest
@testable import Zuri

/// The Swift package over the runtime: the engines' first tests again (button.zur and image.zur,
/// built by scripts/build-engine-scenes.sh from examples/button.json and Unity's image fixture).
final class ZuriTests: XCTestCase {
    static let blue: [UInt8] = [0x4f, 0x7c, 0xff, 0xff]

    func instance(_ name: String) throws -> ZuriInstance {
        let url = try XCTUnwrap(Bundle.module.url(forResource: name, withExtension: "zur", subdirectory: "Fixtures"))
        return try ZuriInstance(file: ZuriFile(data: Data(contentsOf: url)))
    }

    /// A picture's pixel at (x, y), rows from the top: RGBA.
    func pixel(_ picture: CGImage, _ x: Int, _ y: Int) -> [UInt8] {
        let bytes = CFDataGetBytePtr(picture.dataProvider!.data)!
        let at = y * picture.bytesPerRow + x * 4
        return (0..<4).map { bytes[at + $0] }
    }

    func testAFileListsWhatItHas() throws {
        let button = try instance("button")
        XCTAssertEqual(button.file.artboards, ["Button"])
        XCTAssertEqual(button.size, CGSize(width: 320, height: 160))
        XCTAssertEqual(button.animations, ["idle", "hover", "press", "tick", "untick"])
        XCTAssertEqual(button.stateMachines, ["Button"])
    }

    func testABadFileSaysWhy() {
        XCTAssertThrowsError(try ZuriFile(data: Data("not a zur".utf8))) { error in
            XCTAssertTrue("\(error)".hasPrefix("cannot load the file: "), "\(error)")
            XCTAssertGreaterThan("\(error)".count, "cannot load the file: ".count)
        }
    }

    func testItRendersThePixelsTheCpuDraws() throws {
        let button = try instance("button")
        button.advance(0)
        let picture = try XCTUnwrap(button.render(width: 320, height: 160))
        XCTAssertEqual(pixel(picture, 100, 80), Self.blue, "the button's body")
        XCTAssertEqual(pixel(picture, 2, 2), [0x0f, 0x12, 0x20, 0xff], "the artboard's own fill")
        // Twice the size, in the bottom right of a picture twice as big again.
        let corner = try XCTUnwrap(button.render(width: 640, height: 320, fit: .none, alignment: .bottomRight))
        XCTAssertEqual(pixel(corner, 100, 80)[3], 0, "nothing in the top left")
        XCTAssertEqual(pixel(corner, 320 + 100, 160 + 80), Self.blue)
    }

    func testImagesAreDecodedTheRightWayUp() throws {
        // A 2 x 2 image, red over blue, stretched across a 64 x 64 artboard.
        let image = try instance("image")
        image.advance(0)
        let picture = try XCTUnwrap(image.render(width: 64, height: 64))
        XCTAssertEqual(pixel(picture, 32, 8), [255, 0, 0, 255])
        XCTAssertEqual(pixel(picture, 32, 56), [0, 0, 255, 255])
    }

    func testATranslucentImageIsPremultipliedOnce() throws {
        // A 2 x 2 image of red at half alpha (255, 0, 0, 128) across a 16 x 16 artboard: drawn
        // premultiplied, (128, 0, 0, 128); premultiplied twice it would be (64, 0, 0, 128).
        let image = try instance("translucent")
        image.advance(0)
        let picture = try XCTUnwrap(image.render(width: 16, height: 16))
        let red = pixel(picture, 8, 8)
        XCTAssertEqual(red[3], 128)
        XCTAssertLessThanOrEqual(abs(Int(red[0]) - 128), 1, "\(red)")
    }

    func testAClickFiresItsEventAndCounts() throws {
        let button = try instance("button")
        button.advance(0)
        _ = button.render(width: 320, height: 160)
        XCTAssertTrue(button.pointer(.move, x: 160, y: 80))
        XCTAssertTrue(button.pointer(.down, x: 160, y: 80))
        XCTAssertTrue(button.pointer(.up, x: 160, y: 80))
        button.advance(1.0 / 60)
        XCTAssertEqual(button.pollEvents(), ["clicked"])
        XCTAssertEqual(button.number("clicks"), 1)
        XCTAssertEqual(button.pollEvents(), [], "polled once")
    }

    /// A press that goes 6 pixels up a list: a tap within the 8 it has, a scroll by the 4 past 2.
    func testADragScrollsPastItsThreshold() throws {
        let list = try instance("scroll")
        XCTAssertTrue(list.canScroll)
        XCTAssertFalse(try instance("button").canScroll)
        for past: Float in [0, 4] {
            list.advance(0)
            list.pointer(.down, x: 40, y: 40)
            list.pointer(.move, x: 40, y: 34)
            list.advance(0)
            list.pointer(.up, x: 40, y: 34)
            XCTAssertEqual(list.number("scrolled"), past)
            list.setDragThreshold(2)
        }
    }

    func testAViewDrawsAgainOnlyWhatChanged() throws {
        let (button, other, frame) = (try instance("button"), try instance("button"), ZuriView.Frame())
        // (Moved on until its machine rests: then nothing changes by itself.)
        for _ in 0..<120 { button.advance(1.0 / 60) }
        func draw(_ instance: ZuriInstance, width: Int = 320, fit: ZuriFit = .contain) throws -> CGImage {
            frame.changed = instance.advance(1.0 / 60) || frame.changed
            return try XCTUnwrap(frame.picture(of: instance, width: width, height: 160, fit: fit, alignment: .center))
        }
        let first = try draw(button)
        XCTAssertTrue(try draw(button) === first, "nothing changed: the same picture")
        button.set("accent", color: 0xffff3366)
        let red = try draw(button)
        XCTAssertEqual(pixel(red, 100, 80), [0xff, 0x33, 0x66, 0xff], "what the host sets is drawn")
        XCTAssertFalse(try draw(button, width: 640) === red, "another size")
        XCTAssertFalse(try draw(button, width: 640, fit: .fill) === red)
        XCTAssertEqual(pixel(try draw(other), 100, 80), Self.blue, "another instance")
    }

    func testAPropertySetChangesThePicture() throws {
        let button = try instance("button")
        XCTAssertTrue(button.set("accent", color: 0xffff3366))
        XCTAssertFalse(button.set("accent", number: 1), "a color is not a number")
        XCTAssertFalse(button.set("nothing", number: 1))
        XCTAssertNil(button.number("nothing"))
        button.advance(0)
        let picture = try XCTUnwrap(button.render(width: 320, height: 160))
        XCTAssertEqual(pixel(picture, 100, 80), [0xff, 0x33, 0x66, 0xff], "the body in the accent")
        XCTAssertTrue(button.play(animation: "tick") && !button.play(animation: "nothing"))
    }
}
