import Foundation
import XCTest

@testable import WorkspaceCore

final class ReconciliationTests: XCTestCase {
  private let owner = Sample.viewer
  private let now = Date(timeIntervalSince1970: 100)
  private let room = Sample.firstRoom

  private func frame(_ message: Message, key: String, at position: Int) -> LiveFrame {
    let payload = LiveFrame.Payload(
      conversationId: message.conversationId, messageId: message.id,
      authorActorId: message.authorId, clientMessageId: key)
    let event = LiveFrame.Event(
      eventID: "event-\(position)", type: "message.created", payload: payload)
    return LiveFrame(type: "event", position: String(position), event: event)
  }

  func testReconnectInterruptedDuringTheFirstQueuedSendKeepsOtherRoomsInOrder() {
    let rooms = [room, Sample.thread, "pico-dm"]
    for resync in [false, true] {
      var demo = OfflineDemo()
      demo.dropNextConfirmation = true
      demo.client.pause()
      for room in rooms {
        demo.client.edit(Draft(text: "Same words"), in: room)
        demo.send(in: room, id: room, now: now)
        demo.client.edit(Draft(text: "Draft for \(room)"), in: room)
      }
      let waiting = demo.client
      for _ in 0..<2 {
        XCTAssertTrue(demo.canAdvance)
        demo.advance(now: now)
      }
      XCTAssertFalse(demo.canAdvance)
      demo.advance(now: now)
      XCTAssertEqual(demo.client, waiting)
      demo.reconnect(now: now)
      XCTAssertEqual(demo.client.connection, .paused)
      XCTAssertEqual(demo.client.pending.map(\.state), [.unconfirmed, .queued, .queued])
      XCTAssertEqual(demo.client.pending.map(\.id), rooms)
      XCTAssertEqual(
        demo.client.cache.timeline(Sample.thread).suffix(2).map(\.authorId),
        [
          "pico", "lumen",
        ])
      demo.reconnect(now: now, resync: resync)
      demo.reconnect(now: now, resync: !resync)
      XCTAssertTrue(demo.client.pending.isEmpty)
      for room in rooms {
        let messages = demo.client.cache.timeline(room)
        XCTAssertEqual(messages.filter { $0.text == "Same words" }.count, 1)
        XCTAssertEqual(messages.last?.authorId, owner.account)
        XCTAssertEqual(demo.client.draft(in: room).text, "Draft for \(room)")
      }
    }
  }

  func testEveryOrderingOfReceiptsAndReplayConvergesOnTheSameTimeline() throws {
    // Two intentionally identical messages. Their replies, duplicate live
    // frames and high-water mark may be observed in any order.
    var original = OfflineDemo().client
    var rows = Sample.snapshot
    var writes: [Write<MessageSend>] = []
    var messages: [Message] = []
    var frames: [LiveFrame] = []
    for index in 0..<2 {
      let key = "request-\(index)"
      original.edit(Draft(text: "Same"), in: room)
      XCTAssertTrue(original.enqueue(in: room, id: key))
      writes.append(try XCTUnwrap(original.begin(key, now: now)))
      let message = Message(
        id: "post-\(index)", conversationId: room, sequence: 5 + index,
        authorId: owner.account, author: "You", time: "Now", text: "Same")
      messages.append(message)
      rows.messages.append(message)
      frames.append(frame(message, key: key, at: 41 + index))
    }
    original.pause()
    for a in 0..<3 {
      for b in 0..<3 where a != b {
        var client = original
        let page = ResumePage(
          position: "47", more: false, resync: false, hears: Sample.hears,
          events: [frames[1], frames[1], frames[0], frames[0]])
        for step in [a, b, 3 - a - b] {
          if step == 2 {
            XCTAssertTrue(client.resume(page, after: 40, for: owner, refreshed: rows))
          } else {
            client.confirm(writes[step], message: messages[step], for: owner)
          }
        }
        XCTAssertEqual(client.position, 47)
        XCTAssertEqual(client.cache.timeline(room), rows.timeline(room))
        XCTAssertTrue(client.pending.isEmpty)
        XCTAssertFalse(client.resume(page, after: 40, for: owner, refreshed: Sample.snapshot))
        XCTAssertEqual(client.cache.timeline(room), rows.timeline(room))
      }
    }
  }

  func testAnotherAuthorRoomOrPositionCannotConfirmASendByKeyAlone() throws {
    var client = OfflineDemo().client
    client.edit(Draft(text: "Check the author"), in: room)
    client.enqueue(in: room, id: "id")
    _ = try XCTUnwrap(client.begin("id", now: now))
    client.pause()
    let other = try XCTUnwrap(client.cache.message("answer", in: room))
    let unrelated = Message(
      id: "elsewhere", conversationId: "pico-dm", sequence: 2,
      authorId: owner.account, author: "You", time: "Now", text: "Other")
    let previous = try XCTUnwrap(client.cache.message("quick", in: room))
    var rows = Sample.snapshot
    rows.messages.append(unrelated)
    let events = [
      frame(other, key: "id", at: 41), frame(unrelated, key: "id", at: 42),
      frame(previous, key: "id", at: 40), frame(previous, key: "id", at: 44),
    ]
    let page = ResumePage(
      position: "43", more: false, resync: false, hears: Sample.hears, events: events)
    client.resume(page, after: 40, for: owner, refreshed: rows)
    XCTAssertEqual(client.pending.map(\.state), [.unconfirmed])
    XCTAssertNil(client.begin("id", now: now.addingTimeInterval(-1)))
    XCTAssertEqual(client.pending.map(\.state), [.needsReview])
  }
}
