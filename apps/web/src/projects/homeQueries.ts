import { useEffect } from 'react'
import { queryOptions, useQueryClient } from '@tanstack/react-query'

import { isApiError, isUnavailable } from '../api/errors'
import { inboxQuery } from '../inbox/api'
import { listUsage, usageKeys } from '../settings/account/usageApi'
import { getMyWork, viewKeys } from '../views/api'
import { getHome, homeKeys } from './homeApi'

/**
 * A background refresh can fail while the query still has the last answer.
 * Keep it for a network or temporary server failure, never for a refusal.
 */
export function useHomeData<T>({ data, error }: { data?: T; error: unknown }) {
  const client = useQueryClient()
  const available = !error || error instanceof TypeError ||
    (isApiError(error) && !isUnavailable(error) && (error.status === 429 || error.status >= 500))
  useEffect(() => {
    if (available || !data) return
    // A failed retry after a refusal would otherwise reveal the old answer.
    // Drop only that exact answer and error, never a newer read or another workspace's.
    const refused = client.getQueryCache().getAll().find(({ state }) => state.error === error && state.data === data)
    refused?.setState({ data: undefined, dataUpdatedAt: 0 })
  }, [available, client, data, error])
  return available ? data : undefined
}

/** What Home reads, once each: its sections draw from these, and `app/Ahead.tsx` reads them before Home is opened. */
export const homeQueries = {
  needsYou: inboxQuery('unread', 'all'),
  working: queryOptions({ queryKey: homeKeys.summary, queryFn: getHome, refetchInterval: 30_000 }),
  capacity: queryOptions({ queryKey: usageKeys.list, queryFn: listUsage, refetchInterval: 60_000 }),
  tasks: queryOptions({ queryKey: viewKeys.myWork, queryFn: getMyWork }),
}
