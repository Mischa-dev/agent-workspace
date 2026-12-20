import { describe, expect, it, vi } from 'vitest'

import { answer, frameHeight, isHello, MARK, MAX_FRAME_HEIGHT, MIN_FRAME_HEIGHT, parseRequest, readTokens, requestBudget, type BridgeHost } from './bridge'

function host(over: Partial<BridgeHost> = {}): BridgeHost {
  return {
    read: vi.fn(async () => ({ name: 'budget', rows: [] })),
    stateGet: vi.fn(async () => null),
    stateSet: vi.fn(async () => ({ saved: true })),
    respond: vi.fn(async () => ({ channel: 'answers' })),
    vote: vi.fn(async () => ({ id: 'pick' })),
    polls: vi.fn(async () => []),
    open: vi.fn(async () => ({ opened: true })),
    resize: vi.fn(async (height: number) => ({ height })),
    ...over,
  }
}

const open = { take: () => true }

describe('the hello a frame sends', () => {
  it('is heard only with the mark, the type and an interface this viewer speaks', () => {
    expect(isHello({ mark: MARK, type: 'hello', interface: 1 })).toBe(true)
    expect(isHello({ mark: MARK, type: 'hello', interface: 2 })).toBe(false)
    expect(isHello({ mark: 'something-else', type: 'hello', interface: 1 })).toBe(false)
    expect(isHello({ mark: MARK, type: 'port', interface: 1 })).toBe(false)
    expect(isHello('hello')).toBe(false)
    expect(isHello(null)).toBe(false)
    expect(isHello([MARK])).toBe(false)
  })
})

describe('a request from a bundle', () => {
  it('needs a whole-number id and a short method name', () => {
    expect(parseRequest({ id: 3, method: 'read', params: { name: 'budget' } })).toEqual({ id: 3, method: 'read', params: { name: 'budget' } })
    expect(parseRequest({ id: 3, method: 'polls' })).toEqual({ id: 3, method: 'polls', params: {} })
    expect(parseRequest({ id: 3, method: 'polls', params: ['x'] })).toEqual({ id: 3, method: 'polls', params: {} })
    expect(parseRequest({ id: '3', method: 'read' })).toBeNull()
    expect(parseRequest({ id: 1.5, method: 'read' })).toBeNull()
    expect(parseRequest({ id: 1, method: 'x'.repeat(41) })).toBeNull()
    expect(parseRequest({ id: 1 })).toBeNull()
    expect(parseRequest(null)).toBeNull()
  })

  it('reaches the one thing its method names, with checked text', async () => {
    const mine = host()
    expect(await answer(mine, { id: 1, method: 'read', params: { name: 'budget' } }, open)).toEqual({ id: 1, ok: true, result: { name: 'budget', rows: [] } })
    expect(mine.read).toHaveBeenCalledWith('budget')
    await answer(mine, { id: 2, method: 'vote', params: { poll: 'pick', choice: 'a' } }, open)
    expect(mine.vote).toHaveBeenCalledWith('pick', 'a')
    await answer(mine, { id: 3, method: 'state.set', params: { key: 'draft' } }, open)
    expect(mine.stateSet).toHaveBeenCalledWith('draft', null)
    await answer(mine, { id: 4, method: 'respond', params: { channel: 'answers', payload: { q1: 'yes' } } }, open)
    expect(mine.respond).toHaveBeenCalledWith('answers', { q1: 'yes' })
  })

  it('is refused when its text is missing, not text or too long', async () => {
    const mine = host()
    for (const params of [{}, { name: 7 }, { name: '' }, { name: 'n'.repeat(61) }]) {
      const reply = await answer(mine, { id: 1, method: 'read', params }, open)
      expect(reply).toMatchObject({ ok: false, error: { code: 'invalid_request' } })
    }
    expect(mine.read).not.toHaveBeenCalled()
  })

  it('is refused when the method is not on the list', async () => {
    const mine = host()
    for (const method of ['fetch', 'eval', 'navigate', 'constructor', '__proto__']) {
      expect(await answer(mine, { id: 1, method, params: {} }, open)).toMatchObject({ ok: false, error: { code: 'unknown_method' } })
    }
  })

  it('gets back the outcome and its sentence when the server refuses, and nothing else', async () => {
    const refused = Object.assign(new Error('You can’t vote here.'), { code: 'permission_denied', status: 403, body: { secret: 'x' }, stack: 'at …' })
    const reply = await answer(host({ vote: async () => Promise.reject(refused) }), { id: 9, method: 'vote', params: { poll: 'pick', choice: 'a' } }, open)
    expect(reply).toEqual({ id: 9, ok: false, error: { code: 'permission_denied', message: 'You can’t vote here.' } })
    const odd = await answer(host({ polls: async () => Promise.reject('boom') }), { id: 10, method: 'polls', params: {} }, open)
    expect(odd).toEqual({ id: 10, ok: false, error: { code: 'failed', message: 'The workspace couldn’t do that.' } })
  })
})

describe('how often a frame may ask', () => {
  it('refuses past the limit and allows again once the window has passed', () => {
    let now = 1_000
    const budget = requestBudget(3, 10_000, () => now)
    expect([budget.take(), budget.take(), budget.take(), budget.take()]).toEqual([true, true, true, false])
    now += 10_001
    expect(budget.take()).toBe(true)
  })

  it('refuses a request over the limit without reaching the server, but still resizes', async () => {
    const mine = host()
    const spent = { take: () => false }
    expect(await answer(mine, { id: 1, method: 'read', params: { name: 'budget' } }, spent)).toMatchObject({ ok: false, error: { code: 'rate_limited' } })
    expect(mine.read).not.toHaveBeenCalled()
    expect(await answer(mine, { id: 2, method: 'resize', params: { height: 300 } }, spent)).toEqual({ id: 2, ok: true, result: { height: 300 } })
  })
})

describe('a frame’s height', () => {
  it('is what was asked, within the limits', () => {
    expect(frameHeight(300.2)).toBe(301)
    expect(frameHeight(1)).toBe(MIN_FRAME_HEIGHT)
    expect(frameHeight(1e9)).toBe(MAX_FRAME_HEIGHT)
    expect(frameHeight(Number.NaN)).toBeNull()
    expect(frameHeight(Number.POSITIVE_INFINITY)).toBeNull()
    expect(frameHeight('300')).toBeNull()
  })

  it('refuses a resize that names no number', async () => {
    const mine = host()
    expect(await answer(mine, { id: 1, method: 'resize', params: { height: '100%' } }, open)).toMatchObject({ ok: false, error: { code: 'invalid_request' } })
    expect(mine.resize).not.toHaveBeenCalled()
  })
})

describe('the colours a bundle is given', () => {
  it('are plain colour values only', () => {
    const values: Record<string, string> = {
      '--content-bg': ' oklch(0.995 0.002 280) ',
      '--surface-sunken': '#f4f4f6',
      '--content-fg': 'url(https://example.test/x)',
      '--content-fg-muted': 'color-mix(in oklch, var(--danger) 88%, black)',
      '--content-border': 'rgb(1 2 3); background: url(x)',
      '--accent': '',
    }
    const tokens = readTokens({ getPropertyValue: (name: string) => values[name] ?? '' })
    expect(tokens).toEqual({ bg: 'oklch(0.995 0.002 280)', surface: '#f4f4f6' })
  })
})
