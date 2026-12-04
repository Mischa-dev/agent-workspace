import { describe, expect, it, vi } from 'vitest'

import workerSource from '../../public/sw.js?raw'
import { routePaths } from './routes'

type FetchEvent = {
  request: { url: string; method: string; mode: string }
  respondWith: ReturnType<typeof vi.fn>
  waitUntil: ReturnType<typeof vi.fn>
}

function loadWorker() {
  const listeners: Record<string, (event: FetchEvent) => void> = {}
  const self = {
    location: { origin: 'https://workspace.example' },
    addEventListener: (type: string, listener: (event: FetchEvent) => void) => {
      listeners[type] = listener
    },
  }
  const cache = { put: async () => undefined, keys: async () => [], delete: async () => true }
  const caches = { match: async () => undefined, open: async () => cache }
  const fetch = async () => new Response('<!doctype html>', { headers: { 'content-type': 'text/html' } })
  new Function('self', 'caches', 'fetch', workerSource)(self, caches, fetch)
  return (url: string, { method = 'GET', mode = 'cors' } = {}) => {
    const event: FetchEvent = { request: { url, method, mode }, respondWith: vi.fn(), waitUntil: vi.fn() }
    listeners.fetch?.(event)
    return event.respondWith.mock.calls.length > 0
  }
}

describe('service worker', () => {
  const handles = loadWorker()
  const origin = 'https://workspace.example'

  it('never answers API, sign-in, OAuth or other server requests', () => {
    expect(handles(`${origin}/api/v1/direct/overview`)).toBe(false)
    expect(handles(`${origin}/api/v2/live/ticket`)).toBe(false)
    expect(handles(`${origin}/api/v1/auth/login`, { method: 'POST' })).toBe(false)
    expect(handles(`${origin}/api/v1/auth/workos/start`, { mode: 'navigate' })).toBe(false)
    expect(handles(`${origin}/auth/workos/callback?code=abc`, { mode: 'navigate' })).toBe(false)
    expect(handles(`${origin}/oauth/authorize?client_id=abc`, { mode: 'navigate' })).toBe(false)
    expect(handles(`${origin}/connect/confirm`, { mode: 'navigate' })).toBe(false)
    expect(handles(`${origin}/mcp`, { mode: 'navigate' })).toBe(false)
    expect(handles(`${origin}/health/ready`)).toBe(false)
    expect(handles(`${origin}/homework`, { mode: 'navigate' })).toBe(false)
    expect(handles('https://elsewhere.example/assets/app.js')).toBe(false)
  })

  it('answers app pages and built assets', () => {
    expect(handles(`${origin}/`, { mode: 'navigate' })).toBe(true)
    expect(handles(`${origin}/home`, { mode: 'navigate' })).toBe(true)
    expect(handles(`${origin}/projects/p1/threads/t1`, { mode: 'navigate' })).toBe(true)
    expect(handles(`${origin}/join?token=abc`, { mode: 'navigate' })).toBe(true)
    expect(handles(`${origin}/assets/index-Cx1.js`)).toBe(true)
    // The start-up configuration is kept with the shell (W1.38).
    expect(handles(`${origin}/client-config`)).toBe(true)
  })

  it('opens every app page offline, including task links, but not server files', () => {
    for (const path of ['/later', '/welcome', '/forgot-password', '/reset-password?token=a', '/verify-email', '/design-system', '/AWD-12', '/aw-3/']) {
      expect(handles(`${origin}${path}`, { mode: 'navigate' })).toBe(true)
    }
    for (const path of ['/llms.txt', '/mcp-tools.md', '/.well-known/oauth-authorization-server', '/health', '/AW-0', '/AW-12/x']) {
      expect(handles(`${origin}${path}`, { mode: 'navigate' })).toBe(false)
    }
  })

  it('opens every first segment of the route table offline (W1.14a)', () => {
    const firsts = new Set(routePaths().map((path) => path.split('/')[1] ?? ''))
    for (const first of firsts) {
      if (first === '*') continue
      const sample = first === ':taskKey' ? 'AWD-12' : first
      expect(handles(`${origin}/${sample}`, { mode: 'navigate' }), `/${first}`).toBe(true)
    }
    for (const path of ['/w/acme/home', '/w/-/inbox', '/dm/c1', '/w/acme/spaces/new']) {
      expect(handles(`${origin}${path}`, { mode: 'navigate' }), path).toBe(true)
    }
  })
})

type ShownOptions = { actions: { title: string }[]; data: { url: string; launch: string | null } }

describe('service worker push', () => {
  const origin = 'https://workspace.example'

  // The start-up configuration cached with the shell: `{}` when the app
  // and the API share an origin.
  function loadPushWorker(
    fetch: (input: string, init?: RequestInit) => Promise<Response> = async () => new Response(''),
    configuration: Record<string, unknown> = {},
  ) {
    const listeners: Record<string, (event: unknown) => void> = {}
    const showNotification = vi.fn(async () => undefined)
    const openWindow = vi.fn(async () => null)
    const self = {
      location: { origin },
      addEventListener: (type: string, listener: (event: unknown) => void) => {
        listeners[type] = listener
      },
      registration: { showNotification },
      clients: { matchAll: async () => [], openWindow },
    }
    const caches = { match: async (key: string) => (key === '/client-config' ? Response.json(configuration) : undefined) }
    new Function('self', 'caches', 'fetch', workerSource)(self, caches, fetch)
    const dispatch = async (type: string, event: Record<string, unknown>) => {
      const waits: Promise<unknown>[] = []
      listeners[type]?.({ ...event, waitUntil: (promise: Promise<unknown>) => waits.push(promise) })
      await Promise.all(waits)
    }
    return { dispatch, showNotification, openWindow }
  }

  it('shows a capacity alert with its Launch action and opens the ready tasks', async () => {
    const worker = loadPushWorker()
    const payload = {
      id: 'n1',
      kind: 'capacity_reset_soon',
      title: 'Codex weekly limit resets in 2 h · 38% unused',
      body: '4 ready tasks across 2 projects can use it.',
      place: 'Usage',
      url: '/settings/account/usage?account=a1',
      tag: 'a1',
      actions: [
        { action: 'open', title: 'Open' },
        { action: 'launch', title: 'Launch', url: '/settings/account/usage?account=a1&ready=1#ready-tasks' },
      ],
    }
    await worker.dispatch('push', { data: { json: () => payload } })
    expect(worker.showNotification).toHaveBeenCalledTimes(1)
    const [title, options] = worker.showNotification.mock.calls[0] as unknown as [string, ShownOptions]
    expect(title).toBe('Codex weekly limit resets in 2 h · 38% unused')
    expect(options.actions.map((action) => action.title)).toEqual(['Open', 'Launch'])

    const close = vi.fn()
    await worker.dispatch('notificationclick', { action: 'launch', notification: { close, data: options.data } })
    expect(close).toHaveBeenCalled()
    expect(worker.openWindow).toHaveBeenCalledWith(`${origin}/settings/account/usage?account=a1&ready=1#ready-tasks`)
  })

  it('fetches a push\'s words with its receipt, and shows a plain notification without them', async () => {
    const calls: { url: string; body: unknown }[] = []
    const worker = loadPushWorker(async (input, init) => {
      const body = JSON.parse(String(init?.body))
      calls.push({ url: input, body })
      if (body.event !== 'content') return new Response(null, { status: 204 })
      return new Response(JSON.stringify({ title: 'Ada in #general', body: 'Can you look?', place: 'Platform' }), {
        status: 200,
        headers: { 'content-type': 'application/json' },
      })
    })
    const push = { id: 'n2', kind: 'mention', url: '/projects/p1/channels/c1', tag: 'c1', actions: [], receipt: 'r-1' }
    await worker.dispatch('push', { data: { json: () => push } })
    const [title, options] = worker.showNotification.mock.calls[0] as unknown as [string, ShownOptions & { body: string }]
    expect(title).toBe('Ada in #general')
    expect(options.body).toBe('Platform · Can you look?')
    expect(calls[0]).toEqual({ url: `${origin}/api/v1/push-receipts`, body: { receipt: 'r-1', event: 'content' } })
    expect(calls.map((call) => (call.body as { event: string }).event)).toContain('shown')

    // A static host names the API's own origin: the receipt goes there.
    const split: string[] = []
    const apart = loadPushWorker(
      async (input) => {
        split.push(input)
        return new Response(null, { status: 204 })
      },
      { apiOrigin: 'https://api.workspace.example' },
    )
    await apart.dispatch('push', { data: { json: () => push } })
    expect(split[0]).toBe('https://api.workspace.example/api/v1/push-receipts')

    // Offline, or nothing to say: the push still shows, with no words.
    const offline = loadPushWorker(async () => {
      throw new Error('offline')
    })
    await offline.dispatch('push', { data: { json: () => push } })
    const [plain, plainOptions] = offline.showNotification.mock.calls[0] as unknown as [string, { body?: string }]
    expect(plain).toBe('Agent Workspace')
    expect(plainOptions.body).toBeUndefined()
  })

  it('never follows a link off the app and still shows a malformed push', async () => {
    const worker = loadPushWorker()
    await worker.dispatch('push', {
      data: { json: () => ({ title: 'Hi', url: 'https://evil.example/', actions: [{ action: 'launch', url: '//evil.example' }] }) },
    })
    const [, options] = worker.showNotification.mock.calls[0] as unknown as [string, ShownOptions]
    expect(options.data.url).toBe('/w/-/home')
    expect(options.actions).toHaveLength(1)
    await worker.dispatch('push', { data: { json: () => { throw new Error('bad') } } })
    expect(worker.showNotification).toHaveBeenLastCalledWith('Agent Workspace', expect.any(Object))
  })

  const approval = {
    id: 'n2',
    kind: 'request_raised',
    title: 'A run in #general needs your approval',
    body: 'Run npm install',
    url: '/projects/p1/threads/t1',
    tag: 'r1',
    actionToken: 'tok_123',
    actions: [
      { action: 'approve', title: 'Approve' },
      { action: 'deny', title: 'Deny' },
      { action: 'open', title: 'Open' },
    ],
  }

  it('approves from the notification with the push token, not the session', async () => {
    const fetch = vi.fn(async () => Response.json({ outcome: 'approved', href: '/projects/p1/threads/t1' }))
    const worker = loadPushWorker(fetch)
    await worker.dispatch('push', { data: { json: () => approval } })
    const [, options] = worker.showNotification.mock.calls[0] as unknown as [string, ShownOptions]
    expect(options.actions.map((action) => action.title)).toEqual(['Approve', 'Deny'])

    await worker.dispatch('notificationclick', { action: 'approve', notification: { close: vi.fn(), data: options.data } })
    const [url, init] = fetch.mock.calls[0] as unknown as [string, RequestInit]
    expect(url).toBe(`${origin}/api/v1/notification-actions`)
    expect(init.credentials).toBe('omit')
    expect(JSON.parse(String(init.body))).toEqual({ token: 'tok_123', action: 'approve' })
    expect(worker.showNotification).toHaveBeenLastCalledWith('Approved', expect.objectContaining({ tag: 'r1' }))
    expect(worker.openWindow).not.toHaveBeenCalled()
  })

  it('says when an action fails and opens the app on tap', async () => {
    const fetch = vi.fn(async () => Response.json({ error: { message: 'Not found.' } }, { status: 404 }))
    const worker = loadPushWorker(fetch)
    await worker.dispatch('push', { data: { json: () => approval } })
    const [, options] = worker.showNotification.mock.calls[0] as unknown as [string, ShownOptions]
    await worker.dispatch('notificationclick', { action: 'deny', notification: { close: vi.fn(), data: options.data } })
    const [title, failed] = worker.showNotification.mock.calls.at(-1) as unknown as [string, ShownOptions & { body: string }]
    expect(title).toBe('Not denied')
    expect(failed.body).toContain('answered already')
    expect(failed.data.url).toBe('/projects/p1/threads/t1')
  })

  it('opens the composer for Reply where there is no inline text field', async () => {
    const fetch = vi.fn(async () => Response.json({ outcome: 'replied', href: '/x' }))
    const worker = loadPushWorker(fetch)
    const mention = { ...approval, kind: 'mention', url: '/projects/p1/channels/c1#message-m1', actions: [{ action: 'reply', title: 'Reply', type: 'text' }] }
    await worker.dispatch('push', { data: { json: () => mention } })
    const [, options] = worker.showNotification.mock.calls[0] as unknown as [string, ShownOptions & { actions: { type?: string }[] }]
    expect(options.actions.map((action) => action.title)).toEqual(['Reply', 'Open'])
    expect(options.actions[0].type).toBe('text')

    await worker.dispatch('notificationclick', { action: 'reply', notification: { close: vi.fn(), data: options.data } })
    expect(fetch).not.toHaveBeenCalled()
    expect(worker.openWindow).toHaveBeenCalledWith(`${origin}/projects/p1/channels/c1?compose=1#message-m1`)

    await worker.dispatch('notificationclick', { action: 'reply', reply: ' On it ', notification: { close: vi.fn(), data: options.data } })
    const [, init] = fetch.mock.calls[0] as unknown as [string, RequestInit]
    expect(JSON.parse(String(init.body))).toEqual({ token: 'tok_123', action: 'reply', text: 'On it' })
  })

  it('shows no token buttons without a token', async () => {
    const worker = loadPushWorker()
    await worker.dispatch('push', { data: { json: () => ({ ...approval, actionToken: undefined }) } })
    const [, options] = worker.showNotification.mock.calls[0] as unknown as [string, ShownOptions]
    expect(options.actions.map((action) => action.title)).toEqual(['Open'])
  })
})
