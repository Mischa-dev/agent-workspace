import { useEffect } from 'react'
import { useQueryClient } from '@tanstack/react-query'

import { usePrefetchTimeline } from '../conversations/prefetchTimeline'
import { workingQuery } from '../conversations/working'
import { useDirectOverview } from '../direct/api'
import { homeQueries } from '../projects/homeQueries'
import { workspaceProjectsQuery } from '../projects/hooks'
import { workspaceHref } from './href'
import { canReadAhead, warmLinks, warmPage } from './warm'
import { useWorkspace } from './workspace'

/** The chats someone is most likely to open next: enough to cover a glance down the list. */
const TOP_CHATS = 5
/** How long after a page opens the rest waits, so it never slows that page down. */
const SETTLE_MS = 1_500
/** Home read less than this long ago isn't read again. */
const HOME_FRESH_MS = 60_000

/**
 * Reads what is likely to be opened next while nothing else is happening:
 * the page behind a link you point at, the latest few direct messages, and
 * Home. What it reads is kept like anything a page read, so live changes
 * reach it and the page shows it at once and freshens it from there.
 */
export default function Ahead() {
  const queryClient = useQueryClient()
  const workspace = useWorkspace()
  const direct = useDirectOverview().data
  const prefetchTimeline = usePrefetchTimeline()

  useEffect(warmLinks, [])

  // Newest first, as the server lists them; joined so a new message elsewhere starts nothing.
  const projectId = direct?.projectId ?? ''
  const chats = direct?.conversations.slice(0, TOP_CHATS).map((conversation) => conversation.id).join(' ') ?? ''
  useEffect(() => {
    const timer = window.setTimeout(() => {
      if (!canReadAhead()) return
      for (const id of chats.split(' ').filter(Boolean)) prefetchTimeline(projectId, id)
    }, SETTLE_MS)
    return () => window.clearTimeout(timer)
  }, [chats, prefetchTimeline, projectId])

  const slug = workspace?.slug
  const workspaceId = workspace?.id ?? null
  useEffect(() => {
    if (!slug) return
    let current = true
    const timer = window.setTimeout(() => {
      const readAt = queryClient.getQueryState(homeQueries.working.queryKey)?.dataUpdatedAt ?? 0
      if (Date.now() - readAt < HOME_FRESH_MS) return
      // Its reads come back together; each query below is handed its own.
      void warmPage(workspaceHref(slug)).then((opened) => {
        if (!opened || !current || !canReadAhead()) return
        const once = { staleTime: HOME_FRESH_MS, retry: false }
        void queryClient.prefetchInfiniteQuery({ ...homeQueries.needsYou, ...once })
        void queryClient.prefetchQuery({ ...homeQueries.working, ...once })
        void queryClient.prefetchQuery({ ...workingQuery(workspaceId), ...once })
        void queryClient.prefetchQuery({ ...homeQueries.capacity, ...once })
        void queryClient.prefetchQuery({ ...homeQueries.tasks, ...once })
        void queryClient.prefetchQuery({ ...workspaceProjectsQuery(workspaceId), ...once })
      })
    }, SETTLE_MS)
    return () => {
      current = false
      window.clearTimeout(timer)
    }
  }, [queryClient, slug, workspaceId])

  return null
}
