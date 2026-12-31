import SwiftUI

struct TaskView: View {
  let task: WorkItem
  @Binding var demo: OfflineDemo
  @Binding var navigation: Navigation
  @State private var error: String?
  @Environment(\.dynamicTypeSize) private var typeSize

  var body: some View {
    List {
      Section {
        VStack(alignment: .leading, spacing: 10) {
          if typeSize.wrapsDetailTitle {
            Text(task.key).font(.headline)
          }
          Text(task.title).font(.title2.bold()).accessibilityAddTraits(.isHeader)
          Text(task.detail)
          if let space = demo.client.cache.spaces.first(where: { $0.id == task.spaceId }) {
            Label(space.name, systemImage: "folder").font(.subheadline).foregroundStyle(.quietText)
          }
        }
        .padding(.vertical, 12)
        .padding(.horizontal, 16)
        .frame(maxWidth: .infinity, alignment: .leading)
        .listRowInsets(EdgeInsets())
      }
      Section {
        ForEach(task.canUpdate ? task.choices : [task.status], id: \.self) { status in
          if status == task.status {
            Group {
              if typeSize.isAccessibilitySize {
                VStack(alignment: .leading, spacing: 2) {
                  Text(status).fontWeight(.semibold)
                  Text("Current").font(.caption).foregroundStyle(.quietText)
                }
              } else {
                HStack {
                  Text(status).fontWeight(.semibold)
                  Spacer()
                  Image(systemName: "checkmark").fontWeight(.semibold)
                    .foregroundStyle(.indigo).accessibilityHidden(true)
                }
              }
            }
            .frame(minHeight: 44)
            .accessibilityElement(children: .combine)
            .accessibilityLabel("Current status, \(status)")
            .accessibilityAddTraits(.isSelected)
          } else {
            Button {
              move(to: status)
            } label: {
              Text(status)
                .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
                .contentShape(Rectangle())
            }
            .disabled(demo.client.connection != .current)
          }
        }
      } header: {
        Text("Status")
      } footer: {
        if !task.canUpdate {
          Text("This task is read-only.")
        } else if demo.client.connection == .paused {
          Text("Reconnect before changing the status.")
        } else if let error {
          Text(error)
        }
      }
      if let id = task.threadId, let thread = demo.client.cache.room(id) {
        Section("Discussion") {
          Button {
            navigation.open(.room(id))
          } label: {
            Label(thread.name, systemImage: "bubble.left.and.bubble.right")
              .frame(minHeight: 44)
          }
        }
      }
    }
    .inlineTitle(task.key, at: typeSize)
    .safeAreaInset(edge: .bottom, spacing: 0) { ConnectionBar(demo: $demo) }
  }

  private func move(to status: String) {
    let input = TaskUpdate(taskId: task.id, status: status, expectedVersion: task.version)
    switch demo.move(Write(id: UUID().uuidString, input: input)) {
    case .changed: error = nil
    case .conflict: error = "The task changed. Check the new status and choose again."
    case .unavailable: error = "This change isn’t available. Check your access and try again."
    }
  }
}

struct ConnectionBar: View {
  @Binding var demo: OfflineDemo
  @Environment(\.dynamicTypeSize) private var typeSize

  var body: some View {
    if demo.client.connection == .paused {
      HStack {
        if !typeSize.isAccessibilitySize {
          Label("Updates paused", systemImage: "pause.circle")
            .font(.subheadline.weight(.medium))
          Spacer()
        }
        Button {
          demo.reconnect(now: Date())
        } label: {
          Text("Reconnect").font(.subheadline.bold())
            .fixedSize(horizontal: true, vertical: false)
            .frame(minHeight: 44)
            .contentShape(Rectangle())
        }
        .keyboardShortcut("r", modifiers: [.command, .shift])
        .accessibilityHint("Updates are paused. Check for new messages and send queued messages.")
      }
      .frame(maxWidth: .infinity)
      .padding(.horizontal)
      .background(Color.orange.opacity(0.12))
    }
  }
}
