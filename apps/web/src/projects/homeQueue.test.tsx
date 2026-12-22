import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act, cleanup, renderHook } from '@testing-library/react'
import type { PropsWithChildren } from 'react'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import type { InboxNotification, InboxUpdate, InboxUpdateResult } from '../inbox/api'
import { useHomeQueue } from './homeQueue'

type Callbacks = { onSuccess?: (result: InboxUpdateResult) => void; onError?: (reason: unknown) => void }

let unread: InboxNotification[] = []
const sent: { body: InboxUpdate; callbacks: Callbacks }[] = []

vi.mock('../inbox/api', async (original) => ({
  ...(await original<typeof import('../inbox/api')>()),
  useInbox: () => ({ data: { pages: [{ notifications: unread, unreadCount: unread.length }] }, refetch: () => Promise.resolve() }),
  useUpdateInbox: () => ({ mutate: (body: InboxUpdate, callbacks: Callbacks) => sent.push({ body, callbacks }) }),
}))

const item = { id: 'n1', kind: 'mention', read: false, request: null } as unknown as InboxNotification

function wrapper({ children }: PropsWithChildren) {
  return <QueryClientProvider client={new QueryClient()}>{children}</QueryClientProvider>
}

beforeEach(() => {
  unread = [item]
  sent.length = 0
})
afterEach(cleanup)

describe('the open card on Home', () => {
  it('stays read once the unread list has dropped it', () => {
    const queue = renderHook(useHomeQueue, { wrapper })
    act(() => queue.result.current.pick(item))
    expect(sent.map((one) => one.body)).toEqual([{ action: 'read', ids: ['n1'] }])
    unread = []
    act(() => sent[0]?.callbacks.onSuccess?.({ updated: ['n1'], unreadCount: 0 }))
    expect(queue.result.current.open).toMatchObject({ id: 'n1', read: true })
  })

  it('stays unread when the server marked nothing', () => {
    const queue = renderHook(useHomeQueue, { wrapper })
    act(() => queue.result.current.pick(item))
    act(() => sent[0]?.callbacks.onSuccess?.({ updated: [], unreadCount: 1 }))
    expect(queue.result.current.open).toMatchObject({ id: 'n1', read: false })
  })
})
