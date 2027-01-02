import Core
import SwiftUI

struct ConversationScreen: View {
    let id: String
    @State private var recent: Query<ConversationGet>
    @State private var older: [MessageItem] = []
    @State private var olderCursor: String?
    @State private var isLoadingOlder = false
    @State private var replyingTo: MessageItem?
    @State private var problem: String?
    @State private var readUpTo = 0
    @Environment(Session.self) private var session
    @Environment(\.go) private var go
    @Environment(\.scenePhase) private var phase

    init(id: String, session: Session) {
        self.id = id
        recent = Query(ConversationGet(conversationId: id, limit: 50), in: session)
    }

    var body: some View {
        ScrollView {
            LazyVStack(alignment: .leading, spacing: 14) {
                if cursor != nil {
                    Button("Show older messages", action: loadOlder)
                        .frame(maxWidth: .infinity).disabled(isLoadingOlder)
                }
                ForEach(messages, id: \.sequence) { message in
                    MessageRow(message: message, react: react, reply: { replyingTo = message }, openThread: openThread)
                }
                ForEach(waiting) { OutboxRow(item: $0) }
                if let activity { Text(activity).font(.footnote).foregroundStyle(.quiet) }
            }
            .padding()
            .frame(maxWidth: 760)
            .frame(maxWidth: .infinity)
        }
        .defaultScrollAnchor(.bottom)
        .keyboardGoesAway()
        .overlay { Status(query: recent, isEmpty: messages.isEmpty && waiting.isEmpty, empty: "No messages yet", image: "bubble.left") }
        .safeAreaInset(edge: .bottom, spacing: 0) {
            Composer(place: .conversation(id), projectId: recent.answer?.conversation.projectId, replyingTo: $replyingTo)
        }
        .navigationTitle(recent.answer?.conversation.name ?? "")
        .smallTitle()
        .toolbar {
            ToolbarItem {
                Menu("More", systemImage: "ellipsis.circle") {
                    if let parent = recent.answer?.conversation.parent {
                        Button("Open \(parent.name)", systemImage: "arrow.turn.up.left") { go(.conversation(parent.id)) }
                    }
                    Button("Open as a web page", systemImage: "globe") { go(.web(Place.conversation(id).path)) }
                }
            }
        }
        .connectionNote()
        .alert("That didn’t work", isPresented: .constant(problem != nil)) { Button("OK") { problem = nil } } message: { Text(problem ?? "") }
        .task { await recent.follow() }
        .onChange(of: recent.answer, initial: true) { settle() }
        .onChange(of: phase) { settle() }
    }

    /// The older pages stay as they were read; the newest one keeps changing.
    private var messages: [MessageItem] {
        let recent = recent.answer?.messages ?? []
        let first = recent.map(\.sequence).min() ?? .max
        return (older.filter { $0.sequence < first } + recent).sorted { $0.sequence < $1.sequence }
    }

    private var waiting: [Outbox.Item] {
        let shown = Set(messages.compactMap(\.id))
        return session.outbox.items(in: .conversation(id)).filter { !($0.messageId.map(shown.contains) ?? false) }
    }

    private var cursor: String? { older.isEmpty ? recent.answer?.nextCursor : olderCursor }

    private var activity: String? {
        guard let activity = session.live.activity[id.lowercased()], activity.actorId != session.me?.user?.actorId else { return nil }
        let name = messages.last { $0.authorId == activity.actorId }.map { displayName($0.author) } ?? "Someone"
        return activity.isWorking ? "\(name) is working on an answer…" : "\(name) is typing…"
    }

    /// Once the newest messages are on screen they are read, and ones sent
    /// from here are no longer waiting.
    private func settle() {
        session.outbox.settle(Set(messages.compactMap(\.id)))
        guard phase == .active, let last = messages.last?.sequence, last > readUpTo, recent.answer?.unreadCount ?? 0 > 0 else { return }
        readUpTo = last
        Task { _ = try? await session.client.run(ConversationMarkRead(conversationId: id, upToSequence: last)) }
    }

    private func loadOlder() {
        guard let cursor, !isLoadingOlder else { return }
        isLoadingOlder = true
        attempt {
            defer { isLoadingOlder = false }
            let page = try await session.client.run(ConversationGet(conversationId: id, cursor: cursor, limit: 50))
            older = page.messages + older
            olderCursor = page.nextCursor
        }
    }

    private func react(_ message: MessageItem, _ emoji: String) {
        guard let message = message.id else { return }
        attempt {
            _ = try await session.client.run(MessageReact(messageId: message, emoji: emoji))
            await recent.load()
        }
    }

    private func openThread(_ message: MessageItem) {
        if let thread = message.threads?.first { return go(.conversation(thread.id)) }
        guard let message = message.id else { return }
        attempt { go(.conversation(try await session.client.run(ThreadStart(conversationId: id, fromMessageId: message)).id)) }
    }

    private func attempt(_ work: @escaping @MainActor () async throws -> Void) {
        Task { do { try await work() } catch { problem = words(for: error) } }
    }
}

private struct MessageRow: View {
    let message: MessageItem
    let react: (MessageItem, String) -> Void
    let reply: () -> Void
    let openThread: (MessageItem) -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(alignment: .firstTextBaseline) {
                Text(displayName(message.author)).font(.subheadline.bold())
                if let at = moment(message.at) {
                    Text(at, format: Calendar.current.isDateInToday(at) ? .dateTime.hour().minute() : .dateTime.month().day().hour().minute())
                        .font(.caption).foregroundStyle(.quiet)
                }
                if message.editedAt != nil { Text("Edited").font(.caption).foregroundStyle(.quiet) }
            }
            if message.removed == true {
                Text("Message deleted").italic().foregroundStyle(.quiet)
            } else {
                if let quote = message.replyTo {
                    Text("\(displayName(quote.author ?? "Someone")): \(quote.text.map { Words($0).plain } ?? "Message deleted")")
                        .font(.footnote).foregroundStyle(.quiet).lineLimit(2)
                        .padding(.leading, 8)
                        .overlay(alignment: .leading) { Rectangle().fill(.tertiary).frame(width: 2) }
                }
                WordsView(message.text)
                ForEach(message.attachments ?? [], id: \.fileId) { AttachmentView(file: $0) }
            }
            if !reactions.isEmpty || !threads.isEmpty {
                // Wraps when there are many or the text is large.
                ViewThatFits(in: .horizontal) {
                    HStack { chips }
                    VStack(alignment: .leading) { chips }
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .contentShape(.rect)
        .contextMenu { if message.removed != true { actions } }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("message")
    }

    private var reactions: [ReactionSummary] { message.reactions ?? [] }
    private var threads: [ThreadRef] { message.threads ?? [] }

    @ViewBuilder private var chips: some View {
        ForEach(reactions, id: \.emoji) { reaction in
            Button { react(message, reaction.emoji) } label: { Text("\(reaction.emoji) \(reaction.count)") }
                .tint(reaction.byYou ? .accentColor : .secondary)
                .accessibilityLabel("\(reaction.emoji), \(reaction.count)\(reaction.byYou ? ", including you" : "")")
        }
        .buttonStyle(.bordered).controlSize(.small)
        ForEach(threads) { thread in
            Button { openThread(message) } label: { Label("\(thread.name) · \(thread.status)", systemImage: "text.bubble").lineLimit(1) }
        }
        .buttonStyle(.bordered).controlSize(.small)
    }

    @ViewBuilder private var actions: some View {
        ControlGroup {
            ForEach(["👍", "❤️", "🎉", "👀"], id: \.self) { emoji in Button(emoji) { react(message, emoji) } }
        }
        .controlGroupStyle(.palette)
        Button("Reply", systemImage: "arrowshape.turn.up.left", action: reply)
        Button(threads.isEmpty ? "Start a thread" : "Open the thread", systemImage: "text.bubble") { openThread(message) }
        Button("Copy", systemImage: "doc.on.doc") { copy(message.text) }
    }
}

/// A message on its way, or one that couldn't be sent.
struct OutboxRow: View {
    let item: Outbox.Item
    @Environment(Session.self) private var session

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            WordsView(item.text).opacity(0.6)
            if let problem = item.problem {
                Label(problem, systemImage: "exclamationmark.triangle").font(.footnote).foregroundStyle(.red)
                HStack {
                    Button("Send again") { session.outbox.retry(item) }
                    Button("Delete", role: .destructive) { session.outbox.drop(item) }
                }
                .buttonStyle(.bordered).controlSize(.small)
            } else if item.messageId == nil {
                Label(session.live.state == .connected ? "Sending…" : "Waiting for a connection", systemImage: "clock")
                    .font(.footnote).foregroundStyle(.quiet)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}
