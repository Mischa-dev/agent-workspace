import { useQueryClient } from '@tanstack/react-query'

import { useOp } from '../api/ops'
import { memoryKeys } from '../memory/api'

/** Everything that shows whether a document is out of date, read again after someone says something about one. */
export function useReadDocAgain(spaceId: string, id: string) {
  const queryClient = useQueryClient()
  return () =>
    Promise.all([
      queryClient.invalidateQueries({ queryKey: memoryKeys.page(spaceId, id) }),
      queryClient.invalidateQueries({ queryKey: memoryKeys.pages(spaceId) }),
      queryClient.invalidateQueries({ predicate: (query) => query.queryKey[0] === 'op' && (query.queryKey[2] === 'doc_list' || query.queryKey[2] === 'doc_upkeep_get') }),
    ])
}

/** Says something about a document: it is still right, it is out of date, it is a report or isn't one. */
export function useDocMark(spaceId: string, id: string) {
  const readAgain = useReadDocAgain(spaceId, id)
  return useOp('doc_upkeep_set', { onSuccess: () => void readAgain() })
}
