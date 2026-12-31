import Foundation

struct Draft: Equatable {
  var text = ""
  var replyToMessageId: String?

  var body: String { text.trimmingCharacters(in: .whitespacesAndNewlines) }
}

struct PendingSend: Identifiable, Equatable {
  enum State { case queued, sending, unconfirmed, unsent, needsReview }
  let owner: Viewer
  let write: Write<MessageSend>
  var state: State = .queued
  var firstAttempt: Date?
  var id: String { write.id }
  var needsDecision: Bool { state == .unsent || state == .needsReview }
}

struct Workspace: Equatable {
  enum Connection { case current, paused, catchingUp, signedOut }
  enum Recovery {
    case dismiss, edit
    case sendAsNew(id: String)
  }

  private(set) var viewer: Viewer?
  private(set) var cache: Snapshot
  private(set) var position: Int64
  private(set) var connection: Connection = .current
  private(set) var pending: [PendingSend] = []
  private var drafts: [String: Draft] = [:]
  private var usedKeys: Set<String> = []

  init(viewer: Viewer, snapshot: Snapshot, hears: Hears, position: Int64) {
    self.viewer = viewer
    cache = snapshot.visible(to: hears)
    self.position = position
  }

  mutating func signOut() {
    viewer = nil
    cache = Snapshot()
    connection = .signedOut
    position = 0
    drafts.removeAll()
    pending.removeAll()
    usedKeys.removeAll()
  }

  func draft(in room: String) -> Draft { drafts[room] ?? Draft() }

  func localStatus(in room: String) -> String? {
    let entries = pending.filter { $0.write.input.conversationId == room }
    let hasDraft = draft(in: room) != Draft()
    let status: String
    if entries.contains(where: { $0.state == .needsReview }) {
      status = "Check delivery"
    } else if entries.contains(where: { $0.state == .unsent }) {
      status = "Not sent"
    } else if entries.contains(where: { $0.state == .unconfirmed }) {
      status = "Awaiting confirmation"
    } else if !entries.isEmpty {
      status = "Waiting to send"
    } else {
      return hasDraft ? "Draft" : nil
    }
    return hasDraft ? "\(status) · Draft" : status
  }

  mutating func edit(_ draft: Draft, in room: String) {
    guard cache.room(room)?.canPost == true else { return }
    if let quote = draft.replyToMessageId, cache.message(quote, in: room) == nil { return }
    drafts[room] = draft
  }

  // Consume a draft and allocate its one logical send in the same transition.
  // A second tap sees an empty draft. Two distinct submissions can say the same thing.
  @discardableResult
  mutating func enqueue(in room: String, id: String) -> Bool {
    let draft = draft(in: room)
    guard let viewer, cache.room(room)?.canPost == true, !draft.body.isEmpty,
      !id.isEmpty, usedKeys.insert(id).inserted
    else { return false }
    let input = MessageSend(
      conversationId: room, text: draft.body, replyToMessageId: draft.replyToMessageId)
    pending.append(PendingSend(owner: viewer, write: Write(id: id, input: input)))
    drafts[room] = nil
    return true
  }

  mutating func begin(_ id: String, now: Date) -> Write<MessageSend>? {
    guard connection == .current, let index = pending.firstIndex(where: { $0.id == id }),
      [.queued, .unconfirmed].contains(pending[index].state), canPost(pending[index].write.input)
    else { return nil }
    // A receipt is only kept for a day. A clock reversal is also ambiguous.
    if let start = pending[index].firstAttempt {
      guard (0..<86_400).contains(now.timeIntervalSince(start)) else {
        pending[index].state = .needsReview
        return nil
      }
    } else {
      pending[index].firstAttempt = now
    }
    pending[index].state = .sending
    return pending[index].write
  }

  // A queued quote is part of an immutable write. Never silently drop it to retry.
  private func canPost(_ input: MessageSend) -> Bool {
    guard cache.room(input.conversationId)?.canPost == true else { return false }
    guard let quote = input.replyToMessageId else { return true }
    return cache.message(quote, in: input.conversationId) != nil
  }

  // Resolve exactly the row the person reviewed. A late confirmation, revoked
  // access or a second tap while a dialog is open must not cause another write.
  @discardableResult
  mutating func resolve(_ entry: PendingSend, for owner: Viewer, action: Recovery) -> Bool {
    guard owner == viewer, entry.needsDecision, let index = pending.firstIndex(of: entry)
    else { return false }
    let input = entry.write.input
    switch action {
    case .dismiss:
      pending.remove(at: index)
    case .edit:
      // Editing a definitely unsent reply may detach a vanished quote. Never
      // overwrite a newer draft or silently turn an unknown result into a send.
      let room = input.conversationId
      guard entry.state == .unsent, cache.room(room)?.canPost == true, draft(in: room) == Draft()
      else { return false }
      let quote = cache.message(input.replyToMessageId, in: room)
      drafts[room] = Draft(text: input.text, replyToMessageId: quote?.id)
      pending.remove(at: index)
    case .sendAsNew(let id):
      guard connection == .current, canPost(input), !id.isEmpty, usedKeys.insert(id).inserted
      else { return false }
      pending[index] = PendingSend(owner: owner, write: Write(id: id, input: input))
    }
    return true
  }

  mutating func pause() {
    guard viewer != nil else { return }
    connection = .paused
    for index in pending.indices where pending[index].state == .sending {
      pending[index].state = .unconfirmed
    }
  }

  mutating func confirm(_ write: Write<MessageSend>, message: Message, for owner: Viewer) {
    guard owner == viewer, message.authorId == owner.account,
      message.conversationId == write.input.conversationId,
      pending.contains(where: { $0.write == write && $0.firstAttempt != nil })
    else { return }
    if cache.message(message.id, in: message.conversationId) == nil {
      cache.messages.append(message)
    }
    pending.removeAll { $0.id == write.id }
  }

  // The sample is small enough to refetch all visible rows in one read. A real
  // transport would refresh the records invalidated by the events, or all on resync.
  // Use the returned high-water mark, never the largest visible event position.
  @discardableResult
  mutating func resume(_ page: ResumePage, after: Int64, for owner: Viewer, refreshed: Snapshot?)
    -> Bool
  {
    guard owner == viewer, after == position, let next = Int64(page.position),
      next >= after, !page.more || next > after
    else { return false }
    cache = (refreshed ?? cache).visible(to: page.hears)
    // Losing visibility evicts everything. A readable room that becomes read-only
    // keeps the composer and each send separately, even when posting later returns.
    drafts = drafts.filter { cache.room($0.key) != nil }
    pending.removeAll { cache.room($0.write.input.conversationId) == nil }
    for index in pending.indices where !canPost(pending[index].write.input) {
      pending[index].state = pending[index].firstAttempt == nil ? .unsent : .needsReview
    }
    for (room, draft) in drafts where draft.replyToMessageId != nil {
      if cache.message(draft.replyToMessageId, in: room) == nil {
        drafts[room]?.replyToMessageId = nil
      }
    }

    guard refreshed != nil else {
      connection = .catchingUp
      return false
    }
    if !page.resync {
      var seen = Set<String>()
      for frame in page.events {
        guard frame.type == "event", let cursor = Int64(frame.position),
          cursor > after, cursor <= next, seen.insert(frame.event.eventID).inserted,
          frame.event.type == "message.created"
        else { continue }
        let info = frame.event.payload
        guard let key = info.clientMessageId, let room = info.conversationId,
          info.authorActorId == owner.account,
          let message = cache.message(info.messageId, in: room),
          let write = pending.first(where: { $0.id == key })?.write
        else { continue }
        confirm(write, message: message, for: owner)
      }
    }
    position = next
    connection = page.more ? .catchingUp : .current
    return true
  }

  // Live progress applies only to this exact claim. A stale line can't restart
  // an answered request or replace another agent working on the same message.
  mutating func progress(
    _ line: String, request: String, agent: String, generation: Int, for owner: Viewer
  ) {
    guard owner == viewer, connection == .current,
      let index = cache.replies.firstIndex(where: {
        $0.id == request && $0.agentId == agent && $0.generation == generation
          && $0.status == .claimed
      })
    else { return }
    cache.replies[index].progress = line
  }

  mutating func receive(_ task: WorkItem, for owner: Viewer) {
    guard owner == viewer, let index = cache.tasks.firstIndex(where: { $0.id == task.id }),
      cache.tasks[index].spaceId == task.spaceId,
      task.version > cache.tasks[index].version
    else { return }
    var visible = task
    if let thread = task.threadId, cache.room(thread) == nil { visible.threadId = nil }
    cache.tasks[index] = visible
  }
}
