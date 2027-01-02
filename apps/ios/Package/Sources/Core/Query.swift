import Foundation
import Observation

/// One read, kept current: what was last seen at once, then the server's
/// answer, then again whenever something it names changes. Every screen is
/// one or two of these.
@MainActor @Observable
public final class Query<Op: Operation> {
    public private(set) var answer: Op.Answer?
    /// Why the last read failed. What was read before stays.
    public private(set) var problem: String?
    public let operation: Op

    @ObservationIgnored private let session: Session
    @ObservationIgnored private var ids: Set<String> = []
    /// How long to leave between reads of something that keeps changing.
    @ObservationIgnored private let pause: Duration

    public init(_ operation: Op, in session: Session, pause: Duration = .milliseconds(300)) {
        self.operation = operation
        self.session = session
        self.pause = pause
    }

    /// Reads, and keeps reading as things change, until cancelled. For a view's `.task`.
    public func follow() async {
        let live = session.live
        let changes = live.changes()
        var seen = live.now
        if answer == nil, let kept = session.cache.read(operation) { take(kept) }
        await load()
        for await _ in changes {
            guard live.hasChanged(ids, since: seen) else { continue }
            seen = live.now
            await load()
            try? await Task.sleep(for: pause)
        }
    }

    public func load() async {
        do {
            let data = try await session.client.answer(to: operation)
            take(data)
            session.cache.write(operation, data)
            problem = nil
        } catch is CancellationError {
        } catch let error as URLError where error.code == .cancelled {
        } catch {
            if error is Refusal {
                // No longer ours to see: what was kept goes too.
                session.cache.remove(operation)
                answer = nil
            }
            problem = words(for: error)
            session.heard(error)
        }
    }

    private func take(_ data: Data) {
        guard let new = try? Client.read(Op.self, from: data) else {
            if answer == nil { problem = words(for: CocoaError(.coderInvalidValue)) }
            return
        }
        if new != answer { answer = new }
        ids = Live.ids(in: (try? JSONSerialization.jsonObject(with: data)) ?? [])
        ids.formUnion(Live.ids(in: (try? JSONSerialization.jsonObject(with: JSONEncoder().encode(operation))) ?? []))
    }
}

/// The last answers, so a screen has something to show at once and without a
/// connection. The system may clear it; signing out does.
public struct Cache: Sendable {
    let folder: URL

    public init(folder: URL = .cachesDirectory.appending(path: "answers")) {
        self.folder = folder
    }

    func read<Op: Operation>(_ operation: Op) -> Data? { try? Data(contentsOf: file(operation)) }

    func write<Op: Operation>(_ operation: Op, _ data: Data) {
        try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        try? data.write(to: file(operation), options: .keptPrivate)
    }

    func remove<Op: Operation>(_ operation: Op) { try? FileManager.default.removeItem(at: file(operation)) }

    public func clear() { try? FileManager.default.removeItem(at: folder) }

    private func file<Op: Operation>(_ operation: Op) -> URL {
        let encoder = JSONEncoder()
        encoder.outputFormatting = .sortedKeys
        let arguments = (try? encoder.encode(operation)) ?? Data()
        return folder.appending(path: "\(Op.name)-\(digest(arguments)).json")
    }
}
