import { useQuery } from '@tanstack/react-query'

import { requestJson } from '../api/client'

/** Under the inbox's own key, so anything that refreshes the inbox refreshes this too. */
export const inboxSummaryKey = ['inbox', 'summary'] as const

type InboxSummary = { needsYouConversations?: unknown }

/** "1 needs you", "3 need you". */
export const needYou = (count: number) => `${count} ${count === 1 ? 'needs' : 'need'} you`

/**
 * What needs you: the one number every badge shows, so the tab title, the
 * app badge, the Home tile, the Inbox row and the phone's bar agree (C2.4):
 * the places with something that asks something of you, each counted once,
 * as the server counts them. Null until it loads.
 */
export function useNeedsYouBadge(): number | null {
  const { data } = useQuery({
    queryKey: inboxSummaryKey,
    queryFn: () => requestJson<InboxSummary>('/api/v1/inbox/summary'),
    staleTime: 30_000,
  })
  return data ? Number(data.needsYouConversations) || 0 : null
}
