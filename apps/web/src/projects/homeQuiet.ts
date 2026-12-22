import { useInfiniteQuery, useQuery } from '@tanstack/react-query'

import { homeQueries } from './homeQueries'

/** Which Home sections loaded with nothing to show, so Home can say so in one line instead of four empty cards. */
export type QuietSections = { needsYou: boolean; working: boolean; capacity: boolean; tasks: boolean }

export function useQuietSections(): QuietSections {
  const inbox = useInfiniteQuery(homeQueries.needsYou)
  const home = useQuery(homeQueries.working)
  const usage = useQuery(homeQueries.capacity)
  const work = useQuery(homeQueries.tasks)
  return {
    needsYou: inbox.isSuccess && (inbox.data.pages[0]?.notifications.length ?? 0) === 0,
    working: home.isSuccess && home.data.working.length === 0 && home.data.queuedLaunches === 0,
    capacity: usage.isSuccess && usage.data.accounts.length === 0,
    tasks: work.isSuccess && work.data.claimed.items.length === 0 && work.data.assigned.items.length === 0,
  }
}
