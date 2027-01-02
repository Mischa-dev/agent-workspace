import type { InvalidateQueryFilters } from '@tanstack/react-query'

import { isThingKey, isThingReferencesKey, queryKeys } from '../../api/queryKeys'
import { threadsRootKey } from '../../conversations/threadModel'
import { fileKeys } from '../../files/keys'
import { field, uuid, type RealtimeEnvelope } from '../realtimeModel'

/**
 * One set of cached queries an event makes stale (W1.3). The connection
 * refetches each once per burst: two touches with the same id are one.
 */
export type Touch = { id: string; filters: InvalidateQueryFilters }

/** A conversation's kind as the cache knows it, or null where nothing of it is cached. */
export type ConversationShape = { kind: string; parentKind: string | null }

/** What a handler may read besides the event: what the cache already holds. */
export type HandlerContext = {
  conversation: (projectId: string, conversationId: string) => ConversationShape | null
}

/** What one event type makes stale. Only what the event names, never a whole project. */
export type Handler = (event: RealtimeEnvelope, context: HandlerContext) => Touch[]

/** Thing kinds whose id is a conversation's (see modules/channels.json and messages.json). */
const CONVERSATION_THINGS = ['thread', 'channel', 'conversation']

/** An id from the event's payload, in either spelling. */
export function payloadId(event: RealtimeEnvelope, camel: string, snake: string): string | null {
  return uuid(field(event.payload, camel, snake))
}

/** Everything cached about one conversation: its details, timelines, revisions. */
export const conversation = (projectId: string, conversationId: string): Touch => ({
  id: `conversation:${projectId}:${conversationId}`,
  filters: { queryKey: queryKeys.conversation(projectId, conversationId) },
})

/** How a group's agents join in (its room settings, and whether a round is going). */
export const room = (conversationId: string): Touch => ({
  id: `room:${conversationId}`,
  filters: {
    predicate: (query) => {
      const [scope, , op, input] = query.queryKey
      return scope === 'op' && op === 'conversation_room_get' && (input as { conversation?: unknown } | undefined)?.conversation === conversationId
    },
  },
})

/** A thread, channel or conversation embedded in a page as a card. */
export const conversationThing = (conversationId: string): Touch => ({
  id: `thing:conversation:${conversationId}`,
  filters: {
    predicate: (query) =>
      CONVERSATION_THINGS.some((kind) => isThingKey(query.queryKey, kind, conversationId)) ||
      // A comment or a resolved thread changes the open things' discussion
      // summaries (cell marks, thread counts) and the followed-threads list
      // (order, unread, status); only mounted ones refetch.
      (query.queryKey[0] === 'op' &&
        (query.queryKey[2] === 'comment_list' || query.queryKey[2] === 'thread_followed_list') &&
        query.getObserversCount() > 0),
  },
})

/** One thing embedded as a card or chip. */
export const thing = (kind: string, id: string): Touch => ({
  id: `thing:${kind}:${id}`,
  filters: { predicate: (query) => isThingKey(query.queryKey, kind, id) },
})

/** The task link lists showing a link sent with this message (a task holds its comments' links). */
export const linksOfMessage = (messageId: string): Touch => ({
  id: `links:message:${messageId}`,
  filters: {
    predicate: (query) => {
      const [scope, part, kind] = query.queryKey
      if (scope !== fileKeys.all[0] || part !== 'links' || kind !== 'task') return false
      const links = query.state.data
      return Array.isArray(links) && links.some((link: { messageId?: unknown }) => link?.messageId === messageId)
    },
  },
})

/** "Referenced in" lists: a message, comment or description may have added or dropped a link. */
export const references: Touch = { id: 'references', filters: { predicate: (query) => isThingReferencesKey(query.queryKey) } }

/** A project's channel and thread list, with unread marks. */
export const sidebar = (projectId: string): Touch => ({
  id: `sidebar:${projectId}`,
  filters: { queryKey: queryKeys.conversationSidebarRoot(projectId) },
})

/** A project's thread boards (names, reply counts, status). */
export const threads = (projectId: string): Touch => ({
  id: `threads:${projectId}`,
  filters: { queryKey: threadsRootKey(projectId) },
})

/** The rail's projects, with their attention counts. */
export const rail: Touch = { id: 'rail', filters: { queryKey: queryKeys.projects } }

/** One project's own details (its name, role, attention), not what's under it. */
export const project = (projectId: string): Touch => ({
  id: `project:${projectId}`,
  filters: { queryKey: queryKeys.project(projectId), exact: true },
})

/** DMs and groups, the Messages overview: they live in a space the rail doesn't list. */
export const direct: Touch = { id: 'direct', filters: { queryKey: queryKeys.direct } }

/** The inbox, which reads names and previews live. */
export const inbox: Touch = { id: 'inbox', filters: { queryKey: queryKeys.inbox } }

/** Search results, which quote messages. */
export const search: Touch = { id: 'search', filters: { queryKey: queryKeys.searchAll } }

/** Tasks across projects (My work). */
export const myWork: Touch = { id: 'my-work', filters: { queryKey: queryKeys.myWork } }

/** An operation's answers, wherever they're cached (`op` keys name the operation third). */
export const opAnswers = (op: string): Touch => ({
  id: `op:${op}`,
  filters: { predicate: (query) => query.queryKey[0] === 'op' && query.queryKey[2] === op },
})

/**
 * An operation's answers from one workspace: those asked of it by name, and
 * those asked without one (the server picked, so it may have been this one).
 */
export const opAnswersIn = (op: string, workspaceId: string): Touch => ({
  id: `op:${op}:${workspaceId}`,
  filters: {
    predicate: (query) => query.queryKey[0] === 'op' && query.queryKey[2] === op && (query.queryKey[1] === workspaceId || query.queryKey[1] == null),
  },
})

/** Your sidebar sections (C2.9): they show unread and mentions for the conversations in them, wherever they live. */
export const sidebarSections: Touch = opAnswers('sidebar_list')

/** The daily brief ranks your tasks and what is in your inbox. */
export const dailyBrief: Touch = opAnswers('daily_brief_get')

/** What the tasks in review wait on: any change to a task, its pull request or what is live can change it. */
export const waitingTasks: Touch = opAnswers('task_waiting_list')

/** A dashboard tile over tasks counts them. */
export const dashboards: Touch = opAnswers('dashboard_get')

/**
 * The open project trees that hold a space: the tree of that space, and any
 * tree that lists it inside. Only those refetch when something in it changes.
 */
export function treesHolding(spaceId: string): Touch {
  return {
    id: `project-trees:${spaceId}`,
    filters: {
      queryKey: queryKeys.projectTrees,
      predicate: (query) => {
        if (query.queryKey[1] === spaceId) return true
        const data = query.state.data as { inside?: Array<{ id?: unknown }> } | undefined
        return Boolean(data?.inside?.some((row) => row.id === spaceId))
      },
    },
  }
}
