// Written by tools/generate_api.py from docs/api/v2.openapi.json. Don't edit:
// change tools/api.json and run it again.

public struct ConversationGet: Operation {
    public static let name = "conversation_get"
    public static let writes = false
    public var conversationId: String
    public var cursor: String?
    public var limit: Int?
    public init(conversationId: String, cursor: String? = nil, limit: Int? = nil) {
        self.conversationId = conversationId
        self.cursor = cursor
        self.limit = limit
    }
    public struct Answer: Codable, Hashable, Sendable {
        public var conversation: ConversationDetail
        public var messages: [MessageItem]
        public var nextCursor: String?
        public var unreadCount: Int
    }
}

public struct ConversationList: Operation {
    public static let name = "conversation_list"
    public static let writes = false
    public var kind: String?
    public var limit: Int?
    public var projectId: String?
    public var unreadOnly: Bool?
    public init(kind: String? = nil, limit: Int? = nil, projectId: String? = nil, unreadOnly: Bool? = nil) {
        self.kind = kind
        self.limit = limit
        self.projectId = projectId
        self.unreadOnly = unreadOnly
    }
    public struct Answer: Codable, Hashable, Sendable {
        public var conversations: [ConversationSummary]
    }
}

public struct ConversationMarkRead: Operation {
    public static let name = "conversation_mark_read"
    public static let writes = true
    public var conversationId: String
    public var upToSequence: Int?
    public init(conversationId: String, upToSequence: Int? = nil) {
        self.conversationId = conversationId
        self.upToSequence = upToSequence
    }
    public struct Answer: Codable, Hashable, Sendable {
        public var unreadCount: Int
    }
}

public struct DocList: Operation {
    public static let name = "doc_list"
    public static let writes = false
    public var spaceId: String
    public var folderId: String?
    public init(spaceId: String, folderId: String? = nil) {
        self.spaceId = spaceId
        self.folderId = folderId
    }
    public struct Answer: Codable, Hashable, Sendable {
        public var entries: [DocEntry]
    }
}

public struct MessageReact: Operation {
    public static let name = "message_react"
    public static let writes = true
    public var messageId: String
    public var emoji: String
    public var reacted: Bool?
    public init(messageId: String, emoji: String, reacted: Bool? = nil) {
        self.messageId = messageId
        self.emoji = emoji
        self.reacted = reacted
    }
    public struct Answer: Codable, Hashable, Sendable {
        public var changed: Bool
    }
}

public struct MessageSend: Operation {
    public static let name = "message_send"
    public static let writes = true
    public var conversationId: String
    public var content: MessageContent?
    public var replyToMessageId: String?
    public init(conversationId: String, content: MessageContent? = nil, replyToMessageId: String? = nil) {
        self.conversationId = conversationId
        self.content = content
        self.replyToMessageId = replyToMessageId
    }
    public struct Answer: Codable, Hashable, Sendable {
        public var messageId: String
    }
}

public struct PeopleSearch: Operation {
    public static let name = "people_search"
    public static let writes = false
    public var query: String?
    public var projectId: String?
    public var limit: Int?
    public init(query: String? = nil, projectId: String? = nil, limit: Int? = nil) {
        self.query = query
        self.projectId = projectId
        self.limit = limit
    }
    public struct Answer: Codable, Hashable, Sendable {
        public var people: [PersonFound]
    }
}

public struct QuickSearch: Operation {
    public static let name = "quick_search"
    public static let writes = false
    public var q: String
    public var limit: Int?
    public init(q: String, limit: Int? = nil) {
        self.q = q
        self.limit = limit
    }
    public struct Answer: Codable, Hashable, Sendable {
        public var hits: [QuickHit]
    }
}

public struct SpaceList: Operation {
    public static let name = "space_list"
    public static let writes = false
    public init() {
    }
    public struct Answer: Codable, Hashable, Sendable {
        public var spaces: [SpaceView]
    }
}

public struct TaskCommentCreate: Operation {
    public static let name = "task_comment_create"
    public static let writes = true
    public var taskId: String
    public var content: MessageContent?
    public init(taskId: String, content: MessageContent? = nil) {
        self.taskId = taskId
        self.content = content
    }
    public struct Answer: Codable, Hashable, Sendable {
        public var resultId: String
    }
}

public struct TaskCreate: Operation {
    public static let name = "task_create"
    public static let writes = true
    public var projectId: String?
    public var title: String
    public var description: String?
    public var assignee: String?
    public var priority: String?
    public init(projectId: String? = nil, title: String, description: String? = nil, assignee: String? = nil, priority: String? = nil) {
        self.projectId = projectId
        self.title = title
        self.description = description
        self.assignee = assignee
        self.priority = priority
    }
    public struct Answer: Codable, Hashable, Sendable {
        public var workItemId: String
    }
}

public struct TaskGet: Operation {
    public static let name = "task_get"
    public static let writes = false
    public var taskId: String
    public init(taskId: String) {
        self.taskId = taskId
    }
    public struct Answer: Codable, Hashable, Sendable {
        public var task: WorkItemProjection
        public var comments: [CommentItem]?
        public var dueDate: String?
        public var claimedBy: ClaimValue?
        public var subtasks: [TaskSummary]?
    }
}

public struct TaskList: Operation {
    public static let name = "task_list"
    public static let writes = false
    public var assignee: [String]?
    public var projectId: String?
    public var includeDone: Bool?
    public var limit: Int?
    public var cursor: String?
    public init(assignee: [String]? = nil, projectId: String? = nil, includeDone: Bool? = nil, limit: Int? = nil, cursor: String? = nil) {
        self.assignee = assignee
        self.projectId = projectId
        self.includeDone = includeDone
        self.limit = limit
        self.cursor = cursor
    }
    public struct Answer: Codable, Hashable, Sendable {
        public var tasks: [TaskSummary]
        public var nextCursor: String?
        public var total: Int
    }
}

public struct TaskUpdate: Operation {
    public static let name = "task_update"
    public static let writes = true
    public var taskId: String
    public var expectedVersion: Int
    public var status: String?
    public var assignee: String?
    public var priority: String?
    public init(taskId: String, expectedVersion: Int, status: String? = nil, assignee: String? = nil, priority: String? = nil) {
        self.taskId = taskId
        self.expectedVersion = expectedVersion
        self.status = status
        self.assignee = assignee
        self.priority = priority
    }
    public struct Answer: Codable, Hashable, Sendable {
        public var version: Int
    }
}

public struct ThreadStart: Operation {
    public static let name = "thread_start"
    public static let writes = true
    public var conversationId: String
    public var fromMessageId: String?
    public init(conversationId: String, fromMessageId: String? = nil) {
        self.conversationId = conversationId
        self.fromMessageId = fromMessageId
    }
    public struct Answer: Codable, Hashable, Sendable {
        public var id: String
    }
}

public struct WorkflowGet: Operation {
    public static let name = "workflow_get"
    public static let writes = false
    public var projectId: String
    public init(projectId: String) {
        self.projectId = projectId
    }
    public struct Answer: Codable, Hashable, Sendable {
        public var statuses: [WorkflowStatus]
        public var transitions: [WorkflowTransition]
    }
}

public struct AcceptanceCriterionProjection: Codable, Hashable, Sendable, Identifiable {
    public var id: String
    public var text: String
    public var completed: Bool
    public init(id: String, text: String, completed: Bool) {
        self.id = id
        self.text = text
        self.completed = completed
    }
}

public struct AssigneeProjection: Codable, Hashable, Sendable {
    public var actorId: String
    public var displayName: String
    public init(actorId: String, displayName: String) {
        self.actorId = actorId
        self.displayName = displayName
    }
}

public struct BlockedProjection: Codable, Hashable, Sendable {
    public var reason: String
    public init(reason: String) {
        self.reason = reason
    }
}

public struct ClaimValue: Codable, Hashable, Sendable {
    public var claimedBy: String
    public init(claimedBy: String) {
        self.claimedBy = claimedBy
    }
}

public struct CommentItem: Codable, Hashable, Sendable, Identifiable {
    public var id: String
    public var at: String
    public var author: String
    public var text: String
    public init(id: String, at: String, author: String, text: String) {
        self.id = id
        self.at = at
        self.author = author
        self.text = text
    }
}

public struct ConversationDetail: Codable, Hashable, Sendable, Identifiable {
    public var id: String
    public var kind: String
    public var name: String
    public var projectId: String
    public var parent: ParentRef?
    public var status: String?
    public init(id: String, kind: String, name: String, projectId: String, parent: ParentRef? = nil, status: String? = nil) {
        self.id = id
        self.kind = kind
        self.name = name
        self.projectId = projectId
        self.parent = parent
        self.status = status
    }
}

public struct ConversationSummary: Codable, Hashable, Sendable, Identifiable {
    public var id: String
    public var kind: String
    public var name: String
    public var projectId: String
    public var projectName: String
    public var lastMessage: LastMessage?
    public var unreadCount: Int
    public var muted: Bool?
    public var parentName: String?
    public init(id: String, kind: String, name: String, projectId: String, projectName: String, lastMessage: LastMessage? = nil, unreadCount: Int, muted: Bool? = nil, parentName: String? = nil) {
        self.id = id
        self.kind = kind
        self.name = name
        self.projectId = projectId
        self.projectName = projectName
        self.lastMessage = lastMessage
        self.unreadCount = unreadCount
        self.muted = muted
        self.parentName = parentName
    }
}

public struct DocEntry: Codable, Hashable, Sendable, Identifiable {
    public var id: String
    public var kind: String
    public var title: String
    public init(id: String, kind: String, title: String) {
        self.id = id
        self.kind = kind
        self.title = title
    }
}

public struct FileSummary: Codable, Hashable, Sendable {
    public var fileId: String
    public var name: String
    public var contentType: String
    public var width: Int?
    public var height: Int?
    public init(fileId: String, name: String, contentType: String, width: Int? = nil, height: Int? = nil) {
        self.fileId = fileId
        self.name = name
        self.contentType = contentType
        self.width = width
        self.height = height
    }
}

public struct LastMessage: Codable, Hashable, Sendable {
    public var at: String
    public var author: String
    public var text: String
    public var removed: Bool?
    public init(at: String, author: String, text: String, removed: Bool? = nil) {
        self.at = at
        self.author = author
        self.text = text
        self.removed = removed
    }
}

public struct MessageContent: Codable, Hashable, Sendable {
    public var version: Int
    public var nodes: [MessageNode]
    public init(version: Int, nodes: [MessageNode]) {
        self.version = version
        self.nodes = nodes
    }
}

public struct MessageItem: Codable, Hashable, Sendable {
    public var id: String?
    public var at: String
    public var author: String
    public var authorId: String?
    public var sequence: Int
    public var text: String
    public var replyTo: ReplyQuote?
    public var reactions: [ReactionSummary]?
    public var threads: [ThreadRef]?
    public var attachments: [FileSummary]?
    public var removed: Bool?
    public var editedAt: String?
    public init(id: String? = nil, at: String, author: String, authorId: String? = nil, sequence: Int, text: String, replyTo: ReplyQuote? = nil, reactions: [ReactionSummary]? = nil, threads: [ThreadRef]? = nil, attachments: [FileSummary]? = nil, removed: Bool? = nil, editedAt: String? = nil) {
        self.id = id
        self.at = at
        self.author = author
        self.authorId = authorId
        self.sequence = sequence
        self.text = text
        self.replyTo = replyTo
        self.reactions = reactions
        self.threads = threads
        self.attachments = attachments
        self.removed = removed
        self.editedAt = editedAt
    }
}

public struct MessageNode: Codable, Hashable, Sendable {
    public var type: String
    public var text: String?
    public var actorId: String?
    public init(type: String, text: String? = nil, actorId: String? = nil) {
        self.type = type
        self.text = text
        self.actorId = actorId
    }
}

public struct ParentRef: Codable, Hashable, Sendable, Identifiable {
    public var id: String
    public var name: String
    public init(id: String, name: String) {
        self.id = id
        self.name = name
    }
}

public struct PersonFound: Codable, Hashable, Sendable, Identifiable {
    public var id: String
    public var name: String
    public var handle: String
    public var kind: String
    public init(id: String, name: String, handle: String, kind: String) {
        self.id = id
        self.name = name
        self.handle = handle
        self.kind = kind
    }
}

public struct QuickHit: Codable, Hashable, Sendable, Identifiable {
    public var id: String
    public var kind: String
    public var title: String
    public var detail: String?
    public var snippet: String?
    public var path: String?
    public init(id: String, kind: String, title: String, detail: String? = nil, snippet: String? = nil, path: String? = nil) {
        self.id = id
        self.kind = kind
        self.title = title
        self.detail = detail
        self.snippet = snippet
        self.path = path
    }
}

public struct ReactionSummary: Codable, Hashable, Sendable {
    public var emoji: String
    public var count: Int
    public var byYou: Bool
    public init(emoji: String, count: Int, byYou: Bool) {
        self.emoji = emoji
        self.count = count
        self.byYou = byYou
    }
}

public struct ReplyQuote: Codable, Hashable, Sendable {
    public var author: String?
    public var text: String?
    public init(author: String? = nil, text: String? = nil) {
        self.author = author
        self.text = text
    }
}

public struct SpaceView: Codable, Hashable, Sendable, Identifiable {
    public var id: String
    public var name: String
    public var kind: String
    public var archived: Bool
    public init(id: String, name: String, kind: String, archived: Bool) {
        self.id = id
        self.name = name
        self.kind = kind
        self.archived = archived
    }
}

public struct StatusProjection: Codable, Hashable, Sendable {
    public var name: String
    public var semanticCategory: String
    public init(name: String, semanticCategory: String) {
        self.name = name
        self.semanticCategory = semanticCategory
    }
}

public struct TaskSummary: Codable, Hashable, Sendable, Identifiable {
    public var id: String
    public var key: String
    public var title: String
    public var status: String
    public var statusGroup: String
    public var priority: String
    public var project: String
    public var assignee: String?
    public var blocked: Bool
    public var dueDate: String?
    public var overdue: Bool?
    public init(id: String, key: String, title: String, status: String, statusGroup: String, priority: String, project: String, assignee: String? = nil, blocked: Bool, dueDate: String? = nil, overdue: Bool? = nil) {
        self.id = id
        self.key = key
        self.title = title
        self.status = status
        self.statusGroup = statusGroup
        self.priority = priority
        self.project = project
        self.assignee = assignee
        self.blocked = blocked
        self.dueDate = dueDate
        self.overdue = overdue
    }
}

public struct ThreadRef: Codable, Hashable, Sendable, Identifiable {
    public var id: String
    public var name: String
    public var status: String
    public init(id: String, name: String, status: String) {
        self.id = id
        self.name = name
        self.status = status
    }
}

public struct WorkItemProjection: Codable, Hashable, Sendable, Identifiable {
    public var id: String
    public var key: String
    public var title: String
    public var description: String
    public var descriptionTruncated: Bool
    public var status: StatusProjection
    public var priority: String
    public var projectId: String
    public var assignee: AssigneeProjection?
    public var blocked: BlockedProjection?
    public var acceptanceCriteria: [AcceptanceCriterionProjection]
    public var version: Int
    public var canonicalUrl: String
    public init(id: String, key: String, title: String, description: String, descriptionTruncated: Bool, status: StatusProjection, priority: String, projectId: String, assignee: AssigneeProjection? = nil, blocked: BlockedProjection? = nil, acceptanceCriteria: [AcceptanceCriterionProjection], version: Int, canonicalUrl: String) {
        self.id = id
        self.key = key
        self.title = title
        self.description = description
        self.descriptionTruncated = descriptionTruncated
        self.status = status
        self.priority = priority
        self.projectId = projectId
        self.assignee = assignee
        self.blocked = blocked
        self.acceptanceCriteria = acceptanceCriteria
        self.version = version
        self.canonicalUrl = canonicalUrl
    }
}

public struct WorkflowStatus: Codable, Hashable, Sendable, Identifiable {
    public var id: String
    public var name: String
    public var category: String
    public init(id: String, name: String, category: String) {
        self.id = id
        self.name = name
        self.category = category
    }
}

public struct WorkflowTransition: Codable, Hashable, Sendable {
    public var from: String
    public var to: String
    public init(from: String, to: String) {
        self.from = from
        self.to = to
    }
}
