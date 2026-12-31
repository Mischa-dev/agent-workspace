import Foundation
import XCTest
@testable import WorkspaceCore

final class DeliveryTests: XCTestCase {
    private let now = Date(timeIntervalSince1970: 20_000)
    private let room = Sample.firstRoom

    func testDoubleTapAndDoubleDispatchConsumeExactlyOneDraft() throws {
        var client = OfflineDemo().client
        client.edit(Draft(text: " \n"), in: room)
        XCTAssertFalse(client.enqueue(in: room, id: "blank"))
        client.edit(Draft(text: "  Yes  ", replyToMessageId: "quick"), in: room)
        XCTAssertTrue(client.enqueue(in: room, id: "first"))
        XCTAssertFalse(client.enqueue(in: room, id: "second-tap"))
        let write = try XCTUnwrap(client.begin("first", now: now))
        XCTAssertEqual(write.input, MessageSend(conversationId: room, text: "Yes", replyToMessageId: "quick"))
        XCTAssertNil(client.begin("first", now: now))
        client.pause()
        XCTAssertNil(client.begin("first", now: now))
        XCTAssertEqual(client.pending.first?.state, .unconfirmed)
        XCTAssertEqual(client.pending.first?.write, write)
    }

    func testIdenticalTextIsAllowedOnSeparateSendsButAKeyCannotChangeItsInput() {
        var demo = OfflineDemo()
        for key in ["one", "two"] {
            demo.client.edit(Draft(text: "Again"), in: room)
            demo.send(in: room, id: key, now: now)
        }
        demo.client.edit(Draft(text: "Different"), in: room)
        demo.send(in: room, id: "one", now: now)
        XCTAssertEqual(demo.client.draft(in: room).body, "Different")
        XCTAssertEqual(demo.client.cache.timeline(room).filter { $0.text == "Again" }.count, 2)
    }

    func testLostConfirmationThenReplayOrFullResyncProducesOneMessage() {
        for resync in [false, true] {
            var demo = OfflineDemo()
            demo.dropNextConfirmation = true
            demo.client.edit(Draft(text: "Check twice", replyToMessageId: "answer"), in: room)
            demo.send(in: room, id: "request", now: now)
            XCTAssertEqual(demo.client.connection, .paused)
            XCTAssertEqual(demo.client.pending.map(\.state), [.unconfirmed])
            demo.client.edit(Draft(text: "Follow up"), in: room)
            demo.send(in: room, id: "queued", now: now)
            XCTAssertEqual(demo.client.pending.map(\.state), [.unconfirmed, .queued])
            for _ in 0..<59 { demo.reconnect(now: now, resync: resync) }
            let sent = demo.client.cache.timeline(room).suffix(2)
            XCTAssertEqual(sent.map(\.text), ["Check twice", "Follow up"])
            XCTAssertEqual(sent.first?.replyToMessageId, "answer")
            XCTAssertEqual(demo.client.cache.timeline(room).count, Sample.snapshot.timeline(room).count + 2)
            XCTAssertTrue(demo.client.pending.isEmpty)
        }
    }

    func testRetryUsesTheOriginalWriteAndNeverExtendsTheReceiptWindow() throws {
        var client = OfflineDemo().client
        client.edit(Draft(text: "Original"), in: room)
        client.enqueue(in: room, id: "request")
        let first = try XCTUnwrap(client.begin("request", now: now))
        for elapsed in [1, 60, 86_399, 86_400, 86_401] {
            client.pause()
            let page = ResumePage(position: "40", more: false, resync: true, hears: Sample.hears, events: [])
            client.resume(page, after: 40, for: Sample.viewer, refreshed: Sample.snapshot)
            let retry = client.begin("request", now: now.addingTimeInterval(Double(elapsed)))
            XCTAssertEqual(retry, elapsed < 86_400 ? first : nil)
        }
        XCTAssertEqual(client.pending.first?.state, .needsReview)
    }

    func testDraftAndQuoteBelongToOneRoomAndRespectPostCapability() {
        var client = OfflineDemo().client
        client.edit(Draft(text: "Map", replyToMessageId: "quick"), in: room)
        client.edit(Draft(text: "Separate"), in: Sample.thread)
        client.edit(Draft(text: "Cross-room", replyToMessageId: "quick"), in: Sample.thread)
        client.edit(Draft(text: "No"), in: "bulletin")
        XCTAssertEqual(client.draft(in: room).replyToMessageId, "quick")
        XCTAssertEqual(client.draft(in: Sample.thread), Draft(text: "Separate"))
        XCTAssertEqual(client.draft(in: "bulletin"), Draft())
        XCTAssertFalse(client.enqueue(in: "bulletin", id: "no"))
    }
}
