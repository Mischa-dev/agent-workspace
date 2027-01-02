import { queryOptions } from '@tanstack/react-query'

import { isApiError, isUnavailable, previewQuery } from '../api/errors'
import { inboxQuery } from '../inbox/api'
import { listUsage, usageKeys } from '../settings/account/usageApi'
import { getMyWork, viewKeys } from '../views/api'
import { getHome, homeKeys } from './homeApi'

/**
 * A background refresh can fail while the query still has the last answer.
 * Keep it for a network or temporary server failure, never for a refusal.
 */
export function homeData<T>({ data, error }: { data?: T; error: unknown }) {
  const available = !error || error instanceof TypeError ||
    (isApiError(error) && !isUnavailable(error) && (error.status === 429 || error.status >= 500))
  return available ? data : undefined
}

/** What Home reads, once each: its sections draw from these, and `app/Ahead.tsx` reads them before Home is opened. */
export const homeQueries = {
  needsYou: inboxQuery('unread', 'all'),
  working: queryOptions({ ...previewQuery, queryKey: homeKeys.summary, queryFn: getHome, refetchInterval: 30_000 }),
  capacity: queryOptions({ ...previewQuery, queryKey: usageKeys.list, queryFn: listUsage, refetchInterval: 60_000 }),
  tasks: queryOptions({ ...previewQuery, queryKey: viewKeys.myWork, queryFn: getMyWork }),
}
