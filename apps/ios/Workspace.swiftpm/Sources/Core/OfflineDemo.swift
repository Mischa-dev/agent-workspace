import Foundation

// The only transport in the playground. Keep the fixture's "committed" rows
// separate from the client so losing a confirmation is a real state transition.
struct OfflineDemo {
  enum TaskResult { case changed, conflict, unavailable }

  let account: SampleAccount
  var client: Workspace
  var dropNextConfirmation = false
  private var source: Snapshot
  private var position: Int64 = 40
  private var receipts: [String: (Write<MessageSend>, Message)] = [:]
  private var appliedUpdates: [String: TaskUpdate] = [:]
  private var events: [LiveFrame] = []

  init(account: SampleAccount = .guide) {
    self.account = account
    source = account.snapshot
    client = Workspace(viewer: account.viewer, snapshot: source, hears: account.hears, position: 40)
  }

  var canAdvance: Bool {
    source.replies.contains { $0.status == .claimed && $0.messageId == "ask" }
  }

  mutating func send(in room: String, id: String, now: Date) {
    if client.enqueue(in: room, id: id) { deliver(id, now: now) }
  }

  mutating func resolve(_ entry: PendingSend, action: Workspace.Recovery, now: Date) {
    guard client.resolve(entry, for: account.viewer, action: action) else { return }
    if case .sendAsNew(let id) = action { deliver(id, now: now) }
  }

  // The offline menu changes what the next authorized read returns. It cannot
  // grant posting in a room that was read-only in the original fixture.
  mutating func changePosting(in room: String, to enabled: Bool, now: Date) {
    guard account.snapshot.room(room)?.canPost == true, client.cache.room(room) != nil,
      let index = source.conversations.firstIndex(where: { $0.id == room })
    else { return }
    source.conversations[index].canPost = enabled
    position += 1
    reconnect(now: now)
  }

  // Simulate a long gap without changing the system clock. A full refetch sees
  // the saved message but has no client key to prove which write it came from.
  mutating func reconnectAfterExpiry() {
    guard client.connection == .paused,
      let last = client.pending.filter({ $0.state == .unconfirmed }).compactMap(\.firstAttempt)
        .max()
    else { return }
    reconnect(now: last.addingTimeInterval(86_400), resync: true)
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
      message = Message(
        id: "post-\(position)", conversationId: input.conversationId, sequence: sequence,
        authorId: account.viewer.account, author: "You", time: "Now",
        text: input.text, replyToMessageId: input.replyToMessageId)
      source.messages.append(message)
      receipts[id] = (write, message)
      let payload = LiveFrame.Payload(
        conversationId: message.conversationId, messageId: message.id,
        authorActorId: message.authorId, clientMessageId: write.id)
      let event = LiveFrame.Event(
        eventID: "event-\(position)", type: "message.created", payload: payload)
      events.append(LiveFrame(type: "event", position: String(position), event: event))
    }
    if dropNextConfirmation {
      dropNextConfirmation = false
      client.pause()
    } else {
      client.confirm(write, message: message, for: account.viewer)
    }
  }

  mutating func reconnect(now: Date, resync: Bool = false) {
    let page = ResumePage(
      position: String(position), more: false, resync: resync,
      hears: account.hears, events: resync ? [] : events)
    guard client.resume(page, after: client.position, for: account.viewer, refreshed: source) else {
      return
    }
    events.removeAll()
    // Replay only after access has been refreshed and matching events reconciled.
    for entry in client.pending { deliver(entry.id, now: now) }
  }

  mutating func move(_ write: Write<TaskUpdate>) -> TaskResult {
    let update = write.input
    guard client.connection == .current, let current = client.cache.task(update.taskId),
      current.canUpdate,
      let index = source.tasks.firstIndex(where: { $0.id == update.taskId }),
      source.tasks[index].canUpdate, source.tasks[index].choices.contains(update.status)
    else { return .unavailable }
    // A receipt is replayable only with the same input and current access.
    if let previous = appliedUpdates[write.id] {
      return previous == update ? .changed : .conflict
    }
    guard source.tasks[index].version == update.expectedVersion else {
      client.receive(source.tasks[index], for: account.viewer)
      return .conflict
    }
    source.tasks[index].status = update.status
    source.tasks[index].version += 1
    appliedUpdates[write.id] = update
    position += 1
    client.receive(source.tasks[index], for: account.viewer)
    return .changed
  }

  // One explicit step at a time, so the first screen and reconnect are reproducible.
  mutating func advance(now: Date) {
    guard
      let index = source.replies.firstIndex(where: {
        $0.messageId == "ask" && $0.status == .claimed
      })
    else { return }
    let reply = source.replies[index]
    source.replies[index].status = .replied
    let line =
      reply.id == "route"
      ? "All six turns match the route." : "Both crossings now use the footbridge symbol."
    source.replies[index].progress = line
    position += 1
    let sequence = (source.timeline(Sample.thread).last?.sequence ?? 0) + 1
    source.messages.append(
      Message(
        id: "finding-\(position)", conversationId: Sample.thread, sequence: sequence,
        authorId: reply.agentId, author: reply.name, time: "Now", text: line))
    if client.connection == .current { reconnect(now: now) }
  }
}
