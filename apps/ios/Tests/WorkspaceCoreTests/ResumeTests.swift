import Foundation
import XCTest

@testable import WorkspaceCore

final class ResumeTests: XCTestCase {
  private let viewer = Sample.viewer
  private let now = Date(timeIntervalSince1970: 100)

  func testRevokedPrivateRootEvictsItsThreadsQuotesDraftsAndQueuedSends() {
    for root in [Conversation.Place.direct, .channel(spaceId: "field", restricted: true)] {
      var sample = Sample.snapshot
      sample.conversations.append(Conversation(id: "private", name: "Private", place: root))
      sample.conversations.append(
        Conversation(
          id: "child", name: "Topic",
          place: .thread(rootId: "private", fromMessageId: "start")))
      sample.messages.append(
        Message(
          id: "start", conversationId: "private", sequence: 1,
          authorId: "self", author: "You", time: "9:22", text: "Sample"))
      sample.messages.append(
        Message(
          id: "response", conversationId: "child", sequence: 1,
          authorId: "self", author: "You", time: "9:23", text: "Follow up"))
      sample.replies.append(
        AgentReply(
          id: "r", messageId: "start", agentId: "a", name: "Leaf",
          generation: 1, status: .claimed))
      sample.tasks[0].threadId = "child"
      var initial = Sample.hears
      initial.conversations.insert("private")
      var client = Workspace(viewer: viewer, snapshot: sample, hears: initial, position: 40)
      client.pause()
      client.edit(Draft(text: "Quote", replyToMessageId: "start"), in: "private")
      client.edit(Draft(text: "Queued"), in: "child")
      XCTAssertTrue(client.enqueue(in: "child", id: "unseen"))
      let page = ResumePage(
        position: "42", more: false, resync: false, hears: Sample.hears, events: [])
      XCTAssertTrue(client.resume(page, after: 40, for: viewer, refreshed: sample))
      XCTAssertNil(client.cache.room("private"))
      XCTAssertNil(client.cache.room("child"))
      XCTAssertNil(client.cache.tasks.first?.threadId)
      XCTAssertTrue(client.cache.timeline("child").isEmpty)
      XCTAssertFalse(client.cache.replies.contains { $0.id == "r" })
      XCTAssertEqual(client.draft(in: "private"), Draft())
      XCTAssertTrue(client.pending.isEmpty)
      XCTAssertNil(client.begin("unseen", now: now))
    }
  }

  func testAccessLossWhileRefetchFailsPurgesTheSpaceButKeepsAnAuthorizedDM() {
    var client = OfflineDemo().client
    var reduced = Sample.hears
    reduced.workspaces.removeAll()
    let page = ResumePage(position: "90", more: false, resync: true, hears: reduced, events: [])
    XCTAssertFalse(client.resume(page, after: 40, for: viewer, refreshed: nil))
    XCTAssertEqual(client.connection, .catchingUp)
    XCTAssertEqual(client.position, 40)
    XCTAssertTrue(client.cache.spaces.isEmpty)
    XCTAssertTrue(client.cache.tasks.isEmpty)
    XCTAssertEqual(client.cache.conversations.map(\.id), ["pico-dm"])
    XCTAssertEqual(client.cache.messages.map(\.id), ["dm"])
    XCTAssertTrue(client.resume(page, after: 40, for: viewer, refreshed: Sample.snapshot))
    XCTAssertEqual(client.position, 90)
    XCTAssertEqual(client.connection, .current)
  }

  func testRefetchRechecksPostingRightsAndClearsOnlyTheMissingQuote() throws {
    let room = Sample.firstRoom
    var client = OfflineDemo().client
    client.pause()
    client.edit(Draft(text: "To send"), in: room)
    client.enqueue(in: room, id: "pending")
    client.edit(Draft(text: "Unsent"), in: room)
    client.edit(Draft(text: "Keep this text", replyToMessageId: "dm"), in: "pico-dm")
    var refreshed = Sample.snapshot
    let index = try XCTUnwrap(refreshed.conversations.firstIndex { $0.id == room })
    refreshed.conversations[index].canPost = false
    refreshed.messages.removeAll { $0.id == "dm" }
    let page = ResumePage(
      position: "41", more: false, resync: true, hears: Sample.hears, events: [])
    XCTAssertTrue(client.resume(page, after: 40, for: viewer, refreshed: refreshed))
    XCTAssertEqual(client.cache.timeline(room), Sample.snapshot.timeline(room))
    XCTAssertEqual(client.pending.map(\.state), [.unsent])
    XCTAssertEqual(client.pending.first?.write.input.text, "To send")
    XCTAssertNil(client.begin("pending", now: now))
    XCTAssertEqual(client.draft(in: room), Draft(text: "Unsent"))
    XCTAssertEqual(client.draft(in: "pico-dm"), Draft(text: "Keep this text"))
  }

  func testStaleAndMalformedPagesCannotAdvanceOrRollBackTheCursor() throws {
    var client = OfflineDemo().client
    let body = """
      {"position":"9007199254740993","more":true,"resync":false,"events":[],
       "hears":{"workspaces":["studio"],"spaces":["field"],"conversations":[]}}
      """
    let page = try JSONDecoder().decode(ResumePage.self, from: Data(body.utf8))
    client.pause()
    client.edit(Draft(text: "One"), in: Sample.firstRoom)
    client.enqueue(in: Sample.firstRoom, id: "send")
    XCTAssertTrue(client.resume(page, after: 40, for: viewer, refreshed: Sample.snapshot))
    XCTAssertEqual(client.position, 9_007_199_254_740_993)
    XCTAssertEqual(client.connection, .catchingUp)
    XCTAssertNil(client.begin("send", now: now))
    let before = client
    for position in ["abc", "-2", "9007199254740993", "9223372036854775808"] {
      let malformed = ResumePage(
        position: position, more: true, resync: false, hears: Sample.hears, events: [])
      XCTAssertFalse(
        client.resume(malformed, after: client.position, for: viewer, refreshed: Snapshot()))
    }
    XCTAssertFalse(client.resume(page, after: 40, for: viewer, refreshed: Snapshot()))
    XCTAssertEqual(client, before)
    let last = ResumePage(
      position: "9007199254741100", more: false, resync: false,
      hears: page.hears, events: [])
    XCTAssertTrue(
      client.resume(last, after: client.position, for: viewer, refreshed: Sample.snapshot))
    XCTAssertNotNil(client.begin("send", now: now))
  }

  func testSignOutAndOtherSessionsRejectLateReadsAndReceipts() throws {
    var client = OfflineDemo().client
    client.edit(Draft(text: "One"), in: Sample.firstRoom)
    client.enqueue(in: Sample.firstRoom, id: "request")
    let write = try XCTUnwrap(client.begin("request", now: now))
    let message = try XCTUnwrap(client.cache.messages.first)
    let page = ResumePage(
      position: "44", more: false, resync: false, hears: Sample.hears, events: [])
    for other in [
      Viewer(server: "other", account: viewer.account, session: viewer.session),
      Viewer(server: viewer.server, account: "other", session: viewer.session),
      Viewer(server: viewer.server, account: viewer.account, session: "later"),
    ] {
      let before = client
      XCTAssertFalse(client.resume(page, after: 40, for: other, refreshed: Snapshot()))
      client.confirm(write, message: message, for: other)
      XCTAssertEqual(client, before)
    }
    client.signOut()
    client.confirm(write, message: message, for: viewer)
    XCTAssertFalse(client.resume(page, after: 0, for: viewer, refreshed: Sample.snapshot))
    XCTAssertEqual(client.cache, Snapshot())
    XCTAssertEqual(client.connection, .signedOut)
    XCTAssertTrue(client.pending.isEmpty)
  }
}
