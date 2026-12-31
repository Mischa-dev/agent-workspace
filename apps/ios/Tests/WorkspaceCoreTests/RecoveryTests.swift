import Foundation
import XCTest

@testable import WorkspaceCore

final class RecoveryTests: XCTestCase {
  private let room = Sample.firstRoom
  private let now = Date(timeIntervalSince1970: 42)

  private func refresh(_ client: inout Workspace, canPost: Bool) {
    var source = Sample.snapshot
    for i in source.conversations.indices where source.conversations[i].id == room {
      source.conversations[i].canPost = canPost
    }
    let page = ResumePage(
      position: String(client.position + 1), more: false, resync: true,
      hears: Sample.hears, events: [])
    XCTAssertTrue(
      client.resume(page, after: client.position, for: Sample.viewer, refreshed: source))
  }

  func testReadOnlyRetainsBothQueuedRepliesAndTheNewerDraftWithoutAutoSending() {
    var client = OfflineDemo().client
    client.pause()
    for key in ["one", "two"] {
      client.edit(Draft(text: key, replyToMessageId: "answer"), in: room)
      XCTAssertTrue(client.enqueue(in: room, id: key))
    }
    let draft = Draft(text: "A newer draft", replyToMessageId: "ask")
    client.edit(draft, in: room)
    for writable in [false, false, true, true] {
      refresh(&client, canPost: writable)
      if !writable {
        client.edit(Draft(text: "Replacement"), in: room)
        XCTAssertFalse(client.enqueue(in: room, id: "denied"))
      }
      XCTAssertNil(client.begin("one", now: now))
      XCTAssertNil(client.begin("two", now: now))
      XCTAssertEqual(client.pending.map(\.state), [.unsent, .unsent])
      XCTAssertEqual(client.pending.map { $0.write.input.text }, ["one", "two"])
      XCTAssertEqual(
        client.pending.compactMap { $0.write.input.replyToMessageId }, ["answer", "answer"])
      XCTAssertEqual(client.draft(in: room), draft)
    }
  }
}
