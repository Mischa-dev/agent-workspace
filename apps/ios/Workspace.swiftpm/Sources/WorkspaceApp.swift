import SwiftUI

@main
struct WorkspaceApp: App {
    var body: some Scene {
        WindowGroup { WorkspaceView() }
    }
}

struct WorkspaceView: View {
    @Environment(\.horizontalSizeClass) private var sizeClass
    @State private var demo = OfflineDemo()
    @State private var navigation = Navigation()

    var body: some View {
        Group {
            if sizeClass == .regular {
                NavigationSplitView {
                    List(selection: $navigation.selection) {
                        ConversationRows(client: demo.client)
                        TaskRows(cache: demo.client.cache)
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
                            .navigationDestination(for: Destination.self, destination: destination)
                            .toolbar { DemoMenu(demo: $demo, navigation: $navigation) }
                    }
                    .tabItem { Label("Chats", systemImage: "bubble.left.and.bubble.right") }
                    .tag(Navigation.Tab.chats)

                    NavigationStack(path: $navigation.tasks) {
                        List { TaskRows(cache: demo.client.cache) }
                            .navigationTitle("Tasks")
                            .navigationDestination(for: Destination.self, destination: destination)
                            .toolbar { DemoMenu(demo: $demo, navigation: $navigation) }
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
        .toolbar { DemoMenu(demo: $demo, navigation: $navigation) }
    }
}

private struct DemoMenu: View {
    @Binding var demo: OfflineDemo
    @Binding var navigation: Navigation
    @State private var confirmingReset = false

    var body: some View {
        Menu {
            Section("Offline sample") {
                Button("Next agent update", systemImage: "forward.end") {
                    demo.advance(now: Date())
                }
                .disabled(!demo.canAdvance)

                if demo.client.connection == .paused {
                    Button("Reconnect", systemImage: "arrow.triangle.2.circlepath") {
                        demo.reconnect(now: Date())
                    }
                } else {
                    Button("Pause updates", systemImage: "pause") { demo.client.pause() }
                    Toggle("Lose next send confirmation", isOn: $demo.dropNextConfirmation)
                }
            }
            Button("Reset sample", systemImage: "arrow.counterclockwise", role: .destructive) {
                confirmingReset = true
            }
        } label: {
            Text("Demo")
        }
        .accessibilityLabel("Offline demo controls")
        .confirmationDialog("Clear your drafts and restore the sample?", isPresented: $confirmingReset,
                            titleVisibility: .visible) {
            Button("Cancel", role: .cancel) {}
            Button("Reset sample", role: .destructive) {
                demo = OfflineDemo()
                navigation = Navigation()
            }
        }
    }
}
