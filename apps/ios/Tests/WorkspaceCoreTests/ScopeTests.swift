import Foundation
import XCTest

@testable import WorkspaceCore

final class ScopeTests: XCTestCase {
  private let now = Date(timeIntervalSince1970: 1_000)

  func testSwitchingSamplesKeepsHistoryDMsTasksAndReceiptsWithEachViewer() throws {
    var robin = SampleWindow(.guide)
    var jules = SampleWindow(.press)
    let guide = SampleAccount.guide
    let press = guide.other
    XCTAssertEqual(press.other, guide)
    XCTAssertEqual(jules.navigation.selection, .room(press.home))
    XCTAssertEqual(jules.demo.client.cache.spaces.map(\.id), ["press"])
    XCTAssertNil(jules.demo.client.cache.room("pico-dm"))
    XCTAssertNil(jules.demo.client.cache.room(Sample.thread))
    XCTAssertNil(jules.demo.client.cache.task(Sample.task))
    XCTAssertNil(robin.demo.client.cache.room("reed-dm"))
    XCTAssertNil(robin.demo.client.cache.room(press.home))
    XCTAssertEqual(robin.demo.client.cache.task("paper"), jules.demo.client.cache.task("paper"))
    XCTAssertFalse(jules.demo.canAdvance)
    robin.navigation.open(.room(Sample.thread))
    robin.demo.client.edit(Draft(text: "Private"), in: "pico-dm")
    robin.demo.client.pause()
    robin.demo.client.edit(Draft(text: "Trail changes"), in: Sample.thread)
    robin.demo.send(in: Sample.thread, id: "same-key", now: now)
    let before = robin.demo.client

    jules.navigation.selection = .room("reed-dm")
    jules.demo.client.edit(Draft(text: "Forbidden"), in: "pico-dm")
    XCTAssertEqual(jules.demo.client.draft(in: "pico-dm"), Draft())
    jules.demo.dropNextConfirmation = true
    jules.demo.client.edit(Draft(text: "Two proofs", replyToMessageId: "paper-dm"), in: "reed-dm")
    jules.demo.send(in: "reed-dm", id: "same-key", now: now)
    jules.demo.reconnect(now: now)
    let saved = try XCTUnwrap(jules.demo.client.cache.timeline("reed-dm").last)
    XCTAssertEqual(saved.authorId, press.viewer.account)
    XCTAssertEqual(saved.replyToMessageId, "paper-dm")
    XCTAssertEqual(saved.text, "Two proofs")
    let edit = TaskUpdate(taskId: "reserve", status: "Review", expectedVersion: 1)
    XCTAssertEqual(jules.demo.move(Write(id: "update", input: edit)), .changed)
    XCTAssertEqual(robin.demo.move(Write(id: "update", input: edit)), .unavailable)
    XCTAssertEqual(robin.demo.client, before)
    XCTAssertEqual(robin.navigation.detail, [.room(Sample.thread)])
    robin.demo.reconnect(now: now, resync: true)
    XCTAssertEqual(robin.demo.client.cache.timeline(Sample.thread).last?.text, "Trail changes")
    XCTAssertEqual(robin.demo.client.draft(in: "pico-dm").text, "Private")
    XCTAssertEqual(jules.demo.client.cache.task("reserve")?.status, "Review")
    XCTAssertTrue(jules.demo.client.pending.isEmpty)
    XCTAssertEqual(jules.navigation.selection, .room("reed-dm"))
  }

  func testRemovingOneSpaceEvictsItsRootThreadDraftAndUnsentRowsAlone() {
    let account = SampleAccount.press
    var rows = Sample.snapshot
    rows.conversations.append(
      contentsOf: account.snapshot.conversations.filter { $0.id == account.home })
    rows.messages.append(contentsOf: account.snapshot.timeline(account.home))
    var hears = Sample.hears
    hears.conversations.insert(account.home)
    var client = Workspace(viewer: Sample.viewer, snapshot: rows, hears: hears, position: 40)
    client.pause()
    for room in [Sample.firstRoom, Sample.thread, account.home, "pico-dm"] {
      client.edit(Draft(text: "Queued in \(room)"), in: room)
      XCTAssertTrue(client.enqueue(in: room, id: room))
      client.edit(Draft(text: "Draft in \(room)"), in: room)
    }
    for i in rows.conversations.indices where rows.conversations[i].id == Sample.thread {
      rows.conversations[i].canPost = false
    }
    let first = ResumePage(position: "41", more: true, resync: false, hears: hears, events: [])
    XCTAssertTrue(client.resume(first, after: 40, for: Sample.viewer, refreshed: rows))
    XCTAssertEqual(client.localStatus(in: Sample.thread), "Not sent · Draft")
    XCTAssertNil(client.begin(account.home, now: now))
    hears.spaces.remove("field")
    let last = ResumePage(position: "44", more: false, resync: false, hears: hears, events: [])
    XCTAssertTrue(client.resume(last, after: 41, for: Sample.viewer, refreshed: rows))
    XCTAssertEqual(client.pending.map(\.id), [account.home, "pico-dm"])
    XCTAssertEqual(client.cache.spaces.map(\.id), ["press"])
    XCTAssertEqual(client.cache.tasks.map(\.id), ["paper"])
    XCTAssertTrue(client.cache.replies.isEmpty)
    for room in [Sample.firstRoom, Sample.thread] {
      XCTAssertNil(client.cache.room(room))
      XCTAssertNil(client.localStatus(in: room))
      XCTAssertEqual(client.draft(in: room), Draft())
    }
    for room in [account.home, "pico-dm"] {
      XCTAssertEqual(client.localStatus(in: room), "Waiting to send · Draft")
      XCTAssertEqual(client.draft(in: room).text, "Draft in \(room)")
      XCTAssertEqual(client.begin(room, now: now)?.input.text, "Queued in \(room)")
    }
    client.signOut()
    XCTAssertTrue(client.pending.isEmpty)
    XCTAssertNil(client.localStatus(in: "pico-dm"))
    XCTAssertEqual(client.draft(in: account.home), Draft())
  }

  func testIdenticalRowsFromAnotherAccountSessionOrServerCannotResolveThisOutbox() throws {
    func held(by owner: Viewer) -> Workspace {
      var client = Workspace(
        viewer: owner, snapshot: Sample.snapshot, hears: Sample.hears, position: 40)
      client.edit(Draft(text: "Same"), in: Sample.firstRoom)
      client.enqueue(in: Sample.firstRoom, id: "same-id")
      var rows = Sample.snapshot
      rows.conversations[0].canPost = false
      let page = ResumePage(
        position: "41", more: false, resync: true, hears: Sample.hears, events: [])
      client.resume(page, after: 40, for: owner, refreshed: rows)
      return client
    }
    var current = held(by: Sample.viewer)
    let before = current
    for other in [
      SampleAccount.press.viewer,
      Viewer(server: "other", account: "self", session: "sample"),
      Viewer(server: "local", account: "self", session: "other"),
    ] {
      let foreign = try XCTUnwrap(held(by: other).pending.first)
      XCTAssertFalse(current.resolve(foreign, for: Sample.viewer, action: .dismiss))
      XCTAssertEqual(current, before)
    }
  }

  func testLateTaskCannotReattachAHiddenDiscussionOrChangeSpaces() throws {
    var client = OfflineDemo().client
    var update = try XCTUnwrap(client.cache.task("plants"))
    update.version += 1
    update.threadId = "removed"
    client.receive(update, for: Sample.viewer)
    XCTAssertNil(client.cache.task("plants")?.threadId)
    let before = client
    let moved = WorkItem(
      id: "plants", spaceId: "press", key: "PS-6", title: "Other space", detail: "Other",
      status: "Review", version: 99, choices: Sample.workflow)
    client.receive(moved, for: Sample.viewer)
    update.version += 1
    client.receive(update, for: SampleAccount.press.viewer)
    XCTAssertEqual(client, before)
  }

  func testSigningOutWhilePausedRejectsLateFixtureUpdatesAndErasesAllLocalState() {
    for account in [SampleAccount.guide, .press] {
      var demo = OfflineDemo(account: account)
      demo.dropNextConfirmation = true
      demo.client.edit(Draft(text: "A private draft"), in: account.home)
      XCTAssertEqual(demo.client.localStatus(in: account.home), "Draft")
      demo.send(in: account.home, id: "request", now: now)
      demo.client.edit(Draft(text: "Another draft"), in: account.home)
      demo.client.signOut()
      let empty = demo.client
      demo.reconnect(now: now)
      demo.changePosting(in: account.home, to: true, now: now)
      demo.send(in: account.home, id: "another", now: now)
      demo.client.pause()
      XCTAssertEqual(demo.client, empty)
      XCTAssertNil(demo.client.localStatus(in: account.home))
      XCTAssertEqual(demo.client.cache, Snapshot())
      XCTAssertEqual(demo.client.connection, .signedOut)
    }
  }
}
