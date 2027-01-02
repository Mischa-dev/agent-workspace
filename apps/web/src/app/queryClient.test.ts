import { expect, it, vi } from 'vitest'

import { ApiError, previewQuery } from '../api/errors'
import { createQueryClient } from './queryClient'

it('drops only a refused answer, even with no page mounted, and retries a transient failure once', async () => {
  const client = createQueryClient()
  const queryKey = ['projects', 'one']
  const other = ['projects', 'two']
  client.setQueryData(queryKey, ['Drafting'])
  client.setQueryData(other, ['Shipping'])
  const denied = new ApiError({ status: 403, code: 'permission_denied', message: 'No access' })
  const down = new ApiError({ status: 503, code: 'unavailable', message: 'Try again' })
  const queryFn = vi.fn().mockRejectedValueOnce(denied).mockRejectedValue(down)
  const options = { ...previewQuery, queryKey, queryFn, staleTime: 0, retryDelay: 0 }
  await client.prefetchQuery(options)
  expect(queryFn).toHaveBeenCalledTimes(1)
  expect(client.getQueryState(queryKey)?.error).toBe(denied)
  expect(client.getQueryData(queryKey)).toBeUndefined()
  await client.prefetchQuery({ ...options, queryKey: other })
  expect(queryFn).toHaveBeenCalledTimes(3)
  expect(client.getQueryData(other)).toEqual(['Shipping'])
  client.clear()
})
