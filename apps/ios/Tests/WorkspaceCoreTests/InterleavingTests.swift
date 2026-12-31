import Foundation
import XCTest

@testable import WorkspaceCore

final class InterleavingTests: XCTestCase {
  // Fixed generator and seeds keep failures reproducible across Swift versions.
  private struct Picker {
    var state: UInt64

    mutating func next(_ count: Int) -> Int {
      state = state &* 6_364_136_223_846_793_005 &+ 1_442_695_040_888_963_407
      return Int((state >> 32) % UInt64(count))
    }
  }

  func testMixedReconnectsAndReviewActionsRespectTheOriginalScopeAndSendCount() {
    for account in [SampleAccount.guide, .press] {
      for seed in 1...300 { runScenario(account: account, seed: seed) }
    }
  }

  private func runScenario(account: SampleAccount, seed: Int) {
    var picker = Picker(state: UInt64(seed))
    var demo = OfflineDemo(account: account)
    let visible = Set(demo.client.cache.conversations.map(\.id))
    let rooms = demo.client.cache.conversations.filter(\.canPost).map(\.id)
    var seen = Set<String>()
    // Give each new draft a distinct marker. A second saved copy is legitimate
    // only if the person explicitly resends an ambiguous write.
    var roomForMarker: [String: String] = [:]
    var allowed: [String: Int] = [:]
    for step in 0..<80 {
      let trace = "\(account.rawValue) seed \(seed), step \(step)"
      let room = rooms[picker.next(rooms.count)]
      let before = demo.client
      let now = Date(timeIntervalSince1970: 1_000 + Double(step))
      let id = "key-\(step)"
      let marker = "item-\(step)"
      switch picker.next(13) {
      case 0, 1, 2:
        let quote = before.cache.timeline(room).first?.id
        demo.client.edit(Draft(text: marker, replyToMessageId: quote), in: room)
        if before.cache.room(room)?.canPost == true {
          roomForMarker[marker] = room
        } else {
          XCTAssertEqual(demo.client, before, trace)
        }
      case 3, 4, 5:
        let body = before.draft(in: room).body
        if before.cache.room(room)?.canPost == true && !body.isEmpty {
          allowed[body, default: 0] += 1
        }
        demo.send(in: room, id: id, now: now)
        demo.send(in: room, id: id, now: now)
      case 6:
        demo.client.pause()
      case 7:
        demo.dropNextConfirmation = true
      case 8:
        let resync = picker.next(2) == 1
        demo.reconnect(now: now, resync: resync)
        demo.reconnect(now: now, resync: resync)
      case 9:
        demo.reconnectAfterExpiry()
      case 10:
        let enabled = before.cache.room(room)?.canPost != true
        demo.changePosting(in: room, to: enabled, now: now)
        XCTAssertEqual(demo.client.draft(in: room), before.draft(in: room), trace)
        if !enabled {
          for old in before.pending
          where old.write.input.conversationId == room && old.firstAttempt == nil {
            XCTAssertTrue(
              demo.client.pending.contains { $0.write == old.write && $0.state == .unsent }, trace)
          }
        }
      case 11:
        let held = before.pending.filter(\.needsDecision)
        guard !held.isEmpty else { break }
        let entry = held[picker.next(held.count)]
        let choices: [Workspace.Recovery] = [.dismiss, .edit, .sendAsNew(id: id)]
        let action = choices[picker.next(choices.count)]
        demo.resolve(entry, action: action, now: now)
        if !demo.client.pending.contains(entry) {
          if case .sendAsNew = action, entry.firstAttempt != nil {
            allowed[entry.write.input.text, default: 0] += 1
          }
          let after = demo.client
          demo.resolve(entry, action: .sendAsNew(id: "late-\(id)"), now: now)
          XCTAssertEqual(after, demo.client, trace)
        }
      default:
        demo.advance(now: now)
      }

      let client = demo.client
      let posted = client.cache.messages.filter { $0.text.hasPrefix("item-") }
      let current = Set(posted.map(\.id))
      XCTAssertEqual(current.count, posted.count, trace)
      XCTAssertTrue(seen.isSubset(of: current), trace)
      seen = current
      XCTAssertEqual(client.viewer, account.viewer, trace)
      XCTAssertEqual(Set(client.cache.conversations.map(\.id)), visible, trace)
      XCTAssertEqual(Set(client.pending.map(\.id)).count, client.pending.count, trace)
      for entry in client.pending {
        XCTAssertEqual(entry.owner, account.viewer, trace)
        XCTAssertEqual(
          roomForMarker[entry.write.input.text], entry.write.input.conversationId, trace)
        XCTAssertEqual(entry.firstAttempt == nil, [.queued, .unsent].contains(entry.state), trace)
      }
      for (text, copies) in Dictionary(grouping: posted, by: \.text) {
        XCTAssertLessThanOrEqual(copies.count, allowed[text, default: 0], trace)
        for saved in copies {
          XCTAssertEqual(saved.authorId, account.viewer.account, trace)
          XCTAssertEqual(roomForMarker[text], saved.conversationId, trace)
        }
      }
    }
  }
}
