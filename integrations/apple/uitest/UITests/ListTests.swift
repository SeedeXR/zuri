import XCTest

/// Real touches (the simulator's) on scenes in a list that scrolls.
final class ListTests: XCTestCase {
    /// A drag 60 points up from (across, down) of the scene `name`: how far its list went, and what the scene then says.
    @MainActor private func drag(_ name: String, from at: CGVector) -> (list: CGFloat, says: Float) {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launch()
        let scene = app.descendants(matching: .any)[name].firstMatch
        XCTAssertTrue(scene.waitForExistence(timeout: 60), app.debugDescription)
        let before = scene.frame.minY
        let start = scene.coordinate(withNormalizedOffset: .zero).withOffset(at)
        start.press(forDuration: 0.05, thenDragTo: start.withOffset(CGVector(dx: 0, dy: -60)), withVelocity: .slow, thenHoldForDuration: 0.5)
        Thread.sleep(forTimeInterval: 1)
        let says = app.staticTexts["\(name) says"].label
        return (before - scene.frame.minY, Float(says) ?? .nan)
    }

    /// (Twice its 80 x 120: its Layout that scrolls is at (20, 20), 120 x 100.)
    @MainActor func testADragOverASceneThatScrollsIsTheScenes() {
        let (list, scrolled) = drag("scroll", from: CGVector(dx: 80, dy: 100))
        XCTAssertGreaterThan(scrolled, 0, "the scene goes")
        XCTAssertEqual(list, 0, accuracy: 1, "and the list stays")
    }

    @MainActor func testADragOverOneThatDoesNotIsTheLists() {
        let (list, clicks) = drag("button", from: CGVector(dx: 160, dy: 80))
        XCTAssertGreaterThan(list, 20, "the list goes")
        XCTAssertEqual(clicks, 0, "and nothing in the scene is clicked")
    }

    /// (A tap is the scene's, in a list too.)
    @MainActor func testATapIsTheScenes() {
        let app = XCUIApplication()
        app.launch()
        let scene = app.descendants(matching: .any)["button"].firstMatch
        XCTAssertTrue(scene.waitForExistence(timeout: 60), app.debugDescription)
        scene.tap()
        let says = app.staticTexts["button says"]
        let clicked = XCTNSPredicateExpectation(predicate: NSPredicate(format: "label == '1.0'"), object: says)
        XCTAssertEqual(XCTWaiter().wait(for: [clicked], timeout: 10), .completed, says.label)
    }
}
