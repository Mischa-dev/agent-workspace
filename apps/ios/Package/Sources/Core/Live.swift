import Foundation
import Observation

/// Hears what changes as it happens (docs/contracts/live.md).
///
/// It knows no kind of event. Whatever one says, the ids in it are things
/// that changed, and whoever shows one of them reads it again. So a new event
/// on the server needs nothing here, and a screen can't show a half-applied
/// change.
@MainActor @Observable
public final class Live {
    public enum State: Equatable { case connecting, connected, waiting }
    public private(set) var state = State.connecting
    /// Who is typing or answering in a conversation, by its id.
    public private(set) var activity: [String: Activity] = [:]

    public struct Activity: Equatable {
        public var actorId: String
        /// An agent at work on an answer, rather than someone typing.
        public var isWorking: Bool
        var until: Date
    }

    @ObservationIgnored private let client: Client
    @ObservationIgnored private var clock = 0
    @ObservationIgnored private var changed: [String: Int] = [:]
    @ObservationIgnored private var changedAll = 0
    @ObservationIgnored private var listeners: [UUID: AsyncStream<Void>.Continuation] = [:]
    /// How far this has heard, so a dropped connection picks up from there.
    @ObservationIgnored private var position: String?

    init(client: Client) { self.client = client }

    /// Hears everything after `position`, so nothing falls between the first
    /// reads and the connection. Later it goes by what it has heard.
    func begin(after position: String?) { if self.position == nil { self.position = position } }

    // MARK: What changed

    /// Says something changed: these ids, or everything when `nil`.
    public func touch(_ ids: Set<String>?) {
        clock += 1
        if let ids { for id in ids { changed[id] = clock } } else {
            changedAll = clock
            changed = [:]
        }
        for listener in listeners.values { listener.yield() }
    }

    var now: Int { clock }

    func hasChanged(_ ids: Set<String>, since: Int) -> Bool {
        changedAll > since || ids.contains { changed[$0, default: 0] > since }
    }

    /// Wakes each time something changed. A busy moment is one wake.
    func changes() -> AsyncStream<Void> {
        let id = UUID()
        return AsyncStream(bufferingPolicy: .bufferingNewest(1)) { continuation in
            listeners[id] = continuation
            continuation.onTermination = { [weak self] _ in Task { @MainActor in self?.listeners[id] = nil } }
        }
    }

    // MARK: The connection

    /// Stays connected until cancelled.
    public func run() async {
        var failures = 0
        while !Task.isCancelled {
            state = .connecting
            do {
                try await connect { failures = 0 }
            } catch is SignedOut {
                touch(nil)  // Whoever reads next finds out, and says so.
                return
            } catch {}
            if Task.isCancelled { return }
            state = .waiting
            failures += 1
            try? await Task.sleep(for: .seconds(min(30, 1 << min(failures, 5)) - 1))
        }
    }

    private struct Ticket: Decodable {
        var ticket: String
        var expiresIn: Double
    }

    private func ticket() async throws -> Ticket {
        let query = position.map { [URLQueryItem(name: "after", value: $0)] } ?? []
        return try JSONDecoder().decode(Ticket.self, from: try await client.get("api/v2/live/ticket", query: query))
    }

    private func connect(ready: () -> Void) async throws {
        let first = try await ticket()
        let socket = client.socket("live/v1/socket")
        socket.resume()
        defer { socket.cancel(with: .goingAway, reason: nil) }
        try await socket.send(["type": "hello", "ticket": first.ticket])

        // A ticket runs out; a fresh one goes in before it does. A connection
        // that died without saying so shows by not answering a ping.
        let upkeep = Task { [weak self] in
            var renew = Date.now + first.expiresIn * 0.7
            while true {
                try await Task.sleep(for: .seconds(20))
                do {
                    try await socket.ping()
                    if Date.now > renew, let next = try await self?.ticket() {
                        try await socket.send(["type": "ticket", "ticket": next.ticket])
                        renew = .now + next.expiresIn * 0.7
                    }
                } catch {
                    socket.cancel(with: .goingAway, reason: nil)
                    throw error
                }
            }
        }
        defer { upkeep.cancel() }

        while true {
            guard let frame = try await socket.frame() else { continue }
            switch frame["type"] as? String {
            case "ready":
                state = .connected
                ready()
            case "event":
                if let at = frame["position"] as? String { position = at }
                touch(Self.ids(in: frame["event"] as Any))
            case "ephemeral":
                note(frame)
            case "ticket.stale":
                try await socket.send(["type": "ticket", "ticket": try await ticket().ticket])
            case "resync":
                // Too far behind to hear it all: read everything again from here.
                position = nil
                touch(nil)
                return
            case "ticket.expired", "reconnect", "error":
                return
            default:
                break
            }
        }
    }

    private func note(_ frame: [String: Any]) {
        guard let conversation = frame["conversationId"] as? String else { return }
        let working = frame["kind"] as? String == "reply.live"
        guard working || frame["kind"] as? String == "typing",
            let actor = (frame["agentId"] ?? frame["accountId"]) as? String
        else { return }
        let until = Date.now + (working ? 20 : 6)
        activity[conversation] = Activity(actorId: actor, isWorking: working, until: until)
        Task {
            try? await Task.sleep(for: .seconds(until.timeIntervalSinceNow))
            if activity[conversation]?.until == until { activity[conversation] = nil }
        }
    }

    /// Every id an event names, except who did it and which workspace it was
    /// in: those are on everything, so they say nothing about what changed.
    nonisolated static func ids(in value: Any) -> Set<String> {
        switch value {
        case let object as [String: Any]:
            object.reduce(into: []) { ids, entry in
                let key = entry.key.lowercased()
                if key.hasSuffix("actorid") || key.hasSuffix("accountid") || key == "workspaceid" || key == "organizationid" { return }
                ids.formUnion(self.ids(in: entry.value))
            }
        case let list as [Any]: list.reduce(into: []) { $0.formUnion(self.ids(in: $1)) }
        case let text as String where UUID(uuidString: text) != nil: [text.lowercased()]
        default: []
        }
    }
}

extension URLSessionWebSocketTask {
    fileprivate func send(_ frame: [String: String]) async throws {
        try await send(.string(String(decoding: JSONSerialization.data(withJSONObject: frame), as: UTF8.self)))
    }

    fileprivate func ping() async throws {
        try await withCheckedThrowingContinuation { (done: CheckedContinuation<Void, Error>) in
            sendPing { error in if let error { done.resume(throwing: error) } else { done.resume() } }
        }
    }

    fileprivate func frame() async throws -> [String: Any]? {
        let data =
            switch try await receive() {
            case .string(let text): Data(text.utf8)
            case .data(let data): data
            @unknown default: Data()
            }
        return try? JSONSerialization.jsonObject(with: data) as? [String: Any]
    }
}
