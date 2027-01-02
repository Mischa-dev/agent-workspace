import XCTest

/// The app in somebody's hands, against a real server: sign in once in the
/// system browser, then read, write and change things, and hear what others do.
@MainActor
final class WorkspaceTests: XCTestCase {
    lazy var app = XCUIApplication()
    let server = Server.current

    override func setUp() async throws {
        continueAfterFailure = false
        app.launch()
        if app.textFields["server"].waitForExistence(timeout: 5) { try signIn() }
        _ = try tab("Chats", within: 30)
    }

    // MARK: Journeys

    func testReadsSendsAndHears() async throws {
        try openChat("planting")
        try need(text(containing: "two kinds of squash"), "two kinds of squash")
        picture("conversation")

        let words = "The beds are marked out \(Int.random(in: 1000...9999))"
        let composer = app.descendants(matching: .any)["composer"].firstMatch
        composer.tap()
        composer.typeText(words)
        app.buttons["send"].tap()
        try need(text(containing: words), "the message just sent")

        // Someone else answers, and it arrives without asking for it.
        try await server.run("message_send", ["conversationId": server.channel, "text": "Lovely, I’ll bring the **peas**."])
        try need(text(containing: "bring the peas"), "a live message")
        picture("conversation-live")

        let messages = try await server.run("conversation_get", ["conversationId": server.channel])["messages"] as? [[String: Any]] ?? []
        XCTAssertEqual(messages.filter { $0["text"] as? String == words }.count, 1, "sent once")
    }

    func testChangesATask() async throws {
        try open("Tasks")
        let row = text(containing: "Mark out the vegetable beds")
        try need(row, "the task")
        picture("tasks")
        row.tap()
        let status = app.descendants(matching: .any)["status"].firstMatch
        try need(status, "its status")
        picture("task")
        status.tap()
        let choice = app.buttons["Ready"].firstMatch
        try need(choice, "the next statuses")
        // Only the steps the server allows: from Backlog, one at a time.
        XCTAssertFalse(app.buttons["Done"].exists)
        choice.tap()

        var now = ""
        for _ in 0..<20 where now != "Ready" {
            try await Task.sleep(for: .milliseconds(500))
            let task = try await server.run("task_get", ["taskId": server.task])["task"] as? [String: Any]
            now = (task?["status"] as? [String: Any])?["name"] as? String ?? ""
        }
        XCTAssertEqual(now, "Ready")

        // And a comment somebody leaves shows up under it.
        try await server.run("task_comment_create", ["taskId": server.task, "text": "String and pegs are in the shed."])
        app.swipeUp()
        try need(text(containing: "pegs are in the shed"), "a live comment")
    }

    func testAddsATask() async throws {
        try open("Tasks")
        let add = app.buttons["new-task"].firstMatch
        try need(add, "the new task button")
        XCTAssert(add.wait(for: \.isEnabled, toEqual: true, timeout: 10))
        add.tap()
        let title = app.descendants(matching: .any)["task-title"].firstMatch
        try need(title, "the title field")
        title.tap()
        title.typeText("Order more string")
        app.buttons["Add"].tap()
        try need(app.descendants(matching: .any)["status"].firstMatch, "the new task opens")
        XCTAssert(text(containing: "Order more string").exists)
    }

    func testOpensAPageInTheWebEditor() throws {
        try open("Docs")
        let garden = text(containing: "Garden")
        try need(garden, "the project")
        garden.tap()
        let page = text(containing: "Planting calendar")
        try need(page, "the page in the list")
        page.tap()
        let words = app.webViews.descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS 'Peas in March' OR value CONTAINS 'Peas in March'")).firstMatch
        try need(words, "the page, signed in", within: 40)
        picture("page-in-web-editor")
    }

    func testFindsThings() throws {
        try open("Search")
        let field = app.searchFields.firstMatch
        try need(field, "the search field")
        field.tap()
        field.typeText("gate")
        let hit = text(containing: "Mend the gate")
        try need(hit, "the task it finds")
        picture("search")
        hit.tap()
        try need(app.descendants(matching: .any)["status"].firstMatch, "the task opens in the app")
    }

    func testShowsTheWholeWebApp() throws {
        try open("Everything")
        try need(app.webViews.links.firstMatch, "the web app, signed in", within: 40)
        try need(text(containing: "Overview"), "the home page")
        Thread.sleep(forTimeInterval: 3)  // For the picture: its parts come in one by one.
        picture("everything")
    }

    /// Every place again sideways, in the dark and with very large text.
    func testFitsTheWayPeopleHoldAndReadIt() throws {
        XCUIDevice.shared.appearance = .dark
        XCUIDevice.shared.orientation = .landscapeLeft
        defer {
            XCUIDevice.shared.appearance = .light
            XCUIDevice.shared.orientation = .portrait
        }
        app.terminate()  // It starts that way, too.
        app.launch()
        try openChat("planting")
        try need(text(containing: "two kinds of squash"), "two kinds of squash")
        picture("sideways-dark")
        XCUIDevice.shared.orientation = .portrait
        XCUIDevice.shared.appearance = .light

        app.terminate()
        app.launchArguments = ["-UIPreferredContentSizeCategoryName", "UICTContentSizeCategoryAccessibilityL"]
        app.launch()
        try openChat("planting")
        try need(app.buttons["send"], "the send button")
        XCTAssert(app.descendants(matching: .any)["composer"].firstMatch.isHittable)
        picture("large-text")
    }

    /// Apple's own check for text too faint, too small to tap or cut off.
    func testIsAccessible() throws {
        continueAfterFailure = true  // All of them at once.
        for place in ["Chats", "Tasks"] {
            try open(place)
            try need(text(containing: place == "Chats" ? "planting" : "Mend the gate"), place)
            try app.performAccessibilityAudit(for: [.contrast, .hitRegion, .sufficientElementDescription, .trait]) { issue in
                XCTContext.runActivity(named: "\(place): \(issue.compactDescription) \(issue.element?.debugDescription.prefix(200) ?? "")") { _ in }
                // The system's own bars aren't ours to change.
                guard let element = issue.element else { return true }
                return element.elementType == .tabBar || self.app.tabBars.buttons.allElementsBoundByIndex.contains { $0.frame == element.frame }
            }
        }
    }

    // MARK: Getting around

    /// Signs in the way a person does, in the browser iOS puts over the app.
    private func signIn() throws {
        picture("sign-in")
        let address = app.textFields["server"]
        // It remembers the last one, should a test before this have stopped halfway.
        if address.value as? String != server.url.absoluteString { try fill(server.url.absoluteString, into: address) }
        app.buttons["sign-in"].tap()
        let springboard = XCUIApplication(bundleIdentifier: "com.apple.springboard")
        let allow = springboard.buttons["Continue"]
        if allow.waitForExistence(timeout: 15) { allow.tap() }

        let browser = XCUIApplication(bundleIdentifier: "com.apple.SafariViewService")
        let approve = browser.webViews.buttons["Continue"].firstMatch
        let name = browser.webViews.textFields["Username"].firstMatch
        try need(name, "the sign-in page", within: 90)
        try fill(server.login, into: name)
        try fill(server.password + "\n", into: browser.webViews.secureTextFields["Password"].firstMatch, on: browser.webViews.firstMatch)
        // iOS may offer to save the password.
        let notNow = springboard.buttons["Not Now"]
        if notNow.waitForExistence(timeout: 4) { notNow.tap() }
        try need(approve, "the question", within: 30)
        picture("approve")
        approve.tap()
    }

    /// Taps a field until it listens: a page that is still settling can miss
    /// one, and on an iPhone the keyboard may cover it until the page is moved.
    private func fill(_ words: String, into field: XCUIElement, on page: XCUIElement? = nil) throws {
        try need(field, "a field for \(words.prefix(4))…")
        for _ in 0..<5 {
            field.tap()
            for _ in 0..<20 {
                if field.value(forKey: "hasKeyboardFocus") as? Bool == true { return field.typeText(words) }
                Thread.sleep(forTimeInterval: 0.2)
            }
            if let page {
                let from = page.coordinate(withNormalizedOffset: CGVector(dx: 0.9, dy: 0.4))
                from.press(forDuration: 0.1, thenDragTo: page.coordinate(withNormalizedOffset: CGVector(dx: 0.9, dy: 0.2)))
            }
        }
        picture("missing")
        throw Missing(what: "the keyboard")
    }

    private struct Missing: Error, CustomStringConvertible {
        var what: String
        var description: String { "never saw \(what)" }
    }

    /// Waits for something, and ends the test when it doesn't come.
    private func need(_ element: XCUIElement, _ what: String, within seconds: Double = 20) throws {
        guard element.waitForExistence(timeout: seconds) else {
            picture("missing")
            throw Missing(what: what)
        }
    }

    private func openChat(_ name: String) throws {
        try open("Chats")
        let chat = text(containing: name)
        try need(chat, "the chat \(name)")
        picture("chats")
        chat.tap()
    }

    /// A button in the bar, or on an iPad held sideways a row in the sidebar.
    private func tab(_ name: String, within seconds: Double = 20) throws -> XCUIElement {
        let row = app.cells.matching(NSPredicate(format: "label == %@", name))
        let end = Date.now.addingTimeInterval(seconds)
        repeat {
            for tab in [app.tabBars.buttons[name].firstMatch, app.buttons[name].firstMatch, row.firstMatch] where tab.exists { return tab }
            Thread.sleep(forTimeInterval: 0.3)
        } while Date.now < end
        picture("missing")
        throw Missing(what: "the \(name) tab")
    }

    private func open(_ name: String) throws {
        try tab(name).tap()
    }

    private func text(containing words: String) -> XCUIElement {
        app.descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS %@", words)).firstMatch
    }

    /// Kept with the results, and read out of them by CI.
    private func picture(_ name: String) {
        let picture = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
        picture.name = name
        picture.lifetime = .keepAlways
        add(picture)
    }
}
