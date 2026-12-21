import { useInfiniteQuery } from '@tanstack/react-query'

import { callOp, opKey } from '../api/ops'

/** One folder of a store, a page of its files at a time. */
export function useFolder(moduleId: string | null, folder: string | null) {
  return useInfiniteQuery({
    queryKey: opKey('file_source_list', { moduleId: moduleId ?? '', ...(folder ? { folder } : {}) }),
    queryFn: ({ pageParam, signal }) =>
      callOp('file_source_list', { moduleId: moduleId ?? '', ...(folder ? { folder } : {}), ...(pageParam ? { cursor: pageParam } : {}) }, { signal, retries: 0 }),
    initialPageParam: '',
    getNextPageParam: (last) => last.nextCursor || undefined,
    enabled: Boolean(moduleId),
    retry: false,
    staleTime: 30_000,
  })
}
