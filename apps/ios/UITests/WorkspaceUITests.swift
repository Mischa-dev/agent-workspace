import XCTest

/// Drives the offline sample on an iPhone and an iPad simulator.
final class WorkspaceUITests: XCTestCase {
  private let app = XCUIApplication()

  override func setUp() {
    continueAfterFailure = false
    XCUIDevice.shared.orientation = .portrait
    XCUIDevice.shared.appearance = .light
    app.launch()
  }

  override func tearDown() {
    XCUIDevice.shared.orientation = .portrait
    XCUIDevice.shared.appearance = .light
  }

  func testRoomShowsAgentStatus() {
    openTrailMaps()
    XCTAssert(element("request-route").waitForExistence(timeout: 5))
    capture("room")
  }

  func testMessageIsSentOnce() {
    openTrailMaps()
    send("Native hello")
    XCTAssert(app.staticTexts["Native hello"].waitForExistence(timeout: 5))
    XCTAssertEqual(copies(of: "Native hello"), 1)
  }

  func testLostConfirmationReconcilesToOneMessage() {
    openTrailMaps()
    choose("Lose next send confirmation")
    send("Only once")
    let waiting = app.staticTexts["Waiting for confirmation"]
    XCTAssert(waiting.waitForExistence(timeout: 5))
    app.buttons["Reconnect"].firstMatch.tap()
    XCTAssert(waiting.waitForNonExistence(timeout: 5))
    XCTAssertEqual(copies(of: "Only once"), 1)
  }

  func testHeldReplyAndDraftSurviveReadOnly() {
    openTrailMaps()
    choose("Pause updates")
    send("Held reply")
    type("Newer draft")
    choose("Reconnect read-only")
    XCTAssert(app.staticTexts["Saved draft"].waitForExistence(timeout: 5))
    XCTAssert(app.staticTexts["Held reply"].exists)
    XCTAssert(app.staticTexts["Newer draft"].exists)
    capture("read-only")

    choose("Restore posting")
    XCTAssert(composer.waitForExistence(timeout: 5))
    let unsent = app.staticTexts["Not sent"]
    XCTAssert(unsent.exists)
    XCTAssertEqual(composer.value as? String, "Newer draft")
    app.buttons["Send now"].firstMatch.tap()
    XCTAssert(unsent.waitForNonExistence(timeout: 5))
    XCTAssertEqual(copies(of: "Held reply"), 1)
    XCTAssertEqual(composer.value as? String, "Newer draft")
  }

  func testExpiredReceiptCanBeDismissed() {
    openTrailMaps()
    choose("Lose next send confirmation")
    send("Long gap")
    XCTAssert(app.staticTexts["Waiting for confirmation"].waitForExistence(timeout: 5))
    choose("Reconnect after 24 hours")
    let unknown = app.staticTexts["Delivery unknown"]
    XCTAssert(unknown.waitForExistence(timeout: 5))
    capture("expired")
    app.buttons["Dismiss"].firstMatch.tap()
    let discard = app.buttons["Discard local copy"].firstMatch
    XCTAssert(discard.waitForExistence(timeout: 5))
    discard.tap()
    XCTAssert(unknown.waitForNonExistence(timeout: 5))
  }

  func testTaskStatusChanges() {
    openPrintTask()
    let review = app.buttons["Review"].firstMatch
    XCTAssert(review.waitForExistence(timeout: 5))
    review.tap()
    XCTAssert(element("Current status, Review").waitForExistence(timeout: 5))
    capture("task")
  }

  func testRotationKeepsTheComposer() {
    openTrailMaps()
    type("Turning")
    XCUIDevice.shared.orientation = .landscapeLeft
    let wide = NSPredicate { _, _ in self.app.frame.width > self.app.frame.height }
    wait(for: [XCTNSPredicateExpectation(predicate: wide, object: nil)], timeout: 10)
    XCTAssert(composer.waitForExistence(timeout: 5))
    XCTAssertEqual(composer.value as? String, "Turning")
    capture("landscape")
  }

  func testTextContrast() throws {
    continueAfterFailure = true
    for (name, appearance) in [("light", XCUIDevice.Appearance.light), ("dark", .dark)] {
      XCUIDevice.shared.appearance = appearance
      app.terminate()
      app.launch()
      openTrailMaps()
      XCTAssert(element("request-route").waitForExistence(timeout: 5))
      try checkContrast("\(name) room")
      openPrintTask()
      XCTAssert(app.buttons["Review"].firstMatch.waitForExistence(timeout: 5))
      try checkContrast("\(name) task")
    }
  }

  private var composer: XCUIElement { element("composer") }

  private func element(_ identifier: String) -> XCUIElement {
    app.descendants(matching: .any)[identifier].firstMatch
  }

  private func copies(of text: String) -> Int {
    app.staticTexts.matching(identifier: text).count
  }

  private func openTrailMaps() {
    if !composer.waitForExistence(timeout: 5) { element("chat-maps").tap() }
    XCTAssert(composer.waitForExistence(timeout: 5))
  }

  private func openPrintTask() {
    let tab = app.tabBars.buttons["Tasks"]
    let row = element("task-print")
    if tab.waitForExistence(timeout: 3) {
      tab.tap()
    } else if !row.exists {
      // A portrait iPad can start with its sidebar hidden.
      let sidebar = NSPredicate(format: "label CONTAINS[c] 'sidebar'")
      app.buttons.matching(sidebar).firstMatch.tap()
    }
    XCTAssert(row.waitForExistence(timeout: 5))
    row.tap()
  }

  private func type(_ text: String) {
    composer.tap()
    composer.typeText(text)
  }

  private func send(_ text: String) {
    type(text)
    app.buttons["send"].firstMatch.tap()
  }

  private func choose(_ item: String) {
    let menu = app.buttons["Offline demo controls"].firstMatch
    XCTAssert(menu.waitForExistence(timeout: 5))
    // A plain tap first tries to scroll the toolbar into view, which it refuses.
    menu.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5)).tap()
    let button = app.buttons[item].firstMatch
    XCTAssert(button.waitForExistence(timeout: 5), "Demo menu is missing \(item)")
    button.tap()
  }

  private func checkContrast(_ screen: String) throws {
    capture(screen)
    var problems: [String] = []
    try app.performAccessibilityAudit(for: .contrast) { issue in
      let label = issue.element?.label ?? "unnamed element"
      problems.append("\(issue.compactDescription): \(label)")
      return true
    }
    XCTAssert(problems.isEmpty, "\(screen)\n\(problems.joined(separator: "\n"))")
  }

  private func capture(_ name: String) {
    let attachment = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
    attachment.name = name
    attachment.lifetime = .keepAlways
    add(attachment)
  }
}
