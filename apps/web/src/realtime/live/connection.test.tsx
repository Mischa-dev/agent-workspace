import { act, cleanup, render } from '@testing-library/react'
import { QueryClient, QueryClientProvider, QueryObserver } from '@tanstack/react-query'
import { useEffect } from 'react'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import { opKey } from '../../api/ops'
import { queryKeys } from '../../api/queryKeys'
import { RealtimeProvider } from '../RealtimeProvider'
import { useLiveControls, usePresence, useTyping, useWatchDocument, type DocumentFrame, type LiveControls } from '../realtimeContext'
import { sockets, STUB_CONNECTION, STUB_CURSOR_NAME, StubSocket, stubLive, type LiveApiStub } from './liveStub'

// What the page asks `api` for and sends over the live connection (a
// ticket, then `hello`; a new ticket when its access or the documents on
// screen change; typing; cursors), and the ephemeral frames it keeps.

const CONVERSATION = '0193a0aa-0000-7000-8000-000000000003'
const ACCOUNT = '0192a0aa-0000-7000-8000-000000000005'
const SPACE = '0193a0aa-0000-7000-8000-000000000009'
const PAGE = { kind: 'page', id: '0193a1f0-0000-7000-8000-000000000007' } as const
const latest = () => StubSocket.latest()
const seen: { controls: LiveControls | null; typing: Record<string, number>; online: boolean | undefined } = { controls: null, typing: {}, online: undefined }
let api: LiveApiStub
const asked = (path: string) => api.calls.filter((call) => call.path === `/api/v2/live/${path}`)
const settle = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms))

function Probe() {
  const controls = useLiveControls()
  const typing = useTyping(CONVERSATION)
  const online = usePresence(ACCOUNT)
  useEffect(() => {
    seen.controls = controls
    seen.typing = typing
    seen.online = online
  })
  return null
}
const controls = () => seen.controls as LiveControls

/** A page whose connection is in: its ticket came back, the socket opened and the server said `ready`. */
async function start(position = '7') {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  render(
    <QueryClientProvider client={queryClient}>
      <RealtimeProvider>
        <Probe />
      </RealtimeProvider>
    </QueryClientProvider>,
  )
  const socket = await sockets(1)
  act(() => {
    socket.open()
    socket.ready(position)
  })
  return queryClient
}

/** The connection drops and comes straight back: the next socket, open and ready. */
async function reconnect(position = '7') {
  const before = StubSocket.all.length
  act(() => {
    latest().close()
    window.dispatchEvent(new Event('online'))
  })
  const socket = await sockets(before + 1)
  act(() => {
    socket.open()
    socket.ready(position)
  })
}

describe('the live connection', () => {
  beforeEach(() => {
    api = stubLive()
  })
  afterEach(() => {
    cleanup()
    vi.unstubAllGlobals()
  })

  it('asks for a ticket, then says hello with it on the live socket', async () => {
    await start()
    expect(asked('ticket')).toHaveLength(1)
    // The page names its connection from its first ask.
    expect(asked('ticket')[0].query.get('connection')).toMatch(/^[0-9a-f-]{36}$/)
    expect(latest().url).toMatch(/\/live\/v1\/socket$/)
    expect(latest().sent[0]).toEqual({ type: 'hello', ticket: 'ticket-1' })
  })

  it('refreshes what is shown once a fresh start’s ready says where the server began', async () => {
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } })
    render(
      <QueryClientProvider client={queryClient}>
        <RealtimeProvider>
          <Probe />
        </RealtimeProvider>
      </QueryClientProvider>,
    )
    const socket = await sockets(1)
    const key = ['project', SPACE, 'work-items', 'detail', 'task-1']
    // Read before the connection was in: a change between the read and the
    // ticket's position would be missed, so the refresh waits for `ready`.
    queryClient.setQueryData(key, { title: 'Plan' })
    act(() => socket.open())
    expect(queryClient.getQueryState(key)?.isInvalidated).toBe(false)
    act(() => socket.ready('7'))
    expect(queryClient.getQueryState(key)?.isInvalidated).toBe(true)
  })

  it('resumes through the api after a drop, and what it missed runs through the handlers', async () => {
    const queryClient = await start('7')
    const key = ['project', SPACE, 'work-items', 'detail', 'task-1']
    queryClient.setQueryData(key, { title: 'Plan' })
    queryClient.setQueryData(['project', '0192a0aa-0000-7000-8000-000000000002', 'conversation', CONVERSATION, 'timeline', false], { entries: [] })
    act(() =>
      latest().receive({ type: 'ephemeral', kind: 'typing', conversationId: CONVERSATION, accountId: ACCOUNT, until: new Date(Date.now() + 6_000).toISOString() }),
    )
    expect(Object.keys(seen.typing)).toEqual([ACCOUNT])
    api.next.push({
      position: '9',
      events: [
        {
          type: 'event',
          position: '9',
          event: {
            event_id: '0193a0aa-0000-7000-8000-000000000001',
            event_cursor: 9,
            version: 1,
            project_id: '0192a0aa-0000-7000-8000-000000000002',
            conversationId: CONVERSATION,
            type: 'message.created',
            occurred_at: '2026-11-19T10:02:03Z',
            payload: { conversationId: CONVERSATION, messageId: '0193a0aa-0000-7000-8000-000000000004', sequence: 4, authorActorId: ACCOUNT },
          },
        },
      ],
    })
    await reconnect('9')
    const [resume] = asked('resume')
    expect(resume.query.get('after')).toBe('7')
    expect(resume.query.get('connection')).toBe(STUB_CONNECTION)
    expect(latest().sent[0]).toEqual({ type: 'hello', ticket: 'ticket-2' })
    // The missed message was heard: its conversation reads again. Nothing
    // else does: a resume is not a fresh start.
    await vi.waitFor(() =>
      expect(queryClient.getQueryState(['project', '0192a0aa-0000-7000-8000-000000000002', 'conversation', CONVERSATION, 'timeline', false])?.isInvalidated).toBe(true),
    )
    expect(queryClient.getQueryState(key)?.isInvalidated).toBe(false)
    // The next drop resumes from where that answer ended.
    await reconnect('9')
    expect(asked('resume')[1].query.get('after')).toBe('9')
  })

  it('refreshes unfinished answers after an empty resume, leaving settled conversations alone', async () => {
    const client = await start('7')
    const active = queryKeys.timeline(SPACE, CONVERSATION)
    const settled = queryKeys.timeline(SPACE, 'elsewhere')
    const watching = opKey('reply_work_get', { requestId: 'writing' })
    const expanded = queryKeys.replyWorkLive(SPACE, 'writing', 2, 1)
    const finished = opKey('reply_work_get', { requestId: 'done' })
    const working = opKey('working_list', {})
    const idle = opKey('working_list', { spaceId: SPACE })
    client.setQueryData(active, { replyRequests: [{ status: 'claimed' }] })
    client.setQueryData(settled, { replyRequests: [{ status: 'replied' }] })
    client.setQueryData(watching, { status: 'claimed' })
    client.setQueryData(expanded, { status: 'claimed' })
    client.setQueryData(finished, { status: 'replied' })
    client.setQueryData(working, { answers: [{ requestId: 'writing' }] })
    client.setQueryData(idle, { answers: [] })

    await reconnect('7')
    for (const key of [active, watching, expanded, working]) expect(client.getQueryState(key)?.isInvalidated).toBe(true)
    for (const key of [settled, finished, idle]) expect(client.getQueryState(key)?.isInvalidated).toBe(false)
  })

  it('drops a resume’s answer once the page that asked is gone', async () => {
    const queryClient = await start('7')
    const timeline = ['project', '0192a0aa-0000-7000-8000-000000000002', 'conversation', CONVERSATION, 'timeline', false]
    queryClient.setQueryData(timeline, { entries: [] })
    api.next.push({
      position: '9',
      events: [
        {
          type: 'event',
          position: '9',
          event: {
            event_id: '0193a0aa-0000-7000-8000-0000000000f1',
            event_cursor: 9,
            version: 1,
            project_id: '0192a0aa-0000-7000-8000-000000000002',
            conversationId: CONVERSATION,
            type: 'conversation.member.removed',
            occurred_at: '2026-11-19T10:02:03Z',
            payload: { conversationId: CONVERSATION, actorId: ACCOUNT },
          },
        },
      ],
    })
    // The connection drops and asks to resume; before the answer is read
    // the person signs out (the provider unmounts). The cache may be the
    // next account's by the time it arrives, so its events change nothing.
    act(() => {
      latest().close()
      window.dispatchEvent(new Event('online'))
    })
    expect(asked('resume')).toHaveLength(1)
    cleanup()
    await settle(20)
    expect(queryClient.getQueryData(timeline)).toEqual({ entries: [] })
    expect(StubSocket.all).toHaveLength(1)
  })

  it('reads everything again when a resume is too far back', async () => {
    const queryClient = await start('7')
    const key = ['project', SPACE, 'work-items', 'detail', 'task-1']
    queryClient.setQueryData(key, { title: 'Plan' })
    api.next.push({ position: '9000', resync: true })
    await reconnect('9000')
    expect(queryClient.getQueryState(key)?.isInvalidated).toBe(true)
    await reconnect('9000')
    expect(asked('resume')[1].query.get('after')).toBe('9000')
  })

  it('names a document in its ticket once however many views show it, and again after a reconnect', async () => {
    await start()
    let stopFirst = () => undefined as void
    let stopSecond = () => undefined as void
    act(() => {
      stopFirst = controls().watch(PAGE)
      stopSecond = controls().watch(PAGE)
    })
    // One new ticket names the page, sent on the open connection.
    await vi.waitFor(() => expect(latest().sent.at(-1)).toEqual({ type: 'ticket', ticket: 'ticket-2' }))
    expect(asked('resume').map((call) => call.query.get('documents'))).toEqual([`page.${PAGE.id}`])
    await reconnect()
    expect(asked('resume').at(-1)?.query.get('documents')).toBe(`page.${PAGE.id}`)
    const tickets = () => latest().sent.filter((frame) => frame.type === 'ticket')
    act(() => stopFirst())
    await act(() => settle(150))
    expect(tickets()).toEqual([])
    // The last view closed: the next ticket leaves the page out.
    act(() => stopSecond())
    await vi.waitFor(() => expect(tickets()).toHaveLength(1))
    expect(asked('resume').at(-1)?.query.get('documents')).toBeNull()
  })

  it('names a document whose page mounts with the connection in its first ticket', async () => {
    function PageProbe() {
      useWatchDocument(PAGE)
      return null
    }
    render(
      <QueryClientProvider client={new QueryClient()}>
        <RealtimeProvider>
          <PageProbe />
        </RealtimeProvider>
      </QueryClientProvider>,
    )
    await sockets(1)
    expect(asked('ticket')[0].query.get('documents')).toBe(`page.${PAGE.id}`)
    act(() => {
      latest().open()
      latest().ready()
    })
    await act(() => settle(150))
    expect(asked('resume')).toEqual([])
  })

  it('passes a watched document’s changes and others’ cursors to its listener', async () => {
    await start()
    const frames: DocumentFrame[] = []
    act(() => void controls().watch(PAGE, (frame) => frames.push(frame)))
    act(() => {
      latest().receive({ type: 'ephemeral', kind: 'document.update', document: PAGE, generation: '0193a0aa-0000-7000-8000-00000000000b', version: 42, update: 'AQLy' })
      latest().receive({ type: 'ephemeral', kind: 'awareness', document: PAGE, connection: '0193a0aa-0000-7000-8000-00000000000a', accountId: ACCOUNT, state: { anchor: 1 } })
      // The room hears this page's own cursor too; it isn't drawn.
      latest().receive({ type: 'ephemeral', kind: 'awareness', document: PAGE, connection: STUB_CURSOR_NAME, accountId: ACCOUNT, state: { anchor: 2 } })
      latest().receive({ type: 'ephemeral', kind: 'document.update', document: { kind: 'sheet', id: PAGE.id }, generation: '0193a0aa-0000-7000-8000-00000000000b', version: 1, update: 'AA' })
    })
    expect(frames.map((frame) => frame.type)).toEqual(['document.update', 'awareness'])
  })

  it('sends a cursor only for a document it watches', async () => {
    await start()
    act(() => controls().awareness(PAGE, { anchor: 1 }))
    expect(latest().sent.filter((frame) => frame.type === 'awareness')).toEqual([])
    act(() => void controls().watch(PAGE))
    act(() => controls().awareness(PAGE, { anchor: 1 }))
    expect(latest().sent.filter((frame) => frame.type === 'awareness')).toEqual([{ type: 'awareness', document: PAGE, state: { anchor: 1 } }])
  })

  it('says someone is typing at most every 3 seconds', async () => {
    await start()
    act(() => {
      controls().typing(CONVERSATION)
      controls().typing(CONVERSATION)
    })
    await vi.waitFor(() => expect(asked('typing').map((call) => [call.method, call.body])).toEqual([['POST', { conversationId: CONVERSATION }]]))
    await act(() => settle(20))
    expect(asked('typing')).toHaveLength(1)
  })

  it('shows who is typing until their message arrives', async () => {
    await start()
    act(() => latest().receive({ type: 'ephemeral', kind: 'typing', conversationId: CONVERSATION, accountId: ACCOUNT, until: new Date(Date.now() + 6_000).toISOString() }))
    expect(Object.keys(seen.typing)).toEqual([ACCOUNT])
    act(() =>
      latest().receive({
        type: 'event',
        position: '9',
        event: {
          event_id: '0193a0aa-0000-7000-8000-000000000001',
          event_cursor: 9,
          version: 1,
          project_id: '0192a0aa-0000-7000-8000-000000000002',
          conversationId: CONVERSATION,
          type: 'message.created',
          occurred_at: '2026-11-19T10:02:03Z',
          payload: { conversationId: CONVERSATION, messageId: '0193a0aa-0000-7000-8000-000000000004', sequence: 4, authorActorId: ACCOUNT },
        },
      }),
    )
    expect(seen.typing).toEqual({})
  })

  it('shows who the ticket says is online, then follows presence frames', async () => {
    api.always.online = [ACCOUNT]
    await start()
    expect(seen.online).toBe(true)
    act(() => latest().receive({ type: 'ephemeral', kind: 'presence', workspaceId: SPACE, accountId: ACCOUNT, online: false }))
    expect(seen.online).toBe(false)
  })

  it('says the page left as it closes', async () => {
    await start()
    act(() => void window.dispatchEvent(new Event('pagehide')))
    await vi.waitFor(() => expect(asked('leave').map((call) => call.body)).toEqual([{ connection: STUB_CONNECTION }]))
  })

  it('answers a stale ticket with a new one, and drops a conversation the person lost access to', async () => {
    api.always.hears = { workspaces: [], spaces: [SPACE], conversations: [CONVERSATION] }
    const queryClient = await start()
    queryClient.setQueryData(['project', 'space', 'conversation', CONVERSATION, 'timeline', false], { entries: ['secret'] })
    api.always.hears = { workspaces: [], spaces: [SPACE], conversations: [] }
    act(() => latest().receive({ type: 'ticket.stale' }))
    await vi.waitFor(() => expect(latest().sent.at(-1)).toEqual({ type: 'ticket', ticket: 'ticket-2' }))
    expect(asked('resume')[0].query.get('after')).toBe('7')
    expect(queryClient.getQueryData(['project', 'space', 'conversation', CONVERSATION, 'timeline', false])).toBeUndefined()
  })

  it('makes a page still showing a space the person left lose it and ask again', async () => {
    api.always.hears = { workspaces: [], spaces: [SPACE], conversations: [] }
    const queryClient = await start()
    const key = ['project', SPACE, 'work-items', 'detail', 'task-1']
    const refetched = vi.fn(() => Promise.reject(new Error('Not found')))
    queryClient.setQueryData(key, { title: 'Private plan' })
    const observer = new QueryObserver(queryClient, { queryKey: key, queryFn: refetched, retry: false, staleTime: Infinity })
    const stop = observer.subscribe(() => undefined)
    api.always.hears = { workspaces: [], spaces: [], conversations: [] }
    act(() => latest().receive({ type: 'ticket.stale' }))
    await vi.waitFor(() => expect(refetched).toHaveBeenCalled())
    expect(observer.getCurrentResult().data).toBeUndefined()
    expect(queryClient.getQueryData(key)).toBeUndefined()
    stop()
  })

  it('comes straight back with a new ticket when the server says to resume through the api', async () => {
    await start('7')
    act(() => {
      latest().receive({ type: 'resync', reason: 'resume_through_api', position: '12' })
      latest().close()
    })
    const socket = await sockets(2)
    expect(asked('resume')[0].query.get('after')).toBe('12')
    expect(socket.url).toMatch(/\/live\/v1\/socket$/)
  })
})
