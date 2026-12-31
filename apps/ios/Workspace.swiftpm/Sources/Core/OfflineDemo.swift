import Foundation

// The only transport in the playground. Keep the fixture's "committed" rows
// separate from the client so losing a confirmation is a real state transition.
struct OfflineDemo {
    enum TaskResult { case changed, conflict, unavailable }

    var client = Workspace(viewer: Sample.viewer, snapshot: Sample.snapshot, hears: Sample.hears, position: 40)
    var dropNextConfirmation = false
    private var source = Sample.snapshot
    private var position: Int64 = 40
    private var receipts: [String: (Write<MessageSend>, Message)] = [:]
    private var events: [LiveFrame] = []

    var canAdvance: Bool { source.replies.contains { $0.status == .claimed && $0.messageId == "ask" } }

    mutating func send(in room: String, id: String, now: Date) {
        if client.enqueue(in: room, id: id) { deliver(id, now: now) }
    }

    private mutating func deliver(_ id: String, now: Date) {
        guard let write = client.begin(id, now: now) else { return }
        let input = write.input
        let message: Message
        if let (prior, saved) = receipts[id] {
            precondition(prior == write, "A retry must have identical input")
            message = saved
        } else {
            position += 1
            let sequence = (source.timeline(input.conversationId).last?.sequence ?? 0) + 1
            message = Message(id: "post-\(position)", conversationId: input.conversationId, sequence: sequence,
                              authorId: Sample.viewer.account, author: "You", time: "Now",
                              text: input.text, replyToMessageId: input.replyToMessageId)
            source.messages.append(message)
            receipts[id] = (write, message)
            let payload = LiveFrame.Payload(conversationId: message.conversationId, messageId: message.id,
                                            authorActorId: message.authorId, clientMessageId: write.id)
            let event = LiveFrame.Event(eventID: "event-\(position)", type: "message.created", payload: payload)
            events.append(LiveFrame(type: "event", position: String(position), event: event))
        }
        if dropNextConfirmation {
            dropNextConfirmation = false
            client.pause()
        } else {
            client.confirm(write, message: message, for: Sample.viewer)
        }
    }

    mutating func reconnect(now: Date, resync: Bool = false) {
        let page = ResumePage(position: String(position), more: false, resync: resync,
                              hears: Sample.hears, events: resync ? [] : events)
        guard client.resume(page, after: client.position, for: Sample.viewer, refreshed: source) else { return }
        events.removeAll()
        // Replay only after access has been refreshed and matching events reconciled.
        for entry in client.pending { deliver(entry.id, now: now) }
    }

    mutating func move(_ write: Write<TaskUpdate>) -> TaskResult {
        let update = write.input
        guard client.connection == .current, let current = client.cache.task(update.taskId), current.canUpdate,
              let index = source.tasks.firstIndex(where: { $0.id == update.taskId }),
              source.tasks[index].canUpdate, source.tasks[index].choices.contains(update.status)
        else { return .unavailable }
        guard source.tasks[index].version == update.expectedVersion else {
            client.receive(source.tasks[index], for: Sample.viewer)
            return .conflict
        }
        source.tasks[index].status = update.status
        source.tasks[index].version += 1
        position += 1
        client.receive(source.tasks[index], for: Sample.viewer)
        return .changed
    }

    // One explicit step at a time, so the first screen and reconnect are reproducible.
    mutating func advance(now: Date) {
        guard let index = source.replies.firstIndex(where: { $0.messageId == "ask" && $0.status == .claimed })
        else { return }
        let reply = source.replies[index]
        source.replies[index].status = .replied
        let line = reply.id == "route" ? "All six turns match the route." : "Both crossings now use the footbridge symbol."
        source.replies[index].progress = line
        position += 1
        let sequence = (source.timeline(Sample.thread).last?.sequence ?? 0) + 1
        source.messages.append(Message(id: "finding-\(position)", conversationId: Sample.thread, sequence: sequence,
                                      authorId: reply.agentId, author: reply.name, time: "Now", text: line))
        if client.connection == .current { reconnect(now: now) }
    }
}
