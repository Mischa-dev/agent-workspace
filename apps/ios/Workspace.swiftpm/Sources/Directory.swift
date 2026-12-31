import SwiftUI

struct ConversationRows: View {
  let client: Workspace
  @Environment(\.dynamicTypeSize) private var typeSize

  private var activeThreads: [Conversation] {
    client.cache.conversations.filter { room in
      if case .thread = room.place { return client.localStatus(in: room.id) != nil }
      return false
    }
  }

  var body: some View {
    if !activeThreads.isEmpty {
      Section(typeSize.isAccessibilitySize ? "Pending" : "Unfinished replies") {
        ForEach(activeThreads) { room in
          row(room, symbol: "bubble.left.and.bubble.right")
        }
      }
    }
    ForEach(client.cache.spaces) { space in
      Section(space.name) {
        ForEach(client.cache.conversations) { room in
          if case .channel(let id, _) = room.place, id == space.id {
            row(room, symbol: "number")
          }
        }
      }
    }
    Section(typeSize.isAccessibilitySize ? "DMs" : "Direct messages") {
      ForEach(client.cache.conversations) { room in
        if room.place == .direct { row(room, symbol: "person") }
      }
    }
  }

  private func row(_ room: Conversation, symbol: String) -> some View {
    NavigationLink(value: Destination.room(room.id)) {
      HStack(alignment: .top, spacing: 10) {
        RowIcon(symbol: symbol)
        VStack(alignment: .leading, spacing: 3) {
          Text(room.name).font(.headline)
          if let status = client.localStatus(in: room.id) {
            Text(status).font(.subheadline.weight(.medium)).foregroundStyle(.indigo)
          } else if let last = client.cache.timeline(room.id).last {
            Text(last.text).font(.subheadline).foregroundStyle(.quietText).lineLimit(1)
          }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
      }
      .padding(.vertical, 4)
    }
    .accessibilityIdentifier("chat-\(room.id)")
  }
}

private struct RowIcon: View {
  let symbol: String
  @Environment(\.dynamicTypeSize) private var typeSize

  var body: some View {
    if !typeSize.isAccessibilitySize {
      Image(systemName: symbol).foregroundStyle(.secondary).frame(width: 20, height: 24)
        .accessibilityHidden(true)
    }
  }
}

struct TaskRows: View {
  let cache: Snapshot

  var body: some View {
    ForEach(cache.tasks) { task in
      NavigationLink(value: Destination.task(task.id)) {
        HStack(alignment: .top, spacing: 10) {
          RowIcon(symbol: "checkmark.circle")
          VStack(alignment: .leading, spacing: 3) {
            Text(task.title).font(.headline)
            Text("\(task.key) · \(task.status)")
              .font(.subheadline).foregroundStyle(.quietText)
          }
          .frame(maxWidth: .infinity, alignment: .leading)
        }
        .padding(.vertical, 4)
      }
      .accessibilityIdentifier("task-\(task.id)")
    }
  }
}
