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
        if app.textFields["server"].waitForExistence(timeout: 5) { signIn() }
        XCTAssert(tab("Chats").waitForExistence(timeout: 30), "signed in")
    }

    // MARK: Journeys

    func testReadsSendsAndHears() async throws {
        openChat("planting")
        XCTAssert(text(containing: "two kinds of squash").waitForExistence(timeout: 15))
        picture("conversation")

        let words = "The beds are marked out \(Int.random(in: 1000...9999))"
        let composer = app.descendants(matching: .any)["composer"].firstMatch
        composer.tap()
        composer.typeText(words)
        app.buttons["send"].tap()
        XCTAssert(text(containing: words).waitForExistence(timeout: 10))

        // Someone else answers, and it arrives without asking for it.
        try await server.run("message_send", ["conversationId": server.channel, "text": "Lovely, I’ll bring the **peas**."])
        XCTAssert(text(containing: "bring the peas").waitForExistence(timeout: 10), "a live message")
        picture("conversation-live")

        let messages = try await server.run("conversation_get", ["conversationId": server.channel])["messages"] as? [[String: Any]] ?? []
        XCTAssertEqual(messages.filter { $0["text"] as? String == words }.count, 1, "sent once")
    }

    func testChangesATask() async throws {
        open("Tasks")
        let row = text(containing: "Mark out the vegetable beds")
        XCTAssert(row.waitForExistence(timeout: 15))
        picture("tasks")
        row.tap()
        let status = app.descendants(matching: .any)["status"].firstMatch
        XCTAssert(status.waitForExistence(timeout: 15))
        picture("task")
        status.tap()
        let choice = app.buttons["In Progress"].firstMatch
        XCTAssert(choice.waitForExistence(timeout: 5))
        choice.tap()

        var now = ""
        for _ in 0..<20 where now != "In Progress" {
            try await Task.sleep(for: .milliseconds(500))
            let task = try await server.run("task_get", ["taskId": server.task])["task"] as? [String: Any]
            now = (task?["status"] as? [String: Any])?["name"] as? String ?? ""
        }
        XCTAssertEqual(now, "In Progress")

        // And a comment somebody leaves shows up under it.
        try await server.run("task_comment_create", ["taskId": server.task, "text": "String and pegs are in the shed."])
        app.swipeUp()
        XCTAssert(text(containing: "pegs are in the shed").waitForExistence(timeout: 10), "a live comment")
    }

    func testAddsATask() async throws {
        open("Tasks")
        let add = app.buttons["new-task"].firstMatch
        XCTAssert(add.waitForExistence(timeout: 15))
        XCTAssert(add.wait(for: \.isEnabled, toEqual: true, timeout: 10))
        add.tap()
        let title = app.descendants(matching: .any)["task-title"].firstMatch
        XCTAssert(title.waitForExistence(timeout: 5))
        title.tap()
        title.typeText("Order more string")
        app.buttons["Add"].tap()
        XCTAssert(app.descendants(matching: .any)["status"].firstMatch.waitForExistence(timeout: 15), "the new task opens")
        XCTAssert(text(containing: "Order more string").exists)
    }

    func testOpensAPageInTheWebEditor() throws {
        open("Docs")
        let garden = text(containing: "Garden")
        XCTAssert(garden.waitForExistence(timeout: 15))
        garden.tap()
        let page = text(containing: "Planting calendar")
        XCTAssert(page.waitForExistence(timeout: 15))
        page.tap()
        let words = app.webViews.descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS 'Peas in March' OR value CONTAINS 'Peas in March'")).firstMatch
        XCTAssert(words.waitForExistence(timeout: 40), "the page, signed in")
        picture("page-in-web-editor")
    }

    func testFindsThings() throws {
        open("Search")
        let field = app.searchFields.firstMatch
        XCTAssert(field.waitForExistence(timeout: 10))
        field.tap()
        field.typeText("gate")
        let hit = text(containing: "Mend the gate")
        XCTAssert(hit.waitForExistence(timeout: 15))
        picture("search")
        hit.tap()
        XCTAssert(app.descendants(matching: .any)["status"].firstMatch.waitForExistence(timeout: 15), "the task opens in the app")
    }

    func testShowsTheWholeWebApp() throws {
        open("Everything")
        XCTAssert(app.webViews.links.firstMatch.waitForExistence(timeout: 40), "the web app, signed in")
        XCTAssert(app.webViews.staticTexts["Overview"].firstMatch.waitForExistence(timeout: 20))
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
        openChat("planting")
        XCTAssert(text(containing: "two kinds of squash").waitForExistence(timeout: 15))
        picture("sideways-dark")
        XCUIDevice.shared.orientation = .portrait

        app.terminate()
        app.launchArguments = ["-UIPreferredContentSizeCategoryName", "UICTContentSizeCategoryAccessibilityL"]
        app.launch()
        openChat("planting")
        XCTAssert(app.buttons["send"].waitForExistence(timeout: 15))
        XCTAssert(app.descendants(matching: .any)["composer"].firstMatch.isHittable)
        picture("large-text")
    }

    /// Apple's own check for text too faint, too small to tap or cut off.
    func testIsAccessible() throws {
        continueAfterFailure = true  // All of them at once.
        for place in ["Chats", "Tasks"] {
            open(place)
            XCTAssert(text(containing: place == "Chats" ? "planting" : "Mend the gate").waitForExistence(timeout: 15))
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
    private func signIn() {
        picture("sign-in")
        let address = app.textFields["server"]
        address.tap()
        address.typeText(server.url.absoluteString)
        app.buttons["sign-in"].tap()
        let springboard = XCUIApplication(bundleIdentifier: "com.apple.springboard")
        let allow = springboard.buttons["Continue"]
        if allow.waitForExistence(timeout: 15) { allow.tap() }

        let browser = XCUIApplication(bundleIdentifier: "com.apple.SafariViewService")
        let name = browser.webViews.textFields["Username"].firstMatch
        XCTAssert(name.waitForExistence(timeout: 60), "the sign-in page")
        name.tap()
        name.typeText(server.login)
        let password = browser.webViews.secureTextFields["Password"].firstMatch
        password.tap()
        password.typeText(server.password + "\n")
        // iOS may offer to save the password.
        let notNow = springboard.buttons["Not Now"]
        if notNow.waitForExistence(timeout: 4) { notNow.tap() }
        let approve = browser.webViews.buttons["Continue"].firstMatch
        XCTAssert(approve.waitForExistence(timeout: 30), "the question")
        picture("approve")
        approve.tap()
        // Fastest phone in the world or not, the sheet takes a moment to go.
        XCTAssert(app.wait(for: .runningForeground, timeout: 15))
    }

    private func openChat(_ name: String) {
        open("Chats")
        let chat = text(containing: name)
        XCTAssert(chat.waitForExistence(timeout: 15))
        picture("chats")
        chat.tap()
    }

    private func tab(_ name: String) -> XCUIElement {
        let bar = app.tabBars.buttons[name].firstMatch
        return bar.exists ? bar : app.buttons[name].firstMatch
    }

    private func open(_ name: String) {
        let tab = tab(name)
        XCTAssert(tab.waitForExistence(timeout: 15), "the \(name) tab")
        tab.tap()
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
