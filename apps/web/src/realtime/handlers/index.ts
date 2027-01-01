import type { QueryClient } from '@tanstack/react-query'

import { opPrefix, type OpOutput } from '../../api/ops'
import { queryKeys } from '../../api/queryKeys'
import type { ConversationTimelinePage } from '../../conversations/types'
import type { ConversationShape, HandlerContext, Touch } from './touches'

export type { Touch } from './touches'

// The table of what each event makes stale is in ./table, loaded when the
// connection opens rather than with the first paint: invalidations wait a
// moment anyway (useRealtimeConnection.ts).

/**
 * Events whose own module refreshes exactly what they change: documents
 * (liveDocuments.ts, loaded with the first) and module switches
 * (moduleSwitches.ts).
 */
export const SELF_HANDLED: ReadonlySet<string> = new Set([
  'whiteboard.scene_changed',
  'page.content_saved',
  'page.discussion_changed',
  'collection.updated',
  'dashboard.updated',
  'sheet.updated',
  'sheet.ranges_changed',
  'sheet.charts_changed',
  'space.modules_changed',
])

/**
 * After a fresh start or a gap too wide to replay, the signed-in
 * person's lists and spaces refetch.
 */
export const RECONNECT: readonly Touch[] = [
  { id: 'reconnect:projects', filters: { queryKey: queryKeys.projects } },
  { id: 'reconnect:direct', filters: { queryKey: queryKeys.direct } },
  { id: 'reconnect:spaces', filters: { predicate: (query) => query.queryKey[0] === queryKeys.project('')[0] } },
  { id: 'reconnect:inbox', filters: { queryKey: queryKeys.inbox } },
]

/**
 * A resume replays durable events, but draft words and steps only travel
 * live. A writer can go quiet while disconnected. Refresh only the reads
 * showing unfinished work, even when the log did not move.
 */
export function refreshUnfinishedAnswers(client: QueryClient) {
  const timeline = queryKeys.timeline('', '')
  const steps = queryKeys.replyWorkLive(null, '', 0, 0)
  const working = opPrefix('working_list')
  const watching = opPrefix('reply_work_get')
  void client.invalidateQueries({
    predicate: ({ queryKey: key, state: { data } }) => {
      if (key[0] === timeline[0] && key[2] === timeline[2] && key[4] === timeline[4]) {
        return (data as ConversationTimelinePage | undefined)?.replyRequests?.some((request) => request.status === 'claimed') ?? false
      }
      if (key[0] === working[0] && key[2] === working[2]) return Boolean((data as OpOutput<'working_list'> | undefined)?.answers?.length)
      if (key[0] === steps[0] || (key[0] === watching[0] && key[2] === watching[2])) return (data as OpOutput<'reply_work_get'> | undefined)?.status === 'claimed'
      return false
    },
  })
}

/** What handlers may read from the cache: a conversation's kind, from any of its cached timelines. */
export function cacheContext(queryClient: QueryClient): HandlerContext {
  return {
    conversation: (projectId, conversationId) => {
      for (const [, data] of queryClient.getQueriesData<{ conversation?: Partial<ConversationShape> }>({
        queryKey: queryKeys.conversation(projectId, conversationId),
      })) {
        const kind = data?.conversation?.kind
        if (typeof kind === 'string') return { kind, parentKind: data?.conversation?.parentKind ?? null }
      }
      return null
    },
  }
}
