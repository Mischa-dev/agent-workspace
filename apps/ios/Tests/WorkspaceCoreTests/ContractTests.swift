import Foundation
import XCTest

@testable import WorkspaceCore

final class ContractTests: XCTestCase {
  // Read the same checked-in contracts the server and browser use. No network or auth.
  private let root = URL(fileURLWithPath: #filePath)
    .deletingLastPathComponent().deletingLastPathComponent()  // Tests
    .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()

  func testUnsignedSimulatorTargetBuildsTheSameUniversalAppSources() throws {
    typealias Object = [String: Any]
    let path = "apps/ios/Workspace.xcodeproj/project.pbxproj"
    let bytes = try Data(contentsOf: root.appendingPathComponent(path))
    let project = try XCTUnwrap(
      PropertyListSerialization.propertyList(from: bytes, format: nil) as? Object)
    let objects = try XCTUnwrap(project["objects"] as? [String: Object])
    let targets = objects.values.filter { $0["isa"] as? String == "PBXNativeTarget" }
    XCTAssertEqual(
      Set(targets.compactMap { $0["name"] as? String }), ["Workspace", "WorkspaceUITests"])
    let target = try XCTUnwrap(targets.first { $0["name"] as? String == "Workspace" })
    let groups = try XCTUnwrap(target["fileSystemSynchronizedGroups"] as? [String])
    XCTAssertEqual(
      groups.compactMap { objects[$0]?["path"] as? String }, ["Workspace.swiftpm/Sources"])
    let list = try XCTUnwrap(target["buildConfigurationList"] as? String)
    let configs = try XCTUnwrap(objects[list]?["buildConfigurations"] as? [String])
    XCTAssertFalse(configs.isEmpty)
    for settings in objects.values.compactMap({ $0["buildSettings"] as? Object }) {
      XCTAssertNil(settings["DEVELOPMENT_TEAM"])
    }
    for config in configs {
      let settings = try XCTUnwrap(objects[config]?["buildSettings"] as? Object)
      XCTAssertEqual(settings["TARGETED_DEVICE_FAMILY"] as? String, "1,2")
      XCTAssertEqual(settings["SUPPORTED_PLATFORMS"] as? String, "iphonesimulator")
      XCTAssertEqual(settings["CODE_SIGNING_ALLOWED"] as? String, "NO")
      XCTAssertEqual(settings["CODE_SIGNING_REQUIRED"] as? String, "NO")
    }
  }

  func testWritesMatchTheGeneratedPublicOperations() throws {
    let data = try Data(contentsOf: root.appendingPathComponent("docs/api/v2.openapi.json"))
    typealias Object = [String: Any]
    let document = try XCTUnwrap(JSONSerialization.jsonObject(with: data) as? Object)
    let paths = try XCTUnwrap(document["paths"] as? [String: [String: Object]])

    func check<Input: Encodable & Equatable>(_ operation: String, _ input: Input, expected: Object)
      throws
    {
      let write = Write(id: "offline-1", input: input)
      let post = try XCTUnwrap(paths["/api/v2/w/{workspace}/ops/\(operation)"]?["post"])
      let parameters = try XCTUnwrap(post["parameters"] as? [Object])
      XCTAssertTrue(
        parameters.contains {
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
      XCTAssertEqual(body as NSDictionary, expected as NSDictionary)
      XCTAssertTrue(Set(required).isSubset(of: body.keys))
      for (name, value) in body {
        let field = try XCTUnwrap(properties[name] as? Object)
        let types = try (field["type"] as? [String]) ?? [XCTUnwrap(field["type"] as? String)]
        XCTAssertTrue(
          types.contains(value is String ? "string" : "integer"), "\(operation).\(name)")
      }
    }

    try check(
      "message_send", MessageSend(conversationId: "room", text: "Yes", replyToMessageId: "m1"),
      expected: ["conversationId": "room", "text": "Yes", "replyToMessageId": "m1"])
    try check(
      "message_send", MessageSend(conversationId: "dm", text: "Hello", replyToMessageId: nil),
      expected: ["conversationId": "dm", "text": "Hello"])
    try check(
      "task_update", TaskUpdate(taskId: "task", status: "Review", expectedVersion: 2),
      expected: ["taskId": "task", "status": "Review", "expectedVersion": 2])
  }

  func testReadsTheWebClientsSyntheticChatBurst() throws {
    let path = "apps/web/src/realtime/live/fixtures/chat-burst.jsonl"
    let lines = try String(contentsOf: root.appendingPathComponent(path), encoding: .utf8).split(
      separator: "\n")
    let frames = try lines.map { try JSONDecoder().decode(LiveFrame.self, from: Data($0.utf8)) }
    let message = try XCTUnwrap(frames.first { $0.event.type == "message.created" })
    XCTAssertEqual(message.type, "event")
    XCTAssertNotNil(Int64(message.position))
    XCTAssertNotNil(message.event.payload.messageId)
    XCTAssertNotNil(message.event.payload.clientMessageId)
    XCTAssertNotNil(message.event.payload.authorActorId)
  }
}
