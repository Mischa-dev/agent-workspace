import Core
import SwiftUI

/// The whole app: sign-in, or the workspace.
public struct Root: View {
    @State private var session = Keychain.load().map { Session(account: $0) }
    @Environment(\.scenePhase) private var phase

    public init() {}

    public var body: some View {
        if let session {
            Home()
                .environment(session)
                // In front, the app listens and sends. Behind, iOS pauses it.
                .task(id: phase == .active) { if phase == .active { await session.run() } }
                .onChange(of: session.hasEnded) { _, ended in if ended { leave(session) } }
                // Another account or workspace starts afresh.
                .id(session.account.workspace)
                .environment(\.leave, LeaveAction { leave(session) })
        } else {
            SignInScreen { account in
                try Keychain.save(account)
                session = Session(account: account)
            }
        }
    }

    private func leave(_ session: Session) {
        session.forget()
        Web.forget()
        self.session = nil
    }
}

/// Forgets the signed-in account on this device.
struct LeaveAction: EnvironmentKey {
    static let defaultValue = LeaveAction {}
    let action: @MainActor () -> Void
    init(_ action: @escaping @MainActor () -> Void) { self.action = action }
    @MainActor func callAsFunction() { action() }
}

/// Opens something on top of what is showing.
struct GoAction: EnvironmentKey {
    static let defaultValue = GoAction { _ in }
    let action: @MainActor (Place) -> Void
    init(_ action: @escaping @MainActor (Place) -> Void) { self.action = action }
    @MainActor func callAsFunction(_ place: Place) { action(place) }
}

extension EnvironmentValues {
    var leave: LeaveAction {
        get { self[LeaveAction.self] }
        set { self[LeaveAction.self] = newValue }
    }
    var go: GoAction {
        get { self[GoAction.self] }
        set { self[GoAction.self] = newValue }
    }
}

/// The places in the app. iOS lays them out: a bar along the bottom of an
/// iPhone, a sidebar or a bar along the top on an iPad.
struct Home: View {
    @Environment(Session.self) private var session
    @SceneStorage("tab") private var tab = Tabs.chats

    enum Tabs: String { case chats, tasks, docs, everything, search }

    var body: some View {
        TabView(selection: $tab) {
            Tab("Chats", systemImage: "bubble.left.and.bubble.right", value: Tabs.chats) { ChatsScreen(session: session) }
            Tab("Tasks", systemImage: "checklist", value: Tabs.tasks) { TasksScreen() }
            Tab("Docs", systemImage: "doc.text", value: Tabs.docs) { DocsScreen(session: session) }
            Tab("Everything", systemImage: "square.grid.2x2", value: Tabs.everything) { EverythingScreen() }
            Tab("Search", systemImage: "magnifyingglass", value: Tabs.search, role: .search) { SearchScreen() }
        }
        .tabViewStyle(.sidebarAdaptable)
    }
}

/// A list beside what is open from it, or before it on an iPhone. Every tab
/// is one of these, so moving around works the same everywhere.
struct Split<Sidebar: View>: View {
    let hint: String
    @ViewBuilder var sidebar: (Binding<Place?>) -> Sidebar
    @State private var chosen: Place?
    @State private var opened: [Place] = []
    @Environment(Session.self) private var session

    var body: some View {
        NavigationSplitView {
            sidebar($chosen)
        } detail: {
            NavigationStack(path: $opened) {
                Group {
                    if let chosen {
                        PlaceScreen(place: chosen).id(chosen)
                    } else {
                        ContentUnavailableView(hint, systemImage: "sidebar.left")
                    }
                }
                .navigationDestination(for: Place.self) { PlaceScreen(place: $0) }
            }
        }
        .onChange(of: chosen) { opened = [] }
        .environment(\.go, GoAction { place in if chosen == nil { chosen = place } else { opened.append(place) } })
        // A link in a message or a description: in the app when it is ours.
        .environment(
            \.openURL,
            OpenURLAction { url in
                guard let place = Place(url.absoluteString, on: session.account.server) else { return .systemAction }
                if chosen == nil { chosen = place } else { opened.append(place) }
                return .handled
            })
    }
}

/// What a place shows: a screen of the app's own, or the web app's page.
struct PlaceScreen: View {
    let place: Place
    @Environment(Session.self) private var session

    var body: some View {
        switch place {
        case .conversation(let id): ConversationScreen(id: id, session: session)
        case .task(let id): TaskScreen(id: id, session: session)
        case .web(let path): WebScreen(path: path)
        }
    }
}

/// Who is signed in, and the ways out.
struct AccountMenu: View {
    @Environment(Session.self) private var session
    @Environment(\.leave) private var leave
    @State private var isLeaving = false

    var body: some View {
        Menu {
            if let me = session.me {
                Section(me.user?.displayName ?? "") {
                    if me.organizations.count > 1 {
                        Picker("Workspace", selection: workspace) {
                            ForEach(me.organizations) { Text($0.name).tag($0.id) }
                        }
                    }
                }
            }
            Button("Sign out", systemImage: "rectangle.portrait.and.arrow.right", role: .destructive) { isLeaving = true }
        } label: {
            Label("Account", systemImage: "person.crop.circle")
        }
        .accessibilityIdentifier("account")
        .confirmationDialog("Sign out of this app?", isPresented: $isLeaving, titleVisibility: .visible) {
            Button("Sign out", role: .destructive) {
                Task {
                    await session.signOut()
                    leave()
                }
            }
        } message: {
            Text("Messages that haven’t been sent yet are deleted from this device.")
        }
    }

    private var workspace: Binding<String> {
        Binding(get: { session.account.workspace }, set: { session.show(workspace: $0) })
    }
}
