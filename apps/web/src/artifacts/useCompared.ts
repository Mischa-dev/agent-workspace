import { useQuery } from '@tanstack/react-query'

import { isApiError } from '../api/errors'
import { opQuery } from '../api/ops'
import type { Compared } from './compare'

/** The most of an artifact's designs one list holds. */
export const MOST_DESIGNS = 500

/** Gone, or not this reader's to open: the server answers both the same, and so does the page. */
export const outOfReach = (error: unknown) => isApiError(error) && (error.status === 403 || error.status === 404)

/** One of the two as the server lets this reader see it. */
export function useCompared({ artifactId, design }: Compared) {
  const detail = useQuery({
    ...opQuery('artifact_get', { artifactId, revision: design }),
    enabled: Boolean(artifactId),
    // Another design of the same artifact: its name stays while that is read.
    placeholderData: (before) => (before?.artifact.id === artifactId ? before : undefined),
  })
  const history = useQuery({ ...opQuery('artifact_history', { artifactId, limit: MOST_DESIGNS }), enabled: detail.isSuccess })
  // A refresh that failed leaves what is on screen running; losing the right to open it doesn't.
  const hidden = outOfReach(detail.error)
  const found = hidden ? null : (detail.data ?? null)
  const revisions = found ? (history.data?.revisions ?? []) : []
  const shown = design ?? found?.artifact.revision ?? null
  return { detail, found, revisions, shown, hidden }
}

export type ComparedRead = ReturnType<typeof useCompared>
