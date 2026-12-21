import { useQuery } from '@tanstack/react-query'

import { requestJson } from '../api/client'

/** Under the inbox's own key, so anything that refreshes the inbox refreshes this too. */
export const inboxSummaryKey = ['inbox', 'summary'] as const

type InboxSummary = { needsYouConversations?: unknown }

function useInboxSummary() {
  return useQuery({
    queryKey: inboxSummaryKey,
    queryFn: () => requestJson<InboxSummary>('/api/v1/inbox/summary'),
    staleTime: 30_000,
  })
}

function countOf(summary: ReturnType<typeof useInboxSummary>, field: keyof InboxSummary) {
  const count = summary.data?.[field]
  return typeof count === 'number' && count > 0 ? count : summary.isSuccess ? 0 : null
}

/**
 * What needs you: the one number every badge shows, so the tab title, the
 * app badge, the Home tile, the Inbox row and the phone's bar agree (C2.4):
 * the places with something that asks something of you, each counted once,
 * as the server counts them. Null until it loads.
 */
export function useNeedsYouBadge(): number | null {
  return countOf(useInboxSummary(), 'needsYouConversations')
}
