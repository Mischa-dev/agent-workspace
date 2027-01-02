import type { RequestView } from '../api/generated/operations'
import type { LiveStep } from './liveReplies'

export type MessageTextNode = {
  type: 'text'
  text: string
}

export type MessageMentionNode = {
  type: 'mention'
  actorId: string
}

export type MessageWorkItemReferenceNode = {
  type: 'work_item_ref'
  workItemId: string
}

export type MessageNode =
  | MessageTextNode
  | MessageMentionNode
  | MessageWorkItemReferenceNode

export type MessageContentV1 = {
  version: 1
  nodes: MessageNode[]
}

export type ConversationActor = {
  id: string
  kind: 'human' | 'external_agent' | 'execution_worker' | 'integration' | 'system'
  displayName: string
  handle: string
  avatarUrl: string | null
}

export type ConversationMessage = {
  id: string
  author: ConversationActor
  content: MessageContentV1
  plainText: string
  mentionedActors: ConversationActor[]
  referencedWorkItems: ConversationWorkItemChip[]
  createdAt: string
  /** The connected app a person sent this through, such as Claude Code. */
  via: string | null
  /** 1 until the message is edited; each edit adds one. */
  revision: number
  editedAt: string | null
  /** Set once the message is removed. Its content and text are then empty. */
  removed: MessageRemoval | null
  /** Emoji reactions in the order first added. Always empty once removed. */
  reactions?: MessageReaction[]
  /** Files sent with it, as the server sent them: read with normalizeFiles. None once removed. */
  attachments?: unknown[]
  /** External links sent with it (AWD-339): read with normalizeLinks. None once removed. */
  links?: unknown[]
  /** Pages it links to, once fetched and not hidden: read with normalizeLinkPreviews. */
  linkPreviews?: unknown[]
  /** A forward: the message it quotes, as you may see it now (a ForwardedMessage, read by ForwardedQuote). */
  forwarded?: unknown
  /** A reply: the message in this conversation it answers, as you may see it now (read by ReplyQuote). */
  replyTo?: unknown
  /** You saved this for later. */
  saved?: SavedMark | null
  /** What it was made into (C2.20): kinds and ids, read live with your access. */
  madeInto?: MadeIntoThing[]
  /**
   * A working note (AWD-220): kept and readable like any message, but it made
   * nothing unread and told only who it addresses. Shown folded.
   */
  note?: boolean
  /** An agent's interim message while it works on a reply (AWD-338), shown folded with the rest of its work. */
  interim?: boolean
  /** The work behind it, when it answers a request to an agent (AWD-350). */
  work?: AnswerWork | null
}

/** How long an agent worked on an answer, and in how many steps; `reply_work_get` has the steps. */
export type AnswerWork = { requestId: string; steps: number; seconds: number }

/** A question or approval raised in a conversation, as its reader sees it. */
export type ConversationRequest = RequestView & {
  mayAnswer: boolean
  raiser?: ConversationActor | null
  answerer?: ConversationActor | null
}

export type MadeIntoThing = { kind: string; id: string }

/** The message a reply you're writing answers, shown above the message box. */
export type ReplyTarget = {
  messageId: string
  authorName: string
  /** Its text, for the preview above the box. */
  text: string
}

/** The original of a forwarded message. Only `available` is set when you can't see it. */
export type ForwardedMessage = {
  messageId: string
  /** You can see the original now: the quote is live and links to it. */
  available: boolean
  /** Its forwarder shared the text (AWD-323): without `available`, the quote is their copy, with no link. */
  shared: boolean
  removed: boolean
  authorName: string | null
  place: string | null
  text: string | null
  createdAt: string | null
  href: string | null
}

export type SavedMark = {
  id: string
  remindAt: string | null
}

/** One emoji on a message: how many reacted, whether you did, and the first 20 who did. */
export type MessageReaction = {
  emoji: string
  /** The name the server uses for it, such as `eyes`. */
  name: string
  count: number
  byViewer: boolean
  actors: ConversationActor[]
  /** A workspace's own emoji (C2.19): shown by its image, even once retired. */
  customEmojiId?: string
  imageUrl?: string
}

export type MessageRemoval = {
  removedAt: string
  /** Null until the server confirms who removed it (a live removal seen before the refetch). */
  removedBy: ConversationActor | null
  via: string | null
}

/** One version of a message, as the history shows it. */
export type MessageRevision = {
  revision: number
  /** Null once the message was removed: every version's text is deleted. */
  content: MessageContentV1 | null
  plainText: string | null
  writtenBy: ConversationActor
  writtenAt: string
  via: string | null
  redacted: boolean
}

export type MessageRevisions = {
  messageId: string
  revision: number
  removed: boolean
  revisions: MessageRevision[]
}

export type ConversationWorkItemReference = {
  id: string
  key: string
  title: string
  statusCategory: string
  archivedAt: string | null
  href: string
}

/**
 * A task chip in a message or thread. The server leaves out the title and
 * status for a reader who can't see tasks in its project; show the key then.
 */
export type ConversationWorkItemChip = Omit<ConversationWorkItemReference, 'title' | 'statusCategory'> & {
  title?: string
  statusCategory?: string
}

export type ConversationWorkerEvent = {
  id: string
  agentRunId: string
  kind: string
  summary: string
  createdAt: string
}

export type ConversationTimelineEntry = {
  id: string
  sequence: number
  kind: 'message' | 'worker_event' | 'system'
  createdAt: string
  message: ConversationMessage | null
  workerEvent: ConversationWorkerEvent | null
  /** What a system entry says (C2.20); none for the older bare ones. */
  system?: ConversationSystemEvent | null
}

/** Someone made a thing from a message here; its title is read with the reader's access. */
export type ConversationSystemEvent = {
  type: 'made_into'
  actorId: string
  actorName: string | null
  thingKind: string
  thingId: string
  messageId?: string
}

export type ConversationKind = 'channel' | 'thread' | 'dm' | 'group'

export type ConversationTimelinePage = {
  conversation: {
    id: string
    projectId: string
    kind: ConversationKind
    parentChannelId: string | null
    originMessageId: string | null
    name: string
    archivedAt: string | null
    version: number
    /** A private channel, or a thread in one: only its members see it (C2.6). */
    private?: boolean
    /** A working channel, or a thread in one: what's said here is a working note by default. */
    workingNotes?: boolean
    /** Threads: where it stands, such as Open or Decided. */
    threadStatus: string | null
    threadOutcome: string | null
    /** Threads: the kind of conversation it lives under. */
    parentKind: ConversationKind | null
  }
  linkedWorkItems: ConversationWorkItemChip[]
  entries: ConversationTimelineEntry[]
  nextCursor: string | null
  highestSequence: number
  readState: {
    highestSeenSequence: number
    version: number
  }
  capabilities: ConversationCapabilities
  /** Which agents have been asked to answer, and how it's going. A thread also
   * lists the channel tags answered in it. */
  replyRequests: ReplyRequest[]
  /** Who heard the latest messages that name nobody and said nothing about them so far. */
  heard: HeardAgent[]
  /** Questions and approvals raised here: the open ones and the latest settled. */
  requests: ConversationRequest[]
  /** Groups: agent messages left before a person has to say Continue. */
  agentTurnsRemaining: number | null
}

export type ConversationCapabilities = {
  view: boolean
  sendMessage: boolean
  archive: boolean
  /** Bring it back from the archive: it's archived, and a thread's channel isn't. */
  restore: boolean
  markSeen: boolean
  /** Edit your own messages here (the same right as sending). */
  editMessages: boolean
  /** Remove your own messages, also once the conversation is archived. */
  removeOwnMessages: boolean
  /** Remove anyone's message (project owners and admins). */
  removeAnyMessage: boolean
}

export type ReplyRequestStatus =
  | 'pending'
  | 'claimed'
  | 'replied'
  | 'passed'
  | 'released'
  | 'expired'
  | 'cancelled'
  /** A tag asked for a run that never started; `reason` says why. */
  | 'not_started'

/** An agent that heard a message that names nobody: still reading it, or with nothing to add. */
export type HeardAgent = {
  messageId: string
  agentId: string
  name: string
  state: 'reading' | 'quiet'
  /** Why, in its own words. */
  reason: string | null
}

export type ReplyRequest = {
  id: string
  messageId: string
  agent: ConversationActor
  required: boolean
  /** Why it was asked: `joins_in` when it names nobody and everyone heard it. */
  because?: string | null
  status: ReplyRequestStatus
  reason: string | null
  /** What the agent says it is doing, while it holds the claim. */
  progress?: string | null
  progressAt?: string | null
  updatedAt: string
  agentLastSeenAt: string | null
  /** While it waits: whether the agent can pick it up at all. */
  agentReach?: AgentReachKey | null
  /** The thread under a channel message, once the agent picks it up. */
  threadId?: string | null
  /** Where its work shows and its answer goes: the channel, or that thread once it is in use. */
  answersIn?: string | null
  /** A follow-up queued behind the request the agent is working on. */
  followsRequestId?: string | null
  /** Still waiting past the time to pick it up: nobody has. */
  unresponsiveAt?: string | null
  /** What a follow-up asks of the work going on: take it in now, or do it next. */
  whileWorking?: WhileWorking | null
  /** Waiting its turn: the agent hasn't been told yet. */
  queued?: boolean
  /** Which claim this is; each time an agent takes it up is a new one. */
  generation?: number
  claimedAt?: string | null
  /** While it works: the answer so far, and the steps behind it (without their details). */
  draft?: string | null
  steps?: LiveStep[]
  stepCount?: number
}

/** How an agent can be reached: see `AgentReach`. */
export type AgentReachKey = 'online' | 'asleep' | 'offline' | 'never_connected' | 'off'

/** How a message sent while an agent works reaches it. */
export type WhileWorking = 'steer' | 'queue'

export type MentionSearchPage = {
  actors: ConversationActor[]
  nextCursor: string | null
}

export type SidebarThread = {
  id: string
  parentChannelId: string
  originMessageId: string | null
  name: string
  archivedAt: string | null
  parentArchivedAt: string | null
  highestSequence: number
  highestSeenSequence: number
  attention:
    | 'response_required'
    | 'active'
    | 'failed'
    | 'completed'
    | 'unread'
    | 'settled'
  attentionLabel: string
}

export type SidebarChannel = {
  id: string
  name: string
  archivedAt: string | null
  /** Only its members see it (C2.6). */
  private?: boolean
  highestSequence: number
  highestSeenSequence: number
  unread: boolean
  /** Others' unread messages, at most 99 (C2.3). */
  unreadMessages: number
  /** Unread mentions of you; a channel shows only this number. */
  mentions: number
  /** Set to tell you nothing: still unread, but never bold or counted. */
  muted: boolean
  threads: SidebarThread[]
  hasMoreThreads: boolean
  /** Threads under the channel that the sidebar leaves out; with threads.length, the exact count. Always set by the API. */
  hiddenThreadCount?: number
}

export type ProjectConversationSidebar = {
  projectId: string
  channels: SidebarChannel[]
  capabilities: {
    createChannel: boolean
  }
}

/** A thread as it appears on a conversation's thread board. */
export type ThreadSummary = {
  id: string
  name: string
  status: string
  outcome: string | null
  originMessageId: string | null
  messageCount: number
  unread: boolean
  archived: boolean
  lastActivityAt: string
  statusChangedAt: string | null
  /** Up to three who replied, the latest first. */
  participants: ThreadParticipant[]
}

export type ThreadParticipant = { id: string; kind: string; displayName: string }
