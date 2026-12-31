import SwiftUI

@main
struct WorkspaceApp: App {
  var body: some Scene {
    WindowGroup { WorkspaceView() }
  }
}

// A single-line navigation bar can clip a thread name even before the
// accessibility range. Give the full heading to the scrollable detail.
extension DynamicTypeSize {
  var wrapsDetailTitle: Bool { self >= .xxLarge }
}

// The system secondary grey falls just short of 4.5:1 at small sizes.
extension ShapeStyle where Self == Color {
  static var quietText: Color { .primary.opacity(0.72) }
}

extension View {
  @ViewBuilder func inlineTitle(_ title: String, at size: DynamicTypeSize) -> some View {
    if size.wrapsDetailTitle {
      self
    } else {
      navigationTitle(title)
    }
  }
}

struct WorkspaceView: View {
  @State private var guide = SampleWindow(.guide)
  @State private var press = SampleWindow(.press)
  @State private var account = SampleAccount.guide

  var body: some View {
    // Bind each view tree to a specific session. A late field or navigation
    // callback from the previous tree still belongs to that session.
    let window = account == .guide ? $guide : $press
    WorkspaceShell(demo: window.demo, navigation: window.navigation) {
      account = account.other
    }
    .id(account)
  }
}

private struct WorkspaceShell: View {
  @Environment(\.horizontalSizeClass) private var sizeClass
  @Binding var demo: OfflineDemo
  @Binding var navigation: Navigation
  let switchAccount: () -> Void

  var body: some View {
    GeometryReader { window in
      // Some regular windows leave less than a phone's width for the chat.
      // Allow the sidebar up to 390 points and keep a 320-point detail.
      if sizeClass == .regular && window.size.width >= 720 {
        NavigationSplitView {
          List(selection: $navigation.selection) {
            ConversationRows(client: demo.client)
            Section("Tasks") { TaskRows(cache: demo.client.cache) }
          }
          .listStyle(.sidebar)
          .navigationTitle("Workspace")
          .navigationSplitViewColumnWidth(min: 250, ideal: 310, max: 390)
        } detail: {
          NavigationStack(path: $navigation.detail) {
            Group {
              if let route = navigation.selection {
                destination(route)
              } else {
                ContentUnavailableView("Choose a chat or task", systemImage: "sidebar.left")
                  .toolbar { controls() }
              }
            }
            .navigationDestination(for: Destination.self, destination: destination)
          }
        }
        .navigationSplitViewStyle(.balanced)
      } else {
        TabView(selection: $navigation.tab) {
          NavigationStack(path: $navigation.chats) {
            List { ConversationRows(client: demo.client) }
              .navigationTitle("Chats")
              .safeAreaInset(edge: .bottom, spacing: 0) { ConnectionBar(demo: $demo) }
              .navigationDestination(for: Destination.self, destination: destination)
              .toolbar { controls() }
          }
          .tabItem { Label("Chats", systemImage: "bubble.left.and.bubble.right") }
          .tag(Navigation.Tab.chats)

          NavigationStack(path: $navigation.tasks) {
            List { TaskRows(cache: demo.client.cache) }
              .navigationTitle("Tasks")
              .safeAreaInset(edge: .bottom, spacing: 0) { ConnectionBar(demo: $demo) }
              .navigationDestination(for: Destination.self, destination: destination)
              .toolbar { controls() }
          }
          .tabItem { Label("Tasks", systemImage: "checkmark.circle") }
          .tag(Navigation.Tab.tasks)
        }
      }
    }
    .tint(.indigo)
  }

  private func destination(_ route: Destination) -> some View {
    Group {
      switch route {
      case .room(let id):
        if let room = demo.client.cache.room(id) {
          ChatView(room: room, demo: $demo, navigation: $navigation)
        } else {
          ContentUnavailableView("Chat unavailable", systemImage: "lock")
        }
      case .task(let id):
        if let task = demo.client.cache.task(id) {
          TaskView(task: task, demo: $demo, navigation: $navigation)
        } else {
          ContentUnavailableView("Task unavailable", systemImage: "lock")
        }
      }
    }
    .id(route)
    .navigationBarTitleDisplayMode(.inline)
    .toolbar { controls(route) }
  }

  private func controls(_ route: Destination? = nil) -> some View {
    DemoMenu(demo: $demo, navigation: $navigation, route: route, switchAccount: switchAccount)
  }
}

private struct DemoMenu: View {
  @Binding var demo: OfflineDemo
  @Binding var navigation: Navigation
  var route: Destination?
  let switchAccount: () -> Void
  @State private var confirmingReset = false
  @Environment(\.dynamicTypeSize) private var typeSize
  @Environment(\.horizontalSizeClass) private var sizeClass

  var body: some View {
    Menu {
      Section("Offline sample · \(demo.account.rawValue)") {
        if demo.account == .guide {
          Button("Next agent update", systemImage: "forward.end") {
            demo.advance(now: Date())
          }
          .disabled(!demo.canAdvance)
        }

        if demo.client.connection == .paused {
          Button("Reconnect", systemImage: "arrow.triangle.2.circlepath") {
            demo.reconnect(now: Date())
          }
          if demo.client.pending.contains(where: { $0.state == .unconfirmed }) {
            Button("Reconnect after 24 hours", systemImage: "clock") {
              demo.reconnectAfterExpiry()
            }
          }
        } else {
          Button("Pause updates", systemImage: "pause") { demo.client.pause() }
          Toggle("Lose next send confirmation", isOn: $demo.dropNextConfirmation)
        }
        if case .room(let id) = route, demo.account.snapshot.room(id)?.canPost == true,
          let room = demo.client.cache.room(id)
        {
          if room.canPost {
            Button(
              demo.client.connection == .paused ? "Reconnect read-only" : "Make read-only",
              systemImage: "lock"
            ) {
              demo.changePosting(in: id, to: false, now: Date())
            }
          } else {
            Button("Restore posting", systemImage: "lock.open") {
              demo.changePosting(in: id, to: true, now: Date())
            }
          }
        }
      }
      Button(
        "Switch to \(demo.account.other.rawValue)", systemImage: "person", action: switchAccount)
      Button("Reset sample", systemImage: "arrow.counterclockwise", role: .destructive) {
        confirmingReset = true
      }
    } label: {
      if typeSize.isAccessibilitySize {
        Image(systemName: "ellipsis.circle")
      } else if sizeClass == .regular {
        Text("Demo · \(demo.account.rawValue)")
      } else {
        Text("Demo")
      }
    }
    .accessibilityLabel("Offline demo controls")
    .accessibilityValue(demo.account.rawValue)
    .confirmationDialog(
      "Clear \(demo.account.rawValue)’s drafts and restore this sample?",
      isPresented: $confirmingReset,
      titleVisibility: .visible
    ) {
      Button("Cancel", role: .cancel) {}
      Button("Reset sample", role: .destructive) {
        let original = SampleWindow(demo.account)
        demo = original.demo
        navigation = original.navigation
      }
    }
  }
}
