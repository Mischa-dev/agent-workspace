import { isSpaceAddress } from '../app/href'
import { requestJson } from '../api/client'
import { callOp, newRequestId } from '../api/ops'
import { asRecord, capability, integer, normalizeConversationActor, nullableString, REMOVED_MESSAGE_CONTENT, string } from './sidebarApi'
import { parseSteps } from './liveReplies'
import { linksToSend, type ComposerLink, type FileAttachment } from '../files/model'
import {
  isSafeMessageText,
  parseMessageContent,
} from './messageContentModel'
import type {
  AgentReachKey,
  AnswerWork,
  ConversationActor,
  ConversationKind,
  ConversationRequest,
  HeardAgent,
  ReplyRequest,
  ReplyRequestStatus,
  ConversationMessage,
  ConversationSystemEvent,
  ConversationTimelineEntry,
  ConversationTimelinePage,
  ConversationWorkItemChip,
  MentionSearchPage,
  MessageContentV1,
  MessageReaction,
  MessageRemoval,
  MessageRevision,
  MessageRevisions,
  SavedMark,
  WhileWorking,
} from './types'
import { timed } from '../telemetry/timings'

export {
  createChannel,
  getProjectConversationSidebar,
  listThreads,
  markConversationSeen,
  normalizeConversationActor,
  REMOVED_MESSAGE_CONTENT,
} from './sidebarApi'

function normalizeWorkItemReference(
  value: unknown,
): ConversationWorkItemChip | null {
  const item = asRecord(value)
  if (
    typeof item.id !== 'string' ||
    typeof item.key !== 'string' ||
    typeof item.href !== 'string' ||
    !isSpaceAddress(item.href)
  ) {
    return null
  }
  return {
    id: item.id,
    key: item.key.slice(0, 64),
    title: typeof item.title === 'string' ? item.title.slice(0, 240) : undefined,
    statusCategory:
      typeof item.statusCategory === 'string' ? item.statusCategory.slice(0, 40) : undefined,
    archivedAt: nullableString(item.archivedAt),
    href: item.href,
  }
}

function normalizeRemoval(value: unknown): MessageRemoval | null {
  if (!value || typeof value !== 'object' || Array.isArray(value)) return null
  const removal = asRecord(value)
  return {
    removedAt: string(removal.removedAt),
    removedBy: normalizeConversationActor(removal.removedBy),
    via: typeof removal.via === 'string' ? removal.via.slice(0, 80) : null,
  }
}

export function normalizeMessage(value: unknown): ConversationMessage | null {
  const message = asRecord(value)
  const author = normalizeConversationActor(message.author)
  const removed = normalizeRemoval(message.removed)
  if (typeof message.id !== 'string' || !author) return null
  const common = {
    id: message.id,
    author,
    createdAt: string(message.createdAt),
    via: typeof message.via === 'string' ? message.via.slice(0, 80) : null,
    revision: Math.max(1, integer(message.revision, 1)),
    editedAt: nullableString(message.editedAt),
  }
  // A removed message has no nodes, which parseMessageContent rejects. Keep it
  // as a tombstone, and never keep any text that came with it.
  if (removed) {
    return {
      ...common,
      content: REMOVED_MESSAGE_CONTENT,
      plainText: '',
      mentionedActors: [],
      referencedWorkItems: [],
      removed,
      reactions: [],
    }
  }
  const content = parseMessageContent(message.content)
  if (
    !content ||
    typeof message.plainText !== 'string' ||
    !isSafeMessageText(message.plainText)
  ) {
    return null
  }
  return {
    ...common,
    removed: null,
    content,
    plainText: message.plainText,
    mentionedActors: Array.isArray(message.mentionedActors)
      ? message.mentionedActors
          .map(normalizeConversationActor)
          .filter((actor): actor is ConversationActor => actor !== null)
      : [],
    referencedWorkItems: Array.isArray(message.referencedWorkItems)
      ? message.referencedWorkItems
          .map(normalizeWorkItemReference)
          .filter(
            (item): item is ConversationWorkItemChip => item !== null,
          )
      : [],
    reactions: normalizeReactions(message.reactions),
    // Checked where they're shown (normalizeFiles, normalizeLinkPreviews), so
    // that code loads with the conversation pages rather than with the app.
    attachments: message.attachments as unknown[] | undefined,
    links: message.links as unknown[] | undefined,
    linkPreviews: message.linkPreviews as unknown[] | undefined,
    // Checked where it's shown (ForwardedQuote), off the first load.
    forwarded: message.forwarded ?? null,
    replyTo: message.replyTo ?? null,
    saved: normalizeSavedMark(message.saved),
    madeInto: Array.isArray(message.madeInto)
      ? message.madeInto.map(asRecord).flatMap((made) =>
          typeof made.kind === 'string' && typeof made.id === 'string' ? [{ kind: made.kind, id: made.id }] : [],
        )
      : [],
    note: message.note === true,
    interim: message.interim === true,
    work: normalizeWork(message.work),
  }
}

function normalizeWork(value: unknown): AnswerWork | null {
  const work = asRecord(value)
  const steps = integer(work.steps)
  return typeof work.requestId === 'string' && steps > 0 ? { requestId: work.requestId, steps, seconds: Math.max(0, integer(work.seconds)) } : null
}

/** Questions raised in a conversation; answering one is offered only where the server says so. */
export function normalizeRequests(value: unknown): ConversationRequest[] {
  if (!Array.isArray(value)) return []
  return value
    .map(asRecord)
    .filter((request) => typeof request.id === 'string' && typeof request.title === 'string' && Array.isArray(request.options))
    .map(
      (request) =>
        ({
          ...request,
          mayAnswer: request.mayAnswer === true,
          raiser: normalizeConversationActor(request.raiser),
          answerer: normalizeConversationActor(request.answerer),
        }) as ConversationRequest,
    )
}

function normalizeSavedMark(value: unknown): SavedMark | null {
  const saved = asRecord(value)
  return typeof saved.id === 'string' ? { id: saved.id, remindAt: nullableString(saved.remindAt) } : null
}

// A standard emoji's name, or a custom emoji's id.
const REACTION_NAME = /^(?:[a-z0-9_]{1,32}|[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12})$/
const MAX_REACTION_ACTORS = 20

function normalizeReaction(value: unknown): MessageReaction | null {
  const reaction = asRecord(value)
  if (
    typeof reaction.emoji !== 'string' ||
    reaction.emoji.length === 0 ||
    reaction.emoji.length > 16 ||
    typeof reaction.name !== 'string' ||
    !REACTION_NAME.test(reaction.name) ||
    !Number.isSafeInteger(reaction.count) ||
    (reaction.count as number) < 1 ||
    typeof reaction.byViewer !== 'boolean'
  ) {
    return null
  }
  return {
    emoji: reaction.emoji,
    name: reaction.name,
    count: reaction.count as number,
    byViewer: reaction.byViewer,
    actors: Array.isArray(reaction.actors)
      ? reaction.actors
          .slice(0, MAX_REACTION_ACTORS)
          .map(normalizeConversationActor)
          .filter((actor): actor is ConversationActor => actor !== null)
      : [],
  }
}

/** Reactions from the wire; malformed ones are dropped rather than failing the message. */
export function normalizeReactions(value: unknown): MessageReaction[] {
  if (!Array.isArray(value)) return []
  return value.map(normalizeReaction).filter((reaction): reaction is MessageReaction => reaction !== null)
}

export function normalizeTimelineEntry(
  value: unknown,
): ConversationTimelineEntry | null {
  const entry = asRecord(value)
  const kind = entry.kind
  if (
    typeof entry.id !== 'string' ||
    !Number.isSafeInteger(entry.sequence) ||
    (entry.sequence as number) < 1 ||
    (kind !== 'message' && kind !== 'worker_event' && kind !== 'system')
  ) {
    return null
  }
  const message = entry.message ? normalizeMessage(entry.message) : null
  const worker = asRecord(entry.workerEvent)
  const workerEvent =
    typeof worker.id === 'string' &&
    typeof worker.agentRunId === 'string' &&
    typeof worker.kind === 'string' &&
    typeof worker.summary === 'string'
      ? {
          id: worker.id,
          agentRunId: worker.agentRunId,
          kind: worker.kind.slice(0, 120),
          summary: worker.summary.slice(0, 2_000),
          createdAt: string(worker.createdAt, string(entry.createdAt)),
        }
      : null
  if ((kind === 'message' && !message) || (kind === 'worker_event' && !workerEvent)) {
    return null
  }
  const said = asRecord(entry.system)
  const system: ConversationSystemEvent | null =
    said.type === 'made_into' && typeof said.actorId === 'string' && typeof said.thingKind === 'string' && typeof said.thingId === 'string'
      ? {
          type: 'made_into',
          actorId: said.actorId,
          actorName: typeof said.actorName === 'string' ? said.actorName : null,
          thingKind: said.thingKind.slice(0, 60),
          thingId: said.thingId,
          ...(typeof said.messageId === 'string' ? { messageId: said.messageId } : {}),
        }
      : null
  return {
    id: entry.id,
    sequence: entry.sequence as number,
    kind,
    createdAt: string(entry.createdAt),
    message,
    workerEvent,
    system,
  }
}

const conversationKindLabel: Record<ConversationKind, string> = {
  channel: 'Channel',
  thread: 'Thread',
  dm: 'Direct message',
  group: 'Group',
}

export function normalizeTimelinePage(value: unknown): ConversationTimelinePage {
  const root = asRecord(value)
  const conversation = asRecord(root.conversation)
  const readState = asRecord(root.readState)
  const kind = conversation.kind
  if (
    typeof conversation.id !== 'string' ||
    typeof conversation.projectId !== 'string' ||
    (kind !== 'channel' && kind !== 'thread' && kind !== 'dm' && kind !== 'group')
  ) {
    throw new Error('Timeline response is missing its Conversation boundary.')
  }
  const entries = Array.isArray(root.entries)
    ? root.entries
        .map(normalizeTimelineEntry)
        .filter((entry): entry is ConversationTimelineEntry => entry !== null)
        .sort((left, right) => left.sequence - right.sequence)
    : []
  return {
    conversation: {
      id: conversation.id,
      projectId: conversation.projectId,
      kind,
      parentChannelId: nullableString(conversation.parentChannelId),
      originMessageId: nullableString(conversation.originMessageId),
      name: string(conversation.name, conversationKindLabel[kind]),
      archivedAt: nullableString(conversation.archivedAt),
      version: Math.max(1, integer(conversation.version, 1)),
      threadStatus: nullableString(conversation.threadStatus),
      threadOutcome: nullableString(conversation.threadOutcome),
      parentKind: ['channel', 'dm', 'group'].includes(String(conversation.parentKind))
        ? (conversation.parentKind as ConversationKind)
        : null,
      workingNotes: conversation.workingNotes === true,
      private: conversation.private === true,
    },
    linkedWorkItems: Array.isArray(root.linkedWorkItems)
      ? root.linkedWorkItems
          .map(normalizeWorkItemReference)
          .filter((item): item is ConversationWorkItemChip => item !== null)
      : [],
    entries,
    nextCursor: nullableString(root.nextCursor),
    highestSequence: Math.max(0, integer(root.highestSequence)),
    readState: {
      highestSeenSequence: Math.max(
        0,
        integer(readState.highestSeenSequence),
      ),
      version: Math.max(0, integer(readState.version)),
    },
    capabilities: {
      view: capability(root.capabilities, 'view'),
      sendMessage: capability(root.capabilities, 'sendMessage'),
      archive: capability(root.capabilities, 'archive'),
      restore: capability(root.capabilities, 'restore'),
      markSeen: capability(root.capabilities, 'markSeen'),
      editMessages: capability(root.capabilities, 'editMessages'),
      removeOwnMessages: capability(root.capabilities, 'removeOwnMessages'),
      removeAnyMessage: capability(root.capabilities, 'removeAnyMessage'),
    },
    replyRequests: Array.isArray(root.replyRequests)
      ? root.replyRequests
          .map(normalizeReplyRequest)
          .filter((request): request is ReplyRequest => request !== null)
      : [],
    heard: Array.isArray(root.heard) ? root.heard.map(normalizeHeardAgent).filter((agent): agent is HeardAgent => agent !== null) : [],
    requests: normalizeRequests(root.requests),
    agentTurnsRemaining: Number.isSafeInteger(root.agentTurnsRemaining)
      ? (root.agentTurnsRemaining as number)
      : null,
  }
}

const replyStatuses: ReplyRequestStatus[] = [
  'pending',
  'claimed',
  'replied',
  'passed',
  'released',
  'expired',
  'cancelled',
  'not_started',
]

const reaches: AgentReachKey[] = ['online', 'asleep', 'offline', 'never_connected', 'off']

function normalizeHeardAgent(value: unknown): HeardAgent | null {
  const record = asRecord(value)
  if (typeof record.messageId !== 'string' || typeof record.agentId !== 'string' || typeof record.name !== 'string') return null
  return { messageId: record.messageId, agentId: record.agentId, name: record.name, state: record.state === 'reading' ? 'reading' : 'quiet', reason: nullableString(record.reason) }
}

function normalizeReplyRequest(value: unknown): ReplyRequest | null {
  const record = asRecord(value)
  const agent = normalizeConversationActor(record.agent)
  if (
    typeof record.id !== 'string' ||
    typeof record.messageId !== 'string' ||
    !agent ||
    !replyStatuses.includes(record.status as ReplyRequestStatus)
  ) {
    return null
  }
  return {
    id: record.id,
    messageId: record.messageId,
    agent,
    required: record.required === true,
    because: nullableString(record.because),
    status: record.status as ReplyRequestStatus,
    reason: nullableString(record.reason),
    progress: nullableString(record.progress),
    progressAt: nullableString(record.progressAt),
    updatedAt: string(record.updatedAt),
    agentLastSeenAt: nullableString(record.agentLastSeenAt),
    agentReach: reaches.find((reach) => reach === record.agentReach) ?? null,
    threadId: nullableString(record.threadId),
    answersIn: nullableString(record.answersIn),
    followsRequestId: nullableString(record.followsRequestId),
    whileWorking: record.whileWorking === 'steer' || record.whileWorking === 'queue' ? record.whileWorking : null,
    queued: record.queued === true,
    generation: integer(record.generation),
    claimedAt: nullableString(record.claimedAt),
    draft: typeof record.draft === 'string' && isSafeMessageText(record.draft) ? record.draft : null,
    steps: parseSteps(record.steps),
    stepCount: integer(record.stepCount),
  }
}

export async function continueConversation(conversationId: string) {
  await callOp('conversation_continue', { conversationId })
}

export async function retryReplyRequest(requestId: string) {
  await callOp('reply_retry', { requestId })
}

/** C2.35: stop every agent at work in a conversation and its threads. */
export async function stopAllReplies(conversationId: string) {
  await callOp('reply_stop_all', { conversationId })
}

/** Stop an agent's work on a request (and its follow-ups queued behind it). */
export async function stopReplyRequest(requestId: string) {
  await callOp('reply_stop', { requestId })
}

export async function getConversationTimeline(
  conversationId: string,
  cursor?: string,
  limit = 50,
  includeArchived = false,
) {
  const parameters = new URLSearchParams({ limit: String(limit) })
  if (cursor) parameters.set('cursor', cursor)
  if (includeArchived) parameters.set('includeArchived', 'true')
  return normalizeTimelinePage(
    await requestJson<unknown>(
      `/api/v1/conversations/${encodeURIComponent(conversationId)}/timeline?${parameters}`,
    ),
  )
}

export async function sendConversationMessage(input: {
  conversationId: string
  kind: ConversationKind
  content: MessageContentV1
  idempotencyKey: string
  attachments?: FileAttachment[]
  /** External links sent with it (AWD-339). */
  links?: ComposerLink[]
  /** The message in this conversation it replies to. */
  replyTo?: { messageId: string }
  /** With an agent at work here: whether it takes this in now or does it next. */
  whileWorking?: WhileWorking
}) {
  return timed('message_send', (async () => {
    const sent = await callOp(
      'message_send',
      {
        conversationId: input.conversationId,
        content: input.content,
        // Left out when there are none.
        ...(input.attachments?.length ? { attachmentIds: input.attachments.map((file) => file.id) } : {}),
        ...(input.links?.length ? { links: linksToSend(input.links) } : {}),
        ...(input.replyTo ? { replyToMessageId: input.replyTo.messageId } : {}),
        ...(input.whileWorking ? { whileWorking: input.whileWorking } : {}),
      },
      { requestId: input.idempotencyKey },
    )
    // The timeline's own reading of it, shown at once before any refetch.
    const entry = await getConversationMessage(input.conversationId, sent.messageId)
    return { conversationId: input.conversationId, entry }
  })())
}

/** The entry a send returns, when it's for this conversation: shown at once, before any refetch. */
export function sentEntryFrom(response: unknown, conversationId: string): ConversationTimelineEntry | null {
  const root = asRecord(response)
  if (typeof root.conversationId === 'string' && root.conversationId !== conversationId) return null
  const entry = normalizeTimelineEntry(root.entry)
  return entry?.message ? entry : null
}

function messagePath(conversationId: string, messageId: string) {
  return `/api/v1/conversations/${encodeURIComponent(conversationId)}/messages/${encodeURIComponent(messageId)}`
}

/** The entry a message edit or removal returns, checked against the conversation and message asked for. */
function changedEntry(value: unknown, conversationId: string, messageId: string) {
  const root = asRecord(value)
  const entry = normalizeTimelineEntry(root.entry)
  if (
    (typeof root.conversationId === 'string' && root.conversationId !== conversationId) ||
    !entry?.message ||
    entry.message.id !== messageId
  ) {
    throw new Error('The changed message came back malformed. Refresh to see it.')
  }
  return entry
}

/** Edit your own message. The old text stays in its history. */
export async function editConversationMessage(input: {
  conversationId: string
  messageId: string
  content: MessageContentV1
  expectedRevision: number
  idempotencyKey: string
}) {
  const saved = await callOp(
    'message_update',
    { messageId: input.messageId, content: input.content, expectedRevision: input.expectedRevision },
    { requestId: input.idempotencyKey },
  )
  return {
    entry: await getConversationMessage(input.conversationId, input.messageId),
    changed: saved.changed,
  }
}

/** Remove a message for everyone. Its text and earlier versions are deleted. */
export async function removeConversationMessage(input: { conversationId: string; messageId: string }) {
  const removed = await callOp('message_delete', { messageId: input.messageId }, { requestId: newRequestId() })
  return {
    entry: await getConversationMessage(input.conversationId, input.messageId),
    alreadyRemoved: removed.alreadyRemoved,
  }
}

/**
 * Put your reaction on a message, or take it away. It states the result
 * rather than toggling, so a retry is safe. Returns every reaction on the
 * message now.
 */
export async function setMessageReaction(input: {
  conversationId: string
  messageId: string
  name: string
  reacted: boolean
}) {
  if (!REACTION_NAME.test(input.name)) throw new Error('That reaction isn’t one of the choices.')
  const root = asRecord(
    await callOp('message_react', { messageId: input.messageId, emoji: input.name, reacted: input.reacted }, { requestId: newRequestId() }),
  )
  if (root.conversationId !== input.conversationId || root.messageId !== input.messageId) {
    throw new Error('The reaction came back for a different message. Refresh to see it.')
  }
  // The operation answers in its agent-facing shape; the timeline's own
  // reading carries what the web shows (images, who reacted).
  const entry = await getConversationMessage(input.conversationId, input.messageId)
  return { changed: root.changed !== false, reactions: entry.message?.reactions ?? normalizeReactions(root.reactions) }
}

/** One timeline entry as it is now, for refreshing a message on an older page. */
export async function getConversationMessage(conversationId: string, messageId: string) {
  return changedEntry(
    await requestJson<unknown>(messagePath(conversationId, messageId)),
    conversationId,
    messageId,
  )
}

function normalizeRevision(value: unknown): MessageRevision | null {
  const record = asRecord(value)
  const writtenBy = normalizeConversationActor(record.writtenBy)
  if (!Number.isSafeInteger(record.revision) || !writtenBy) return null
  const redacted = record.redacted === true
  const content = redacted ? null : parseMessageContent(record.content)
  const plainText =
    !redacted && typeof record.plainText === 'string' && isSafeMessageText(record.plainText)
      ? record.plainText
      : null
  return {
    revision: record.revision as number,
    // A version whose text didn't parse shows as redacted rather than as raw data.
    content,
    plainText: content ? plainText : null,
    writtenBy,
    writtenAt: string(record.writtenAt),
    via: typeof record.via === 'string' ? record.via.slice(0, 80) : null,
    redacted: redacted || !content,
  }
}

/** Every version of a message, oldest first. */
export async function getMessageRevisions(
  conversationId: string,
  messageId: string,
): Promise<MessageRevisions> {
  const root = asRecord(await requestJson<unknown>(`${messagePath(conversationId, messageId)}/revisions`))
  if (typeof root.messageId === 'string' && root.messageId !== messageId) {
    throw new Error('The message history came back for a different message.')
  }
  const removed = root.removed === true
  return {
    messageId,
    revision: Math.max(1, integer(root.revision, 1)),
    removed,
    revisions: Array.isArray(root.revisions)
      ? root.revisions
          .map(normalizeRevision)
          .filter((revision): revision is MessageRevision => revision !== null)
          // A removed message's versions never show text, whatever came back.
          .map((revision) => (removed ? { ...revision, content: null, plainText: null, redacted: true } : revision))
          .sort((left, right) => left.revision - right.revision)
      : [],
  }
}

/** Starts a thread. Without a name it goes by its first message until someone names it. */
export async function createThread(input: {
  channelId: string
  name?: string
  originMessageId?: string
  idempotencyKey: string
}) {
  const thread = await callOp(
    'thread_start',
    {
      conversationId: input.channelId,
      ...(input.name ? { name: input.name } : {}),
      ...(input.originMessageId ? { fromMessageId: input.originMessageId } : {}),
    },
    { requestId: input.idempotencyKey },
  )
  return { id: thread.id, name: thread.name || (input.name ?? '') }
}

export async function archiveConversation(input: {
  conversationId: string
  kind: 'channel' | 'thread'
  expectedVersion: number
}) {
  return callOp('conversation_update', { conversationId: input.conversationId, archived: true }, { expectedVersion: input.expectedVersion })
}

/** Undo an archive. `expectedVersion` is the version the archive returned. */
export async function restoreConversation(input: {
  conversationId: string
  kind: 'channel' | 'thread'
  expectedVersion: number
}) {
  return callOp('conversation_update', { conversationId: input.conversationId, archived: false }, { expectedVersion: input.expectedVersion })
}

/** The version a conversation has after an archive or restore, from its response. */
export function conversationVersionFrom(response: unknown, fallback: number) {
  const version = response && typeof response === 'object' ? (response as { version?: unknown }).version : undefined
  return typeof version === 'number' ? version : fallback
}

/** Make `messageId` and everything after it unread for you again (never marks anything read). */
export async function markConversationUnread(input: { conversationId: string; messageId: string | null }) {
  return callOp('conversation_mark_read', {
    conversationId: input.conversationId,
    unread: true,
    ...(input.messageId ? { fromMessageId: input.messageId } : {}),
  })
}

export async function searchMentionableActors(
  projectId: string,
  query: string,
): Promise<MentionSearchPage> {
  const parameters = new URLSearchParams({ q: query, limit: '20' })
  const root = asRecord(
    await requestJson<unknown>(
      `/api/v1/projects/${encodeURIComponent(projectId)}/mentionable-actors?${parameters}`,
    ),
  )
  return {
    actors: Array.isArray(root.actors)
      ? root.actors
          .map(normalizeConversationActor)
          .filter((actor): actor is ConversationActor => actor !== null)
      : [],
    nextCursor: nullableString(root.nextCursor),
  }
}

export async function updateThread(
  threadId: string,
  patch: { name?: string; status?: string; outcome?: string; clearOutcome?: boolean },
) {
  return callOp('thread_update', { threadId, ...patch })
}
