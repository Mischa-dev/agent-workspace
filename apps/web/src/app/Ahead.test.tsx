import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act, cleanup, render } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'

import Ahead from './Ahead'

const { timeline } = vi.hoisted(() => ({ timeline: vi.fn() }))
vi.mock('./routes', () => ({ loadPage: vi.fn() }))
vi.mock('./workspace', () => ({ useWorkspace: () => ({ slug: 'north', id: 'n' }) }))
vi.mock('../conversations/prefetchTimeline', () => ({ usePrefetchTimeline: () => timeline }))
vi.mock('../direct/api', () => ({
  useDirectOverview: () => ({ data: { projectId: 'space', conversations: [{ id: 'chat' }] } }),
}))

function mount() {
  vi.useFakeTimers()
  const client = new QueryClient()
  const read = vi.spyOn(client, 'prefetchQuery').mockResolvedValue()
  const inbox = vi.spyOn(client, 'prefetchInfiniteQuery').mockResolvedValue()
  window.history.replaceState(null, '', '/w/north/docs')
  const open = vi.fn().mockResolvedValue(undefined)
  window.awStart = { open, config: Promise.resolve(new Response()), drop: () => {}, take: () => null }
  const view = render(<QueryClientProvider client={client}><Ahead /></QueryClientProvider>)
  return { open, read, inbox, ...view }
}

afterEach(() => {
  cleanup()
  vi.useRealTimers()
  vi.unstubAllGlobals()
  vi.restoreAllMocks()
  timeline.mockClear()
  delete window.awStart
})

it.each([{ onLine: false }, { onLine: true, connection: { saveData: true } }])('skips idle Home and DM reads on %j', async (network) => {
  const { open, read, inbox } = mount()
  vi.stubGlobal('navigator', network)
  await act(() => vi.advanceTimersByTimeAsync(2000))
  for (const ask of [timeline, open, read, inbox]) expect(ask).not.toHaveBeenCalled()
})

it('does not seed a previous workspace when its answer arrives after leaving', async () => {
  const { open, read, inbox, unmount } = mount()
  let finish!: () => void
  open.mockReturnValue(new Promise<void>((resolve) => { finish = resolve }))
  await act(() => vi.advanceTimersByTimeAsync(2000))
  expect(open).toHaveBeenCalledWith('/w/north/home', '/w/north/docs')
  expect(timeline).toHaveBeenCalledWith('space', 'chat')
  unmount()
  finish()
  await vi.advanceTimersByTimeAsync(0)
  expect(read).not.toHaveBeenCalled()
  expect(inbox).not.toHaveBeenCalled()
})

it('does not race a Home link’s opening request with individual idle reads', async () => {
  const { open, read, inbox } = mount()
  // A previously cached start.js may suppress a duplicate without returning its listing.
  open.mockReturnValue(undefined)
  await act(() => vi.advanceTimersByTimeAsync(2000))
  expect(open).toHaveBeenCalledWith('/w/north/home', '/w/north/docs')
  expect(read).not.toHaveBeenCalled()
  expect(inbox).not.toHaveBeenCalled()
})
