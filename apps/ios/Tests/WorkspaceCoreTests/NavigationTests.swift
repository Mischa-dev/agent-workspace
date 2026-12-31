import XCTest
@testable import WorkspaceCore

final class NavigationTests: XCTestCase {
    func testCompactPathAndSplitDetailDescribeTheSameTrace() {
        var state = Navigation()
        state.open(.room(Sample.thread))
        state.open(.task(Sample.task))
        XCTAssertEqual(state.selection, .room(Sample.firstRoom))
        XCTAssertEqual(state.detail, [.room(Sample.thread), .task(Sample.task)])
        state.detail.removeLast()
        XCTAssertEqual(state.chats, [.room(Sample.firstRoom), .room(Sample.thread)])
        state.open(.room(Sample.firstRoom))
        XCTAssertTrue(state.detail.isEmpty)
    }

    func testTabsKeepIndependentHistoryAndSidebarStartsANewPath() {
        var state = Navigation()
        state.open(.room(Sample.thread))
        state.selection = .task(Sample.task)
        XCTAssertEqual(state.tab, .tasks)
        XCTAssertTrue(state.detail.isEmpty)
        state.open(.room(Sample.thread))
        state.tab = .chats
        XCTAssertEqual(state.selection, .room(Sample.firstRoom))
        XCTAssertEqual(state.detail, [.room(Sample.thread)])
        state.selection = .room("pico-dm")
        XCTAssertEqual(state.chats, [.room("pico-dm")])
        XCTAssertEqual(state.tasks, [.task(Sample.task), .room(Sample.thread)])
        state.selection = nil
        XCTAssertTrue(state.chats.isEmpty)
    }
}
