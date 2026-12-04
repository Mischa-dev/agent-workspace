import { vi } from 'vitest'

// Test-only: stands in for the two things the live connection talks to, a
// socket and the live contract's routes on `api` (docs/contracts/live.md).

/** What the stubbed `api` calls this page's connection. */
export const STUB_CONNECTION = '0193a1f0-0000-7000-8000-00000000000d'
/** What the stubbed live side calls it in cursors. */
export const STUB_CURSOR_NAME = '0193a1f0-0000-7000-8000-00000000000e'

export class StubSocket extends EventTarget {
  static readonly CONNECTING = 0
  static readonly OPEN = 1
  static readonly CLOSING = 2
  static readonly CLOSED = 3
  static all: StubSocket[] = []
  readyState = StubSocket.CONNECTING
  sent: Array<Record<string, unknown>> = []

  constructor(public readonly url: string) {
    super()
    StubSocket.all.push(this)
  }

  static latest() {
    return StubSocket.all[StubSocket.all.length - 1]
  }

  open() {
    this.readyState = StubSocket.OPEN
    this.dispatchEvent(new Event('open'))
  }

  send(data: string) {
    this.sent.push(JSON.parse(data) as Record<string, unknown>)
  }

  close() {
    if (this.readyState === StubSocket.CLOSED) return
    this.readyState = StubSocket.CLOSED
    this.dispatchEvent(new Event('close'))
  }

  receive(frame: unknown) {
    this.dispatchEvent(new MessageEvent('message', { data: JSON.stringify(frame) }))
  }

  /** The server's `ready` for a connection that begins at `position`. */
  ready(position = '0') {
    this.receive({ type: 'ready', contract: 'live.1', position, connection: STUB_CURSOR_NAME })
  }
}

export type LiveCall = { path: string; method: string; query: URLSearchParams; body: unknown }

export type LiveApiStub = {
  /** Calls to the live contract's routes, in order. */
  calls: LiveCall[]
  /** What the coming ticket and resume answers carry over the defaults, one each, in order. */
  next: Array<Record<string, unknown>>
  /** What every answer carries over the defaults. */
  always: Record<string, unknown>
}

let tickets = 0

/**
 * What `api` answers the live connection, for a test's own `fetch` stub: a
 * ticket or a resume at once (a resume with nothing missed), typing and
 * leaving with 204. Null for any other request.
 */
export function answerLive(input: RequestInfo | URL, init?: RequestInit, stub?: LiveApiStub): Promise<Response> | null {
  const url = new URL(String(input), 'http://localhost')
  if (!url.pathname.startsWith('/api/v2/live/')) return null
  const method = (init?.method ?? 'GET').toUpperCase()
  stub?.calls.push({ path: url.pathname, method, query: url.searchParams, body: typeof init?.body === 'string' ? (JSON.parse(init.body) as unknown) : null })
  if (method !== 'GET') return Promise.resolve(new Response(null, { status: 204 }))
  tickets += 1
  const answer = {
    ticket: `ticket-${tickets}`,
    url: 'ws://localhost/live/v1/socket',
    position: url.searchParams.get('after') ?? '0',
    expiresAt: Math.floor(Date.now() / 1_000) + 300,
    expiresIn: 300,
    documents: (url.searchParams.get('documents') ?? '').split(',').filter(Boolean),
    connection: STUB_CONNECTION,
    online: [],
    hears: { workspaces: [], spaces: [], conversations: [] },
    ...(url.pathname.endsWith('/resume') ? { events: [], more: false, resync: false } : {}),
    ...stub?.always,
    ...stub?.next.shift(),
  }
  return Promise.resolve(new Response(JSON.stringify(answer), { status: 200, headers: { 'content-type': 'application/json' } }))
}

/**
 * Stubs `WebSocket` and `fetch`: the live connection's calls are answered
 * (`answerLive`), and every other request never answers.
 */
export function stubLive(): LiveApiStub {
  StubSocket.all = []
  tickets = 0
  vi.stubGlobal('WebSocket', StubSocket)
  const stub: LiveApiStub = { calls: [], next: [], always: {} }
  vi.stubGlobal(
    'fetch',
    vi.fn((input: RequestInfo | URL, init?: RequestInit) => answerLive(input, init, stub) ?? new Promise<Response>(() => undefined)),
  )
  return stub
}

/** Waits until the page has opened `count` sockets (each after its ticket came back). */
export async function sockets(count: number) {
  await vi.waitFor(() => {
    if (StubSocket.all.length < count) throw new Error(`${StubSocket.all.length} of ${count} sockets opened`)
  })
  return StubSocket.all[count - 1]
}
