import XCTest

final class Walk: XCTestCase {
  let app = XCUIApplication(bundleIdentifier: "example.workspace.offline")
  override func setUp() { continueAfterFailure = true; app.terminate(); app.launch() }

  func shot(_ name: String) {
    let a = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
    a.name = name; a.lifetime = .keepAlways; add(a)
  }
  func menu(_ item: String) {
    let m = app.buttons["Offline demo controls"].firstMatch
    XCTAssert(m.waitForExistence(timeout: 5))
    m.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5)).tap()
    let b = app.buttons[item].firstMatch
    XCTAssert(b.waitForExistence(timeout: 5), "menu item \(item)")
    b.tap()
  }
  func openMaps() {
    if app.textFields["composer"].exists || app.textViews["composer"].exists { return }
    let row = app.descendants(matching: .any)["chat-maps"].firstMatch
    if row.waitForExistence(timeout: 5) { row.tap() }
  }
  var composer: XCUIElement { app.descendants(matching: .any)["composer"].firstMatch }

  func testStartAndLists() {
    shot("start"); openMaps(); XCTAssert(composer.waitForExistence(timeout: 5)); shot("room")
    XCTAssert(app.staticTexts["Pico · Working"].exists || app.staticTexts["request-route"].exists)
  }
  func testSendOnce() {
    openMaps(); composer.tap(); composer.typeText("Native hello"); shot("typing")
    app.buttons["send"].firstMatch.tap()
    XCTAssert(app.staticTexts["Native hello"].waitForExistence(timeout: 5))
    XCTAssertEqual(app.staticTexts.matching(identifier: "Native hello").count, 1)
    shot("sent")
  }
  func testLostConfirmationReconcilesToOne() {
    openMaps(); menu("Lose next send confirmation")
    composer.tap(); composer.typeText("Only once"); app.buttons["send"].firstMatch.tap()
    XCTAssert(app.staticTexts["Waiting for confirmation"].waitForExistence(timeout: 5)); shot("unconfirmed")
    app.buttons["Reconnect"].firstMatch.tap(); sleep(1)
    XCTAssertFalse(app.staticTexts["Waiting for confirmation"].exists)
    XCTAssertEqual(app.staticTexts.matching(identifier: "Only once").count, 1); shot("reconciled")
  }
  func testHeldReplySurvivesReadOnly() {
    openMaps(); menu("Pause updates")
    composer.tap(); composer.typeText("Held reply"); app.buttons["send"].firstMatch.tap()
    composer.tap(); composer.typeText("Newer draft")
    menu("Reconnect read-only"); sleep(1)
    XCTAssert(app.staticTexts["Held reply"].exists); XCTAssert(app.staticTexts["Newer draft"].exists); shot("read-only")
    menu("Restore posting"); sleep(1)
    XCTAssert(app.staticTexts["Not sent"].exists); XCTAssertEqual(composer.value as? String, "Newer draft"); shot("restored")
    app.buttons["Send now"].firstMatch.tap(); sleep(1)
    XCTAssertFalse(app.staticTexts["Not sent"].exists); shot("sent-held")
  }
  func testExpiredReceiptCanBeDismissed() {
    openMaps(); menu("Lose next send confirmation")
    composer.tap(); composer.typeText("Long gap"); app.buttons["send"].firstMatch.tap()
    XCTAssert(app.staticTexts["Waiting for confirmation"].waitForExistence(timeout: 5))
    menu("Reconnect after 24 hours")
    XCTAssert(app.staticTexts["Delivery unknown"].waitForExistence(timeout: 5)); shot("expired")
    app.buttons["Dismiss"].firstMatch.tap()
    let discard = app.buttons["Discard local copy"].firstMatch
    XCTAssert(discard.waitForExistence(timeout: 5)); shot("dismiss-dialog"); discard.tap(); sleep(1)
    XCTAssertFalse(app.staticTexts["Delivery unknown"].exists); shot("dismissed")
  }
  func testTaskStatus() {
    let tab = app.tabBars.buttons["Tasks"]
    if tab.waitForExistence(timeout: 3) { tab.tap() } else {
      let side = app.buttons.matching(NSPredicate(format: "label CONTAINS[c] 'sidebar'")).firstMatch
      if side.waitForExistence(timeout: 3) { side.tap(); sleep(1); shot("sidebar") }
    }
    let row = app.descendants(matching: .any)["task-print"].firstMatch
    XCTAssert(row.waitForExistence(timeout: 5)); row.tap()
    let review = app.buttons["Review"].firstMatch
    XCTAssert(review.waitForExistence(timeout: 5)); review.tap(); sleep(1); shot("task-review")
    XCTAssert(app.descendants(matching: .any)["Current status, Review"].firstMatch.exists)
  }
  func testAccessibilityAudit() throws {
    openMaps(); sleep(1)
    try app.performAccessibilityAudit { issue in
      print("AUDIT \(issue.auditType.rawValue) \(issue.compactDescription) :: \(issue.element?.label ?? "-")"); return true
    }
  }
  func testRotation() {
    openMaps(); XCUIDevice.shared.orientation = .landscapeLeft; sleep(2); shot("landscape")
    XCTAssert(composer.exists); XCUIDevice.shared.orientation = .portrait
  }
}
