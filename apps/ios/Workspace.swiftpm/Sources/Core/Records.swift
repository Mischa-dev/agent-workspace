// Local display records from a single, already authorized sample read. A server
// would supply the visible rows, workflow choices and effective capabilities.
struct Viewer: Equatable {
    let server: String
    let account: String
    let session: String
}

struct Space: Identifiable, Equatable {
    let id: String
    let workspaceId: String
    let name: String
}

struct Conversation: Identifiable, Equatable {
    enum Place: Equatable {
        case channel(spaceId: String, restricted: Bool = false)
        case direct
        case thread(rootId: String, fromMessageId: String)
    }

    let id: String
    let name: String
    let place: Place
    var canPost = true
}

struct Message: Identifiable, Equatable {
    let id: String
    let conversationId: String
    let sequence: Int
    let authorId: String
    let author: String
    let time: String
    let text: String
    var replyToMessageId: String?
}

struct AgentReply: Identifiable, Equatable {
    enum Status: String {
        case pending, claimed, replied, passed, released, expired, cancelled
        case notStarted = "not_started"
    }

    let id: String // reply request, not the message or the agent
    let messageId: String
    let agentId: String
    let name: String
    var generation: Int
    var status: Status
    var progress: String?

    var label: String {
        switch status {
        case .pending: return "Waiting"
        case .claimed: return progress?.isEmpty == false ? "Working" : "Claimed"
        case .replied: return "Answered"
        case .passed: return "Passed"
        case .released: return "Released"
        case .expired: return "Expired"
        case .cancelled: return "Cancelled"
        case .notStarted: return "Failed to start"
        }
    }
}

struct WorkItem: Identifiable, Equatable {
    let id: String
    let spaceId: String
    let key: String
    let title: String
    let detail: String
    var status: String
    var version: Int
    let choices: [String]
    var threadId: String?
    var canUpdate = true
}

struct Snapshot: Equatable {
    var spaces: [Space] = []
    var conversations: [Conversation] = []
    var messages: [Message] = []
    var replies: [AgentReply] = []
    var tasks: [WorkItem] = []

    func room(_ id: String) -> Conversation? { conversations.first { $0.id == id } }

    func timeline(_ id: String) -> [Message] {
        messages.filter { $0.conversationId == id }.sorted { $0.sequence < $1.sequence }
    }

    func message(_ id: String?, in room: String) -> Message? {
        messages.first { $0.id == id && $0.conversationId == room }
    }

    func thread(for message: Message) -> Conversation? {
        conversations.first {
            $0.place == .thread(rootId: message.conversationId, fromMessageId: message.id)
        }
    }

    func task(_ id: String) -> WorkItem? { tasks.first { $0.id == id } }

    // Ticket losses evict data. A ticket alone can never add a row or grant a write.
    func visible(to hears: Hears) -> Snapshot {
        var result = self
        result.spaces.removeAll { !hears.workspaces.contains($0.workspaceId) || !hears.spaces.contains($0.id) }
        let spaces = Set(result.spaces.map(\.id))
        let roots = conversations.filter { room in
            switch room.place {
            case .direct: return hears.conversations.contains(room.id)
            case .channel(let spaceId, let restricted):
                return spaces.contains(spaceId) && (!restricted || hears.conversations.contains(room.id))
            case .thread: return false
            }
        }
        let rootIDs = Set(roots.map(\.id))
        result.conversations = conversations.filter {
            if case .thread(let rootId, _) = $0.place { return rootIDs.contains(rootId) }
            return rootIDs.contains($0.id)
        }
        let roomIDs = Set(result.conversations.map(\.id))
        result.messages.removeAll { !roomIDs.contains($0.conversationId) }
        let messageIDs = Set(result.messages.map(\.id))
        result.replies.removeAll { !messageIDs.contains($0.messageId) }
        result.tasks.removeAll { !spaces.contains($0.spaceId) }
        for index in result.tasks.indices {
            if let thread = result.tasks[index].threadId, !roomIDs.contains(thread) {
                result.tasks[index].threadId = nil
            }
        }
        return result
    }
}
