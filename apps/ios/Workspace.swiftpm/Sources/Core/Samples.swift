enum Sample {
    static let viewer = Viewer(server: "local", account: "self", session: "sample")
    static let hears = Hears(workspaces: ["studio"], spaces: ["field", "press"], conversations: ["pico-dm"])
    static let firstRoom = "maps"
    static let thread = "proof"
    static let task = "print"
    static let workflow = ["Ready", "In progress", "Review", "Done"]

    static let snapshot = Snapshot(
        spaces: [
            Space(id: "field", workspaceId: "studio", name: "Field guide"),
            Space(id: "press", workspaceId: "studio", name: "Print studio"),
        ],
        conversations: [
            Conversation(id: firstRoom, name: "Trail maps", place: .channel(spaceId: "field")),
            Conversation(id: "notes", name: "Field notes", place: .channel(spaceId: "field")),
            Conversation(id: "bulletin", name: "Press notices", place: .channel(spaceId: "press"), canPost: false),
            Conversation(id: "pico-dm", name: "Pico", place: .direct),
            Conversation(id: thread, name: "Ridge map proof", place: .thread(rootId: firstRoom, fromMessageId: "ask")),
        ],
        messages: [
            Message(id: "quick", conversationId: firstRoom, sequence: 1, authorId: "self", author: "You",
                    time: "9:12", text: "Which trail opens first?"),
            Message(id: "answer", conversationId: firstRoom, sequence: 2, authorId: "pico", author: "Pico",
                    time: "9:13", text: "The ridge loop opens at 8 am.", replyToMessageId: "quick"),
            Message(id: "ask", conversationId: firstRoom, sequence: 3, authorId: "self", author: "You",
                    time: "9:16", text: "Get the ridge map ready for print. Check the route and the legend."),
            Message(id: "started", conversationId: firstRoom, sequence: 4, authorId: "pico", author: "Pico",
                    time: "9:17", text: "Started the print check. I’ll put findings in the thread."),
            Message(id: "detail", conversationId: thread, sequence: 1, authorId: "lumen", author: "Lumen",
                    time: "9:18", text: "The two creek crossings use different symbols. I’ll check the key."),
            Message(id: "dm", conversationId: "pico-dm", sequence: 1, authorId: "pico", author: "Pico",
                    time: "9:04", text: "I saved a copy of the contour notes for you."),
            Message(id: "survey", conversationId: "notes", sequence: 1, authorId: "self", author: "You",
                    time: "8:52", text: "Which plants did we see by the creek?"),
            Message(id: "press-note", conversationId: "bulletin", sequence: 1, authorId: "press", author: "Press",
                    time: "8:30", text: "Proofs are due by 3 pm. Use the north tray for folded maps."),
        ],
        replies: [
            AgentReply(id: "route", messageId: "ask", agentId: "pico", name: "Pico",
                       generation: 2, status: .claimed, progress: "Tracing the ridge loop"),
            AgentReply(id: "key", messageId: "ask", agentId: "lumen", name: "Lumen",
                       generation: 1, status: .claimed, progress: "Checking the map key"),
            AgentReply(id: "flora", messageId: "survey", agentId: "fern", name: "Fern",
                       generation: 0, status: .pending),
            AgentReply(id: "index", messageId: "survey", agentId: "reed", name: "Reed",
                       generation: 0, status: .notStarted, progress: "No field log available"),
        ],
        tasks: [
            WorkItem(id: task, spaceId: "field", key: "FG-12", title: "Proof the ridge map",
                     detail: "Confirm all turns and creek crossings. Check the symbols at print size.",
                     status: "In progress", version: 3, choices: workflow, threadId: thread),
            WorkItem(id: "plants", spaceId: "field", key: "FG-13", title: "Label the plant sketches",
                     detail: "Add the common name below each sketch.", status: "Ready", version: 1,
                     choices: workflow),
            WorkItem(id: "paper", spaceId: "press", key: "PS-4", title: "Select a paper stock",
                     detail: "The folded sample uses uncoated paper.", status: "Done", version: 4,
                     choices: workflow, canUpdate: false),
        ]
    )
}
