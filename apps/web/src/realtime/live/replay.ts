import { act, cleanup, render } from '@testing-library/react'
import { QueryClient, QueryClientProvider, QueryObserver, type QueryKey } from '@tanstack/react-query'
import { createElement } from 'react'
import { vi } from 'vitest'

import { aiKeys } from '../../ai/keys'
import { queryKeys } from '../../api/queryKeys'
import { collectionKeys } from '../../collections/keys'
import { threadsQueryKey } from '../../conversations/threadModel'
import { memoryKeys } from '../../memory/keys'
import { runKeys } from '../../runs/keys'
import { sheetKeys } from '../../sheets/keys'
import { RealtimeProvider } from '../RealtimeProvider'
import { FIXTURE_IDS, type FixtureIdName } from './fixtureIds'
import { sockets, StubSocket, stubLive } from './liveStub'

// W1.7: replays a recorded stream of server frames through the real live
// connection into a real query cache, with a stub socket and a counting
// fetch, and says what was fetched and what went stale. Test-only.

/**
 * Seeds name keys by factory, so a renamed factory fails here as it would in
 * the app: `["timeline", "$project", "$channel"]` is
 * `queryKeys.timeline(project, channel)`. `$name` is a FIXTURE_IDS id; any
 * other argument is passed as it is.
 */
const FACTORIES: Record<string, (...args: never[]) => QueryKey> = {
  rail: () => queryKeys.projects,
  project: queryKeys.project,
  direct: () => queryKeys.direct,
  inbox: () => queryKeys.inbox,
  myWork: () => queryKeys.myWork,
  timeline: queryKeys.timeline,
  sidebar: queryKeys.conversationSidebar,
  threads: threadsQueryKey,
  thing: queryKeys.thing,
  workItems: queryKeys.workItems,
  workItemBoard: queryKeys.workItemBoard,
  workItem: queryKeys.workItem,
  workItemTimeline: queryKeys.workItemTimeline,
  planning: aiKeys.suggestions,
  pages: memoryKeys.pages,
  page: memoryKeys.page,
  pins: memoryKeys.pins,
  sheets: sheetKeys.list,
  collections: collectionKeys.lists,
  runs: (() => runKeys.lists) as never,
  members: queryKeys.members,
}

export type SeedEntry = { name: string; key: [string, ...unknown[]]; data?: unknown }
/** Queries on screen (they refetch when stale) and queries only cached. */
export type Seed = { open?: SeedEntry[]; cached?: SeedEntry[] }
/**
 * A recorded frame, or something the recorder marked: the socket closing or
 * opening, a connection that started fresh (a page that loaded), or what a
 * connection was told it missed when it asked.
 */
export type Frame =
  | Record<string, unknown>
  | { $: 'close' }
  | { $: 'open' }
  | { $: 'ticket' }
  | { $: 'resume'; position: string; resync?: boolean; events: unknown[] }

export type ReplayRun = {
  /** Open queries by name, and how many times each was fetched. */
  fetches: Record<string, number>
  /** Seeded queries, by name, that went stale. */
  invalidated: string[]
  /** What the client sent once the stream started, frame by frame (W1.6). */
  sent: unknown[]
  /** What the connection asked `api` once the stream started: the call, and the position it asked from. */
  asked: Array<{ call: string; after: string | null }>
}

export function seedKey([factory, ...args]: SeedEntry['key']): QueryKey {
  const build = FACTORIES[factory]
  if (!build) throw new Error(`replay: no key factory named ${factory}`)
  const resolved = args.map((arg) => (typeof arg === 'string' && arg.startsWith('$') ? FIXTURE_IDS[arg.slice(1) as FixtureIdName] ?? arg : arg))
  return (build as (...values: unknown[]) => QueryKey)(...resolved)
}

/** JSON Lines, a frame a line. */
export function parseFrames(text: string): Frame[] {
  return text
    .split('\n')
    .filter((line) => line.trim())
    .map((line) => JSON.parse(line) as Frame)
}

const settle = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms))

/**
 * Plays `frames` into a connection that has just opened. `settleMs` is how
 * long to wait afterwards for delayed refetches (a burst's 40 ms, a page's
 * details' 3 s).
 */
export async function replay(frames: Frame[], seed: Seed, { settleMs = 200 } = {}): Promise<ReplayRun> {
  // The connection's ticket is answered; anything else that reaches the
  // network is a fetch the stream caused, and never answers.
  const api = stubLive()
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: Infinity } } })
  const fetches: Record<string, number> = {}
  const unsubscribes: Array<() => void> = []
  for (const entry of [...(seed.open ?? []), ...(seed.cached ?? [])]) queryClient.setQueryData(seedKey(entry.key), entry.data ?? {})
  for (const entry of seed.open ?? []) {
    fetches[entry.name] = 0
    const observer = new QueryObserver(queryClient, {
      queryKey: seedKey(entry.key),
      queryFn: () => {
        fetches[entry.name] += 1
        return entry.data ?? {}
      },
      staleTime: Infinity,
    })
    unsubscribes.push(observer.subscribe(() => undefined))
  }
  try {
    const page = () => render(createElement(QueryClientProvider, { client: queryClient }, createElement(RealtimeProvider, null, null)))
    let view = page()
    const socket = () => StubSocket.latest()
    // The stream starts on an open connection: what opening refetches isn't
    // the stream's, including the refresh a fresh start's `ready` brings.
    const [first] = frames
    const opening = first && !('$' in first) && first.type === 'ready'
    await sockets(1)
    await act(async () => {
      socket().open()
      if (opening) socket().receive(first)
      await settle(50)
    })
    for (const entry of seed.open ?? []) fetches[entry.name] = 0
    const started = StubSocket.all.length - 1
    const calls = api.calls.length
    socket().sent = []
    for (const query of queryClient.getQueryCache().getAll()) query.reset()
    for (const entry of [...(seed.open ?? []), ...(seed.cached ?? [])]) queryClient.setQueryData(seedKey(entry.key), entry.data ?? {})
    let loaded = false
    for (const frame of opening ? frames.slice(1) : frames) {
      if (!('$' in frame)) act(() => socket().receive(frame))
      else if (frame.$ === 'close') act(() => socket().close())
      else if (frame.$ === 'ticket') loaded = true
      else if (frame.$ === 'resume') api.next.push({ position: frame.position, resync: frame.resync === true, events: frame.events })
      else if (frame.$ === 'open') {
        const next = StubSocket.all.length + 1
        if (loaded) {
          // The page loaded again: a new connection, starting fresh, over
          // what the cache still holds.
          loaded = false
          view.unmount()
          view = page()
        } else {
          // The browser came back online: the connection asks what it
          // missed and opens the next socket.
          act(() => void window.dispatchEvent(new Event('online')))
        }
        await sockets(next)
        act(() => socket().open())
      }
    }
    await act(() => settle(settleMs))
    const invalidated = [...(seed.open ?? []), ...(seed.cached ?? [])]
      .filter((entry) => queryClient.getQueryState(seedKey(entry.key))?.isInvalidated || fetches[entry.name] > 0)
      .map((entry) => entry.name)
      .sort()
    const sent = StubSocket.all.slice(started).flatMap((each) => each.sent as unknown[])
    const asked = api.calls.slice(calls).map((call) => ({ call: call.path.split('/').at(-1) as string, after: call.query.get('after') }))
    return { fetches, invalidated, sent, asked }
  } finally {
    for (const unsubscribe of unsubscribes) unsubscribe()
    cleanup()
    queryClient.clear()
    vi.unstubAllGlobals()
  }
}
