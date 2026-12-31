import SwiftUI

struct ConversationRows: View {
    let client: Workspace

    var body: some View {
        ForEach(client.cache.spaces) { space in
            Section(space.name) {
                ForEach(client.cache.conversations) { room in
                    if case .channel(let id, _) = room.place, id == space.id {
                        row(room, symbol: "number")
                    }
                }
            }
        }
        Section("Direct messages") {
            ForEach(client.cache.conversations) { room in
                if room.place == .direct { row(room, symbol: "person") }
            }
        }
    }

    private func row(_ room: Conversation, symbol: String) -> some View {
        NavigationLink(value: Destination.room(room.id)) {
            HStack(alignment: .top, spacing: 10) {
                Image(systemName: symbol).foregroundStyle(.secondary).frame(width: 20, height: 24).accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 3) {
                    Text(room.name).font(.headline)
                    if !client.draft(in: room.id).body.isEmpty {
                        Text("Draft").font(.subheadline).foregroundStyle(.secondary)
                    } else if client.pending.contains(where: { $0.write.input.conversationId == room.id }) {
                        Text("Waiting to send").font(.subheadline).foregroundStyle(.secondary)
                    } else if let last = client.cache.timeline(room.id).last {
                        Text(last.text).font(.subheadline).foregroundStyle(.secondary).lineLimit(1)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            .padding(.vertical, 4)
        }
        .accessibilityIdentifier("chat-\(room.id)")
    }
}

struct TaskRows: View {
    let cache: Snapshot

    var body: some View {
        Section("Tasks") {
            ForEach(cache.tasks) { task in
                NavigationLink(value: Destination.task(task.id)) {
                    HStack(alignment: .top, spacing: 10) {
                        Image(systemName: "checkmark.circle").foregroundStyle(.secondary).frame(width: 20, height: 24).accessibilityHidden(true)
                        VStack(alignment: .leading, spacing: 3) {
                            Text(task.title).font(.headline)
                            Text("\(task.key) · \(task.status)")
                                .font(.subheadline).foregroundStyle(.secondary)
                        }
                        .frame(maxWidth: .infinity, alignment: .leading)
                    }
                    .padding(.vertical, 4)
                }
                .accessibilityIdentifier("task-\(task.id)")
            }
        }
    }
}
