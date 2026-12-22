import { queryOptions } from '@tanstack/react-query'

import { inboxQuery } from '../inbox/api'
import { listUsage, usageKeys } from '../settings/account/usageApi'
import { getMyWork, viewKeys } from '../views/api'
import { getHome, homeKeys } from './homeApi'

/** What Home reads, once each: its sections draw from these, and `app/Ahead.tsx` reads them before Home is opened. */
export const homeQueries = {
  needsYou: inboxQuery('unread', 'all'),
  working: queryOptions({ queryKey: homeKeys.summary, queryFn: getHome, refetchInterval: 30_000 }),
  capacity: queryOptions({ queryKey: usageKeys.list, queryFn: listUsage, refetchInterval: 60_000 }),
  tasks: queryOptions({ queryKey: viewKeys.myWork, queryFn: getMyWork }),
}
