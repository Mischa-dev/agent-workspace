import Foundation
import XCTest

@testable import WorkspaceCore

final class StateTests: XCTestCase {
  private let now = Date(timeIntervalSince1970: 42)

  func testIndependentAgentProgressAndLateUpdates() {
    var demo = OfflineDemo()
    let other = demo.client.cache.replies[1]
    demo.client.progress(
      "Old claim", request: "route", agent: "pico", generation: 1, for: Sample.viewer)
    demo.client.progress(
      "Wrong agent", request: "route", agent: "lumen", generation: 2, for: Sample.viewer)
    XCTAssertEqual(demo.client.cache.replies, Sample.snapshot.replies)
    demo.client.progress(
      "At turn five", request: "route", agent: "pico", generation: 2, for: Sample.viewer)
    XCTAssertEqual(demo.client.cache.replies[0].progress, "At turn five")
    XCTAssertEqual(demo.client.cache.replies[1], other)
    demo.client.pause()
    demo.advance(now: now)
    XCTAssertEqual(demo.client.cache.replies[0].label, "Working")
    demo.reconnect(now: now)
    let finished = demo.client.cache.replies[0]
    XCTAssertEqual(finished.label, "Answered")
    demo.client.progress(
      "Too late", request: "route", agent: "pico", generation: 2, for: Sample.viewer)
    XCTAssertEqual(demo.client.cache.replies[0], finished)
    XCTAssertEqual(demo.client.cache.replies[1], other)
    demo.advance(now: now)
    XCTAssertFalse(demo.canAdvance)
    XCTAssertEqual(demo.client.cache.replies[1].label, "Answered")
    XCTAssertEqual(demo.client.cache.timeline(Sample.thread).count, 3)
  }

  func testLinkedTaskAndThreadAgreeAfterAnEditAndRejectStaleVersions() throws {
    var demo = OfflineDemo()
    let original = try XCTUnwrap(demo.client.cache.task(Sample.task))
    let request = try XCTUnwrap(demo.client.cache.message("ask", in: Sample.firstRoom))
    XCTAssertEqual(demo.client.cache.thread(for: request)?.id, original.threadId)
    let update = TaskUpdate(
      taskId: original.id, status: "Review", expectedVersion: original.version)
    XCTAssertEqual(demo.move(Write(id: "edit", input: update)), .changed)
    let stale = TaskUpdate(taskId: original.id, status: "Done", expectedVersion: original.version)
    XCTAssertEqual(demo.move(Write(id: "late", input: stale)), .conflict)
    demo.client.receive(original, for: Sample.viewer)
    demo.reconnect(now: now, resync: true)
    let current = try XCTUnwrap(demo.client.cache.task(Sample.task))
    XCTAssertEqual(current.status, "Review")
    XCTAssertEqual(current.version, original.version + 1)
  }

  func testRetryingAnEditDoesNotReapplyItOrRevertALaterChange() throws {
    var demo = OfflineDemo()
    let review = TaskUpdate(taskId: Sample.task, status: "Review", expectedVersion: 3)
    let done = TaskUpdate(taskId: Sample.task, status: "Done", expectedVersion: 4)
    let first = Write(id: "first", input: review)
    XCTAssertEqual(demo.move(first), .changed)
    XCTAssertEqual(demo.move(Write(id: first.id, input: done)), .conflict)
    XCTAssertEqual(demo.move(Write(id: "second", input: done)), .changed)
    XCTAssertEqual(demo.move(first), .changed)
    demo.reconnect(now: now)
    let current = try XCTUnwrap(demo.client.cache.task(Sample.task))
    XCTAssertEqual(current.status, "Done")
    XCTAssertEqual(current.version, 5)
  }

  func testReadOnlyTaskAndDisconnectedEditDoNotMutateTheCache() {
    var demo = OfflineDemo()
    let original = demo.client.cache
    let readOnly = TaskUpdate(taskId: "paper", status: "Ready", expectedVersion: 4)
    XCTAssertEqual(demo.move(Write(id: "denied", input: readOnly)), .unavailable)
    demo.client.pause()
    let paused = TaskUpdate(taskId: Sample.task, status: "Review", expectedVersion: 3)
    XCTAssertEqual(demo.move(Write(id: "paused", input: paused)), .unavailable)
    XCTAssertEqual(demo.client.cache, original)
  }
}
