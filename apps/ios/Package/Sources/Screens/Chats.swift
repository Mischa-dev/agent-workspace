import Core
import SwiftUI

struct ChatsScreen: View {
    @State private var chats: Query<ConversationList>
    @State private var onlyUnread = false

    init(session: Session) {
        chats = Query(ConversationList(limit: 200), in: session, pause: .seconds(2))
    }

    var body: some View {
        Split(hint: "Choose a chat") { chosen in
            List(selection: chosen) {
                ForEach(sections, id: \.title) { section in
                    Section {
                        ForEach(section.chats) { chat in
                            NavigationLink(value: Place.conversation(chat.id)) { ChatRow(chat: chat) }
                        }
                    } header: { Heading(section.title) }
                }
            }
            .overlay { Status(query: chats, isEmpty: sections.isEmpty, empty: onlyUnread ? "All caught up" : "No chats yet", image: "bubble.left") }
            .navigationTitle("Chats")
            .toolbar {
                ToolbarItem { AccountMenu() }
                ToolbarItem {
                    Toggle("Only unread", systemImage: "line.3.horizontal.decrease", isOn: $onlyUnread)
                        .accessibilityIdentifier("only-unread")
                }
            }
            .refreshable { await chats.load() }
            .connectionNote()
        }
        .task { await chats.follow() }
    }

    private struct Group { var title: String; var chats: [ConversationSummary] }

    /// Direct messages, then each project's channels and threads.
    private var sections: [Group] {
        let shown = (chats.answer?.conversations ?? []).filter { !onlyUnread || $0.unreadCount > 0 }
        let direct = shown.filter { $0.kind == "dm" || $0.kind == "group" }
        let rest = Dictionary(grouping: shown.filter { $0.kind != "dm" && $0.kind != "group" }, by: \.projectId)
        var sections = direct.isEmpty ? [] : [Group(title: "Direct messages", chats: direct)]
        sections += rest.values
            .map { Group(title: $0[0].projectName, chats: $0) }
            .sorted { $0.title.localizedStandardCompare($1.title) == .orderedAscending }
        return sections
    }
}

private struct ChatRow: View {
    let chat: ConversationSummary

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 10) {
            Image(systemName: image).foregroundStyle(.quiet).frame(width: 20).accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) {
                HStack {
                    Text(chat.name).foregroundStyle(Color.primary).fontWeight(isUnread ? .semibold : .regular).lineLimit(1)
                    Spacer(minLength: 4)
                    if let at = chat.lastMessage.flatMap({ moment($0.at) }) {
                        Text(at, format: Calendar.current.isDateInToday(at) ? .dateTime.hour().minute() : .dateTime.month().day())
                            .font(.caption).foregroundStyle(.quiet)
                    }
                }
                if let last = chat.lastMessage {
                    Text(last.removed == true ? "Message deleted" : "\(displayName(last.author)): \(Words(last.text).plain)")
                        .font(.subheadline).foregroundStyle(.quiet).lineLimit(2)
                }
            }
            if isUnread {
                Text(chat.unreadCount, format: .number)
                    .font(.caption.bold()).monospacedDigit()
                    .padding(.horizontal, 7).padding(.vertical, 2)
                    .background(.tint, in: .capsule).foregroundStyle(.white)
                    .accessibilityLabel("\(chat.unreadCount) unread")
            }
        }
        .accessibilityElement(children: .combine)
    }

    private var isUnread: Bool { chat.unreadCount > 0 && chat.muted != true }

    private var image: String {
        switch chat.kind {
        case "dm": "person"
        case "group": "person.2"
        case "thread": "text.bubble"
        default: "number"
        }
    }
}
