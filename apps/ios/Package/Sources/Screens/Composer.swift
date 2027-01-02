import Core
import SwiftUI

/// Where a message or a comment is written. What is typed is kept until it is
/// sent, and sending never waits for the connection.
struct Composer: View {
    let place: Outbox.Place
    let projectId: String?
    @Binding var replyingTo: MessageItem?
    @State private var text = ""
    @State private var mentions: [PersonFound] = []
    @State private var suggestions: [PersonFound] = []
    @FocusState private var isTyping: Bool
    @Environment(Session.self) private var session

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            if !suggestions.isEmpty {
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack {
                        ForEach(suggestions) { person in
                            Button { pick(person) } label: {
                                Label(person.name, systemImage: person.kind == "agent" ? "sparkles" : "person")
                            }
                            .buttonStyle(.bordered).controlSize(.small)
                        }
                    }
                }
            }
            if let replyingTo {
                HStack {
                    Text("Replying to \(displayName(replyingTo.author))").font(.footnote).foregroundStyle(.quiet)
                    Spacer()
                    Button("Cancel reply", systemImage: "xmark.circle.fill") { self.replyingTo = nil }.labelStyle(.iconOnly)
                }
            }
            HStack(alignment: .bottom) {
                TextField(isTask ? "Comment" : "Message", text: $text, axis: .vertical)
                    .lineLimit(1...8)
                    .focused($isTyping)
                    // On a keyboard, Return sends and Shift-Return starts a new line.
                    .onKeyPress(keys: [.return], phases: .down) { press in
                        guard press.modifiers.isEmpty else { return .ignored }
                        send()
                        return .handled
                    }
                    .padding(.horizontal, 12).padding(.vertical, 8)
                    .background(.quaternary.opacity(0.5), in: .rect(cornerRadius: 18))
                    .accessibilityIdentifier("composer")
                Button("Send", systemImage: "arrow.up.circle.fill", action: send)
                    .labelStyle(.iconOnly)
                    .font(.title)
                    .keyboardShortcut(.return, modifiers: .command)
                    .disabled(trimmed.isEmpty)
                    .accessibilityIdentifier("send")
            }
        }
        .padding(.horizontal).padding(.vertical, 8)
        .frame(maxWidth: 760)
        .frame(maxWidth: .infinity)
        .background(.bar)
        .onAppear { text = Drafts.read(key) }
        .onChange(of: text) { Drafts.write(key, text) }
        .onChange(of: replyingTo?.id) { if replyingTo != nil { isTyping = true } }
        .task(id: handle) { await suggest() }
    }

    private var isTask: Bool { if case .task = place { true } else { false } }
    private var key: String {
        switch place {
        case .conversation(let id), .task(let id): id
        }
    }
    private var trimmed: String { text.trimmingCharacters(in: .whitespacesAndNewlines) }

    private func send() {
        guard !trimmed.isEmpty else { return }
        session.outbox.send(trimmed, mentions: mentions, replyTo: replyingTo?.id, to: place)
        text = ""
        mentions = []
        replyingTo = nil
    }

    /// The handle being typed at the end, after its `@`.
    private var handle: String? { text.firstMatch(of: /(?:^|\s)@([\w-]*)$/).map { String($0.1) } }

    private func suggest() async {
        guard let handle else { return suggestions = [] }
        try? await Task.sleep(for: .milliseconds(150))
        if Task.isCancelled { return }
        let found = try? await session.client.run(PeopleSearch(query: handle, projectId: projectId, limit: 8))
        if !Task.isCancelled { suggestions = found?.people ?? [] }
    }

    private func pick(_ person: PersonFound) {
        guard let handle else { return }
        text = text.dropLast(handle.count) + person.handle + " "
        mentions.append(person)
    }
}
