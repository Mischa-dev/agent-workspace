import CryptoKit
import Foundation
import Observation

func digest(_ data: Data) -> String { SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined() }

extension Data.WritingOptions {
    #if os(iOS)
        /// Unreadable until the device has been unlocked once.
        static let keptPrivate: Self = [.atomic, .completeFileProtectionUntilFirstUserAuthentication]
    #else
        static let keptPrivate: Self = .atomic
    #endif
}

/// Messages on their way. Each is kept on disk from the tap on Send until the
/// server has it, and always sent with the same key, so a lost answer or a
/// closed app neither loses a message nor sends it twice.
@MainActor @Observable
public final class Outbox {
    public enum Place: Codable, Hashable, Sendable { case conversation(String), task(String) }

    public struct Item: Codable, Hashable, Identifiable, Sendable {
        /// Also the key the server knows this write by.
        public var id = UUID().uuidString
        public var place: Place
        public var text: String
        public var content: MessageContent
        public var replyTo: String?
        public var at = Date.now
        /// Why it was refused. It waits for the person to try again or drop it.
        public var problem: String?
        /// The message it became, until the conversation shows that.
        public var messageId: String?
    }

    public private(set) var items: [Item] = []

    @ObservationIgnored private let file: URL
    @ObservationIgnored private var sending = false
    @ObservationIgnored weak var session: Session?

    /// The server remembers a key for a day. Later, the same key could send
    /// the message a second time, so that is for the person to decide.
    static let keyLasts: TimeInterval = 23 * 3600

    public init(file: URL = .applicationSupportDirectory.appending(path: "outbox.json")) {
        self.file = file
        items = (try? JSONDecoder().decode([Item].self, from: Data(contentsOf: file))) ?? []
    }

    public func items(in place: Place) -> [Item] { items.filter { $0.place == place } }

    public func send(_ text: String, mentions: [PersonFound] = [], replyTo: String? = nil, to place: Place) {
        let content = MessageContent(version: 1, nodes: Self.nodes(text, mentions: mentions))
        items.append(Item(place: place, text: text, content: content, replyTo: replyTo))
        save()
        Task { await flush() }
    }

    public func retry(_ item: Item) {
        guard let index = items.firstIndex(where: { $0.id == item.id }) else { return }
        // The old key may be forgotten by now; a refused write never happened.
        items[index].id = UUID().uuidString
        items[index].at = .now
        items[index].problem = nil
        save()
        Task { await flush() }
    }

    public func drop(_ item: Item) {
        items.removeAll { $0.id == item.id }
        save()
    }

    /// Sends what is waiting, oldest first, until something can't get through.
    public func flush() async {
        guard !sending, let session else { return }
        sending = true
        defer { sending = false }
        while let item = items.first(where: { $0.problem == nil && $0.messageId == nil }) {
            do {
                if Date.now.timeIntervalSince(item.at) > Self.keyLasts {
                    throw Refusal(outcome: "expired", message: "This may not have been sent. Check before you send it again.")
                }
                let (made, place) = try await deliver(item, with: session.client)
                update(item.id) { $0.messageId = made }
                session.live.touch([place])
            } catch where isPassing(error) {
                return
            } catch is CancellationError {
                return
            } catch is SignedOut {
                session.heard(SignedOut())
                return
            } catch {
                update(item.id) { $0.problem = words(for: error) }
            }
        }
    }

    private func deliver(_ item: Item, with client: Client) async throws -> (String, String) {
        switch item.place {
        case .conversation(let id):
            let send = MessageSend(conversationId: id, content: item.content, replyToMessageId: item.replyTo)
            return (try await client.run(send, key: item.id).messageId, id.lowercased())
        case .task(let id):
            let send = TaskCommentCreate(taskId: id, content: item.content)
            return (try await client.run(send, key: item.id).resultId, id.lowercased())
        }
    }

    /// Forgets the ones the screen now shows as messages.
    public func settle(_ shown: Set<String>) {
        let before = items.count
        items.removeAll { $0.messageId.map(shown.contains) ?? false }
        if items.count != before { save() }
    }

    public func clear() {
        items = []
        try? FileManager.default.removeItem(at: file)
    }

    private func update(_ id: String, _ change: (inout Item) -> Void) {
        guard let index = items.firstIndex(where: { $0.id == id }) else { return }
        change(&items[index])
        save()
    }

    private func save() {
        try? FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
        // Ones already sent needn't outlive the app.
        try? JSONEncoder().encode(items.filter { $0.messageId == nil }).write(to: file, options: .keptPrivate)
    }

    /// Splits what was typed into words and the people picked while typing.
    /// A mention is sent as the account it names, so agents hear it too.
    nonisolated static func nodes(_ text: String, mentions: [PersonFound]) -> [MessageNode] {
        var nodes: [MessageNode] = []
        var words = ""
        var rest = Substring(text)
        let people = mentions.sorted { $0.handle.count > $1.handle.count }
        while let character = rest.first {
            let startsWord = words.last.map { !$0.isLetter && !$0.isNumber } ?? true
            if character == "@", startsWord,
                let person = people.first(where: { person in
                    rest.dropFirst().hasPrefix(person.handle)
                        && !(rest.dropFirst(1 + person.handle.count).first.map { $0.isLetter || $0.isNumber || $0 == "_" || $0 == "-" } ?? false)
                })
            {
                if !words.isEmpty { nodes.append(MessageNode(type: "text", text: words)) }
                words = ""
                nodes.append(MessageNode(type: "mention", actorId: person.id))
                rest = rest.dropFirst(1 + person.handle.count)
            } else {
                words.append(character)
                rest = rest.dropFirst()
            }
        }
        if !words.isEmpty { nodes.append(MessageNode(type: "text", text: words)) }
        return nodes
    }
}
