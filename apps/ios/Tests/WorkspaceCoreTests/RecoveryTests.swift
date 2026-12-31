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

  func testRecoverWithNewIDWhileKeepingDraftAndNoSecondWriteOnRepeatedAction() throws {
    var demo = OfflineDemo()
    demo.client.pause()
    demo.client.edit(Draft(text: "Queued", replyToMessageId: "answer"), in: room)
    demo.send(in: room, id: "old", now: now)
    let draft = Draft(text: "Next")
    demo.client.edit(draft, in: room)
    demo.changePosting(in: room, to: false, now: now)
    let held = try XCTUnwrap(demo.client.pending.first)
    XCTAssertEqual(held.state, .unsent)
    let send = Workspace.Recovery.sendAsNew(id: "new")
    for action in [send, .edit] {
      demo.resolve(held, action: action, now: now)
      XCTAssertEqual(demo.client.pending, [held])
    }
    demo.changePosting(in: room, to: true, now: now)
    for action in [Workspace.Recovery.edit, .sendAsNew(id: ""), .sendAsNew(id: "old")] {
      demo.resolve(held, action: action, now: now)
      XCTAssertEqual(demo.client.pending, [held])
    }
    demo.resolve(held, action: send, now: now)
    demo.resolve(held, action: .sendAsNew(id: "extra"), now: now)
    demo.reconnect(now: now, resync: true)
    XCTAssertTrue(demo.client.pending.isEmpty)
    XCTAssertEqual(demo.client.draft(in: room), draft)
    let posted = demo.client.cache.timeline(room).filter { $0.text == "Queued" }
    XCTAssertEqual(posted.map(\.replyToMessageId), ["answer"])
    for key in ["new", "old"] {
      XCTAssertFalse(demo.client.enqueue(in: room, id: key))
    }
    demo.changePosting(in: "bulletin", to: true, now: now)
    XCTAssertEqual(demo.client.cache.room("bulletin")?.canPost, false)
  }

  func testVanishedQuoteRequiresExplicitEditOrDismissAndPreservesOtherQueueEntries() throws {
    var client = OfflineDemo().client
    client.pause()
    for id in ["gone", "keep"] {
      client.edit(Draft(text: id, replyToMessageId: id == "gone" ? "answer" : "ask"), in: room)
      client.enqueue(in: room, id: id)
    }
    var source = Sample.snapshot
    source.messages.removeAll { $0.id == "answer" }
    let page = ResumePage(
      position: "41", more: false, resync: true, hears: Sample.hears, events: [])
    XCTAssertTrue(client.resume(page, after: 40, for: Sample.viewer, refreshed: source))
    let held = try XCTUnwrap(client.pending.first)
    XCTAssertEqual(client.pending.map(\.state), [.unsent, .queued])
    XCTAssertNil(client.begin(held.id, now: now))
    XCTAssertFalse(client.resolve(held, for: Sample.viewer, action: .sendAsNew(id: "new")))
    XCTAssertTrue(client.resolve(held, for: Sample.viewer, action: .edit))
    XCTAssertEqual(client.draft(in: room), Draft(text: "gone"))
    XCTAssertEqual(client.pending.map(\.id), ["keep"])
    XCTAssertNotNil(client.begin("keep", now: now))
  }

  func testExpiredSendStaysForReviewUntilDismissedOrExplicitlySentAsNew() throws {
    for resend in [false, true] {
      var demo = OfflineDemo()
      demo.reconnectAfterExpiry()
      demo.dropNextConfirmation = true
      demo.client.edit(Draft(text: "The legend", replyToMessageId: "ask"), in: room)
      demo.send(in: room, id: "original", now: now)
      let waiting = try XCTUnwrap(demo.client.pending.first)
      XCTAssertEqual(demo.client.localStatus(in: room), "Awaiting confirmation")
      demo.resolve(waiting, action: .dismiss, now: now)
      XCTAssertEqual(demo.client.pending, [waiting])
      demo.reconnectAfterExpiry()
      let expired = try XCTUnwrap(demo.client.pending.first)
      XCTAssertEqual(expired.state, .needsReview)
      XCTAssertEqual(demo.client.localStatus(in: room), "Check delivery")
      for _ in 0..<59 { demo.reconnect(now: now) }
      XCTAssertEqual(demo.client.pending, [expired])
      XCTAssertEqual(demo.client.cache.timeline(room).filter { $0.text == "The legend" }.count, 1)
      demo.resolve(expired, action: .edit, now: now)
      XCTAssertEqual(demo.client.pending, [expired])
      let action: Workspace.Recovery = resend ? .sendAsNew(id: "new") : .dismiss
      demo.resolve(expired, action: action, now: now)
      demo.resolve(expired, action: .sendAsNew(id: "again"), now: now)
      demo.reconnect(now: now)
      XCTAssertTrue(demo.client.pending.isEmpty)
      XCTAssertNil(demo.client.localStatus(in: room))
      let saved = demo.client.cache.timeline(room).filter { $0.text == "The legend" }
      XCTAssertEqual(saved.count, resend ? 2 : 1)
      XCTAssertTrue(saved.allSatisfy { $0.replyToMessageId == "ask" })
    }
  }

  func testLateReceiptStopsResendEvenWithAStaleReviewDialog() throws {
    var client = OfflineDemo().client
    client.edit(Draft(text: "Save"), in: room)
    client.enqueue(in: room, id: "old")
    let write = try XCTUnwrap(client.begin("old", now: now))
    client.pause()
    refresh(&client, canPost: false)
    let entry = try XCTUnwrap(client.pending.first)
    XCTAssertEqual(entry.state, .needsReview)
    refresh(&client, canPost: true)
    let other = Viewer(server: "local", account: "other", session: "sample")
    XCTAssertFalse(client.resolve(entry, for: other, action: .dismiss))
    XCTAssertFalse(client.resolve(entry, for: other, action: .sendAsNew(id: "new")))
    client.pause()
    XCTAssertFalse(client.resolve(entry, for: Sample.viewer, action: .sendAsNew(id: "new")))
    refresh(&client, canPost: true)
    let message = Message(
      id: "saved", conversationId: room, sequence: 5, authorId: Sample.viewer.account,
      author: "You", time: "Now", text: "Save")
    client.confirm(write, message: message, for: Sample.viewer)
    XCTAssertFalse(client.resolve(entry, for: Sample.viewer, action: .sendAsNew(id: "new")))
    XCTAssertEqual(client.cache.timeline(room).last, message)
    XCTAssertTrue(client.pending.isEmpty)
  }

  func testAccessChangeAndLostConfirmationReconcileBeforeRecoveryOrReplay() throws {
    // Exercise the same flow in a channel, thread and direct message. The
    // acknowledgement is delayed while a separate write and a draft are made.
    for (room, quote) in [(room, "answer"), (Sample.thread, "detail"), ("pico-dm", "dm")] {
      for shouldEdit in [false, true] {
        var demo = OfflineDemo()
        demo.dropNextConfirmation = true
        demo.client.edit(Draft(text: "First"), in: room)
        demo.send(in: room, id: "saved", now: now)
        let reply = Draft(text: "Second", replyToMessageId: quote)
        demo.client.edit(reply, in: room)
        demo.send(in: room, id: "held", now: now)
        demo.changePosting(in: room, to: false, now: now)
        XCTAssertEqual(demo.client.pending.map(\.id), ["held"])
        let held = try XCTUnwrap(demo.client.pending.first)
        XCTAssertEqual(held.state, .unsent)
        demo.changePosting(in: room, to: true, now: now)
        if shouldEdit {
          demo.resolve(held, action: .edit, now: now)
          XCTAssertEqual(demo.client.draft(in: room), reply)
          demo.send(in: room, id: "new", now: now)
        } else {
          demo.dropNextConfirmation = true
          demo.resolve(held, action: .sendAsNew(id: "new"), now: now)
          XCTAssertEqual(demo.client.pending.map(\.id), ["new"])
        }
        for step in 0..<59 {
          demo.reconnect(now: now.addingTimeInterval(Double(step)), resync: step.isMultiple(of: 2))
        }
        let timeline = demo.client.cache.timeline(room)
        XCTAssertEqual(timeline.count, Sample.snapshot.timeline(room).count + 2)
        XCTAssertEqual(timeline.suffix(2).map(\.text), ["First", "Second"])
        XCTAssertEqual(timeline.last?.replyToMessageId, quote)
        XCTAssertNil(demo.client.localStatus(in: room))
      }
    }
  }
}
