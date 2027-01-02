import Foundation
import Testing

@testable import Core

/// A message is never lost and never sent twice.
@MainActor @Suite struct SendingTests {
    let sent = #"{"outcome":"ok","value":{"conversationId":"c","idempotentReplay":false,"messageId":"m1","sentAt":"","sequence":1,"text":""}}"#

    @Test func aLostAnswerIsAskedForAgainWithTheSameKey() async {
        let calls = Calls()
        let session = session { [sent] call in
            // The message arrived, but the answer didn't come back.
            if calls.add(call) == 1 { throw URLError(.networkConnectionLost) }
            return (200, sent)
        }
        session.outbox.send("Hello", to: .conversation("c"))
        await session.outbox.flush()
        await settle { calls.all.count == 1 }
        #expect(session.outbox.items.count == 1)
        #expect(session.outbox.items[0].problem == nil, "still on its way, not failed")
        await session.outbox.flush()
        #expect(calls.all.count == 2)
        #expect(Set(calls.all.map(\.key)).count == 1)
        #expect(session.outbox.items[0].messageId == "m1")

        // It stays until the conversation shows it, then goes.
        session.outbox.settle(["something else"])
        #expect(session.outbox.items.count == 1)
        session.outbox.settle(["m1"])
        #expect(session.outbox.items.isEmpty)
    }

    @Test func aClosedAppKeepsWhatWasWaiting() async {
        let folder = someFolder()
        let offline = session({ _ in throw URLError(.notConnectedToInternet) }, in: folder)
        offline.outbox.send("Kept", to: .task("t"))
        await offline.outbox.flush()
        let again = Outbox(file: folder.appending(path: "outbox.json"))
        #expect(again.items.map(\.text) == ["Kept"])
        #expect(again.items.map(\.id) == offline.outbox.items.map(\.id), "with its key")
    }

    @Test func aRefusalIsShownAndWaitsForThePerson() async {
        let calls = Calls()
        let session = session { call in
            _ = calls.add(call)
            return (403, #"{"outcome":"permission_denied","message":"You can read here, not write."}"#)
        }
        session.outbox.send("No", to: .conversation("c"))
        await session.outbox.flush()
        await settle { session.outbox.items.first?.problem != nil }
        #expect(session.outbox.items[0].problem == "You can read here, not write.")
        await session.outbox.flush()
        #expect(calls.all.count == 1, "not tried again by itself")
        session.outbox.drop(session.outbox.items[0])
        #expect(session.outbox.items.isEmpty)
    }

    @Test func aKeyTheServerMayHaveForgottenIsNotReused() async throws {
        let folder = someFolder()
        var old = Outbox.Item(place: .conversation("c"), text: "Old", content: MessageContent(version: 1, nodes: []))
        old.at = .now - 24 * 3600
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        try JSONEncoder().encode([old]).write(to: folder.appending(path: "outbox.json"))
        let calls = Calls()
        let session = session({ [sent] call in _ = calls.add(call); return (200, sent) }, in: folder)
        await session.outbox.flush()
        #expect(calls.all.isEmpty)
        #expect(session.outbox.items[0].problem != nil)
        session.outbox.retry(session.outbox.items[0])
        await settle { calls.all.count == 1 }
        #expect(calls.all.map(\.key) != [old.id], "a new message, with a new key")
    }

    @Test func writesCarryWhatTheServerAsksFor() async throws {
        let calls = Calls()
        let session = session { [sent] call in _ = calls.add(call); return (200, sent) }
        _ = try await session.client.run(MessageSend(conversationId: "c"), key: "k")
        let call = try #require(calls.all.first)
        #expect(call.path == "/api/v2/w/acme/ops/message_send")
        #expect(call.key == "k")
        let headers = Dictionary(uniqueKeysWithValues: call.headers.map { ($0.key.lowercased(), $0.value) })
        #expect(headers["x-csrf-token"] == "token")
        #expect(headers["cookie"] == "agent_workspace_session=secret; agent_workspace_csrf=token")
        #expect(headers["origin"] == "https://\(session.account.server.host()!)")
    }

    @Test func mentionsAreSentAsThePersonPicked() {
        let people = [
            PersonFound(id: "1", name: "Rook", handle: "rook", kind: "agent"),
            PersonFound(id: "2", name: "Rook Two", handle: "rook-two", kind: "agent"),
        ]
        func kinds(_ text: String) -> [String] { Outbox.nodes(text, mentions: people).map { $0.actorId ?? $0.text ?? "" } }
        #expect(kinds("@rook can you look?") == ["1", " can you look?"])
        #expect(kinds("Ask @rook-two, then @rook") == ["Ask ", "2", ", then ", "1"])
        #expect(kinds("me@rook.example and @rooks") == ["me@rook.example and @rooks"])
    }

    private func settle(_ done: () -> Bool) async {
        for _ in 0..<200 where !done() { try? await Task.sleep(for: .milliseconds(10)) }
    }
}
