import { useEffect } from 'react'
import { useQueryClient } from '@tanstack/react-query'

import { enqueueProjectNavigationUpdate } from './navigationQueue'
import type { ProjectLocation, ProjectNavigation } from './types'

function locationKey(location: ProjectLocation) {
  if (location.kind === 'thread' || location.kind === 'channel') return `${location.kind}:${location.conversationId}`
  if (location.kind === 'page') return `page:${location.pageId}`
  return location.kind
}

/**
 * Remembers where the person is in a project, so it opens there next time.
 * Only a convenience: when it can't be saved (offline, or another tab was
 * quicker) nothing is said, and the next page saves its own place.
 */
export function useRememberProjectLocation(
  projectId: string,
  location: ProjectLocation,
  enabled: boolean,
  navigation?: ProjectNavigation,
  filters?: Record<string, unknown>,
) {
  const queryClient = useQueryClient()
  const desiredLocationKey = locationKey(location)
  const filtersKey = JSON.stringify(filters ?? null)

  useEffect(() => {
    if (!enabled || !projectId) return
    enqueueProjectNavigationUpdate(queryClient, {
      projectId,
      location,
      expectedVersion: navigation?.version ?? 0,
      navigation,
      filters,
    }).catch(() => undefined)
    // `desiredLocationKey` makes this effect stable across equivalent object values.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [desiredLocationKey, enabled, filtersKey, projectId, queryClient])
}
