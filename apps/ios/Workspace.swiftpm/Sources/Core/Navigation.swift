enum Destination: Hashable {
    case room(String)
    case task(String)
}

// The split view projects the first destination into sidebar selection.
// On a narrow window the same history becomes a tab's entire stack.
struct Navigation: Equatable {
    enum Tab: Hashable { case chats, tasks }
    var tab: Tab = .chats
    var chats: [Destination] = [.room(Sample.firstRoom)]
    var tasks: [Destination] = []

    private var active: [Destination] {
        get { tab == .chats ? chats : tasks }
        set {
            if tab == .chats { chats = newValue } else { tasks = newValue }
        }
    }

    var selection: Destination? {
        get { active.first }
        set {
            guard let route = newValue else {
                active = []
                return
            }
            switch route {
            case .room: tab = .chats
            case .task: tab = .tasks
            }
            active = [route]
        }
    }

    var detail: [Destination] {
        get { Array(active.dropFirst()) }
        set { active = Array(active.prefix(1)) + newValue }
    }

    mutating func open(_ destination: Destination) {
        if let index = active.firstIndex(of: destination) {
            active = Array(active[...index])
        } else {
            active.append(destination)
        }
    }
}
