import { useQuery } from '@tanstack/react-query'

import { queryKeys } from '../api/queryKeys'
import { parseTaskKey } from '../shell/shortcuts'
import { useProjectByKey } from '../shell/useProjectByKey'
import { searchWorkItemReferences } from './api'

/** Only resolve an unambiguous key. The full page lets the reader choose between spaces. */
export function useTaskByKey(key: string, chosenId?: string | null) {
  const parsed = parseTaskKey(key)
  const byKey = useProjectByKey(parsed?.projectKey ?? null, chosenId)
  const { project } = byKey
  const lookup = useQuery({
    queryKey: queryKeys.taskKey(project?.id ?? '', parsed?.key ?? ''),
    queryFn: async () => {
      if (!project || !parsed) return null
      const matches = await searchWorkItemReferences(project.id, parsed.key)
      return matches.find((match) => match.key.toUpperCase() === parsed.key) ?? null
    },
    enabled: Boolean(project && parsed),
    retry: false,
  })
  const loading = Boolean(parsed) && (byKey.pending || (Boolean(project) && lookup.isPending))
  return { parsed, byKey, project, lookup, loading }
}
