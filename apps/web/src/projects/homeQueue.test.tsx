import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act, cleanup, render, renderHook, screen } from '@testing-library/react'
import type { PropsWithChildren } from 'react'
import { MemoryRouter } from 'react-router-dom'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import type { InboxNotification, InboxUpdate, InboxUpdateResult } from '../inbox/api'
import { HomeQueueList } from './HomeQueueList'
import { useHomeQueue, type AtWork, type useAtWork } from './homeQueue'

type Callbacks = { onSuccess?: (result: InboxUpdateResult) => void; onError?: (reason: unknown) => void }

const refetch = vi.fn()
let off: string[] = []
let unread: InboxNotification[] = []
const sent: { body: InboxUpdate; callbacks: Callbacks }[] = []

vi.mock('../inbox/api', async (original) => ({
  ...(await original<typeof import('../inbox/api')>()),
  useInbox: () => ({ data: { pages: [{ notifications: unread, unreadCount: unread.length }] }, refetch }),
  useUpdateInbox: () => ({ mutate: (body: InboxUpdate, callbacks: Callbacks) => sent.push({ body, callbacks }) }),
}))

vi.mock('../experience/layout', async (original) => {
  const layout = await original<typeof import('../experience/layout')>()
  return { ...layout, useHomeExperience: () => layout.experienceFrom({ ...layout.normalizeEffective({}), modulesOff: off }) }
})

const item = { id: 'n1', kind: 'mention', read: false, request: null } as unknown as InboxNotification

function wrapper({ children }: PropsWithChildren) {
  return (
    <MemoryRouter>
      <QueryClientProvider client={new QueryClient()}>{children}</QueryClientProvider>
    </MemoryRouter>
  )
}

beforeEach(() => {
  refetch.mockClear()
  off = []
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

  it('leaves the refresh to mark-read after replying, and refreshes directly when already read', () => {
    const queue = renderHook(useHomeQueue, { wrapper })
    act(() => queue.result.current.settled(item))
    expect(sent.map((one) => one.body)).toEqual([{ action: 'read', ids: ['n1'] }])
    expect(refetch).not.toHaveBeenCalled()
    act(() => queue.result.current.settled({ ...item, read: true }))
    expect(refetch).toHaveBeenCalledTimes(1)
  })

  it('stays unread when the server marked nothing', () => {
    const queue = renderHook(useHomeQueue, { wrapper })
    act(() => queue.result.current.pick(item))
    act(() => sent[0]?.callbacks.onSuccess?.({ updated: [], unreadCount: 1 }))
    expect(queue.result.current.open).toMatchObject({ id: 'n1', read: false })
  })
})

it('still shows who is working where Inbox is off', () => {
  off = ['inbox']
  const run: AtWork = { key: 'r1', who: { id: 'a1', name: 'Wren', kind: 'agent' }, on: 'Fix the export', state: null, since: null, href: '/runs/r1' }
  const work = { items: [run], more: 0, queued: 0, pending: false, error: null, retry: () => undefined } satisfies ReturnType<typeof useAtWork>
  function Home() {
    return <HomeQueueList openId={null} queue={useHomeQueue()} today="Your day" work={work} />
  }
  render(<Home />, { wrapper })
  expect(screen.getByRole('region', { name: 'Working now' }).textContent).toContain('Fix the export')
  expect(screen.queryByRole('region', { name: 'Needs you' })).toBeNull()
  expect(screen.queryByRole('button', { name: 'Your day' })).toBeNull()
})
