import Foundation
import XCTest
@testable import WorkspaceCore

final class ContractTests: XCTestCase {
    // Read the same checked-in contracts the server and browser use. No network or auth.
    private let root = URL(fileURLWithPath: #filePath)
        .deletingLastPathComponent().deletingLastPathComponent() // Tests
        .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()

    func testWritesMatchTheGeneratedPublicOperations() throws {
        let data = try Data(contentsOf: root.appendingPathComponent("docs/api/v2.openapi.json"))
        typealias Object = [String: Any]
        let document = try XCTUnwrap(JSONSerialization.jsonObject(with: data) as? Object)
        let paths = try XCTUnwrap(document["paths"] as? [String: [String: Object]])

        func check<Input: Encodable & Equatable>(_ operation: String, _ input: Input) throws {
            let write = Write(id: "offline-1", input: input)
            let post = try XCTUnwrap(paths["/api/v2/w/{workspace}/ops/\(operation)"]?["post"])
            let parameters = try XCTUnwrap(post["parameters"] as? [Object])
            XCTAssertTrue(parameters.contains {
                $0["in"] as? String == "header" && $0["required"] as? Bool == true
                    && ($0["name"] as? String).map { write.headers[$0] == write.id } == true
            })

            let request = try XCTUnwrap(post["requestBody"] as? Object)
            let content = try XCTUnwrap(request["content"] as? [String: [String: Object]])
            let schema = try XCTUnwrap(content["application/json"]?["schema"])
            let properties = try XCTUnwrap(schema["properties"] as? Object)
            let required = try XCTUnwrap(schema["required"] as? [String])
            let bytes = try JSONEncoder().encode(write.input)
            let body = try XCTUnwrap(JSONSerialization.jsonObject(with: bytes) as? Object)
            XCTAssertTrue(Set(required).isSubset(of: body.keys))
            XCTAssertTrue(Set(body.keys).isSubset(of: properties.keys))
        }

        try check("message_send", MessageSend(conversationId: "room", text: "Yes", replyToMessageId: "m1"))
        try check("task_update", TaskUpdate(taskId: "task", status: "Review", expectedVersion: 2))
    }

    func testReadsTheWebClientsSyntheticChatBurst() throws {
        let path = "apps/web/src/realtime/live/fixtures/chat-burst.jsonl"
        let lines = try String(contentsOf: root.appendingPathComponent(path), encoding: .utf8).split(separator: "\n")
        let frames = try lines.map { try JSONDecoder().decode(LiveFrame.self, from: Data($0.utf8)) }
        let message = try XCTUnwrap(frames.first { $0.event.type == "message.created" })
        XCTAssertEqual(message.type, "event")
        XCTAssertNotNil(Int64(message.position))
        XCTAssertNotNil(message.event.payload.messageId)
        XCTAssertNotNil(message.event.payload.clientMessageId)
        XCTAssertNotNil(message.event.payload.authorActorId)
    }
}
