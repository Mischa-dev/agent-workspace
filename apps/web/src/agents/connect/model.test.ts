import { describe, expect, it } from 'vitest'

import { computersOf, freeHandle, handleFrom, helloStage, LISTEN_MS, PATIENCE_MS, whatHoldsItUp, wroteInstead, type HostRow } from './model'

const host = (change: Partial<Record<keyof HostRow, unknown>> = {}) =>
  ({
    id: 'h1',
    name: 'Laptop',
    status: 'active',
    canManage: true,
    capabilities: { linkedComputer: true },
    owner: { kind: 'person', name: 'Ana' },
    describedAgents: [
      { hostAgentRef: 'coder', name: 'Coder', program: { title: 'Coder', version: '1.2' } },
      { hostAgentRef: 'helper:work', name: 'work', program: { title: 'Helper' }, problem: 'Helper isn’t signed in.' },
      { name: 'no reference' },
    ],
    agents: [],
    ...change,
  }) as unknown as HostRow

const settings = (runsOn: Record<string, unknown>, reach = 'unknown') =>
  ({ displayName: 'Rook', reach, runsOn }) as unknown as Parameters<typeof whatHoldsItUp>[0]

describe('handles', () => {
  it('come from names people type', () => {
    expect(handleFrom('Ada’s Helper!')).toBe('ada-s-helper')
    expect(handleFrom('Zoë')).toBe('zoe')
    expect(handleFrom('--x--')).toBe('x-agent')
    expect(handleFrom('你好')).toBe('')
    expect(handleFrom('a'.repeat(60))).toHaveLength(32)
  })

  it('step past the ones in use and stay short enough', () => {
    expect(freeHandle('coder', new Set())).toBe('coder')
    expect(freeHandle('coder', new Set(['coder', 'coder-2']))).toBe('coder-3')
    expect(freeHandle('a'.repeat(32), new Set(['a'.repeat(32)]))).toHaveLength(32)
  })
})

describe('linked computers', () => {
  it('offer what nobody was given yet, with what is wrong', () => {
    const given = { hostAgentRef: 'coder', status: 'active' }
    const [computer] = computersOf([
      host({ agents: [given] }),
      host({ capabilities: {} }),
      host({ status: 'revoked' }),
    ])
    expect(computer.free.map((place) => [place.name, place.program, place.problem])).toEqual([
      ['work', 'Helper', 'Helper isn’t signed in.'],
    ])
    expect(computersOf([host({ agents: [{ ...given, status: 'gone' }] })])[0].free).toHaveLength(2)
  })
})

describe('a new agent’s hello', () => {
  it('is done only when it answered', () => {
    expect(helloStage(undefined)).toBe('signing_in')
    expect(helloStage(settings({}))).toBe('signing_in')
    expect(helloStage(settings({}, 'online'))).toBe('answering')
    // The computer being in touch says nothing yet about the agent on it.
    expect(helloStage(settings({ kind: 'computer' }, 'online'))).toBe('starting')
    expect(helloStage(settings({ helloAnsweredAt: '2026-12-21T00:00:00Z' }))).toBe('done')
  })

  it('for an app that runs when it’s called, is done only when a call started it', () => {
    const call = { help: 'Open the routine.', set: false, proven: false }
    const app = (startCall: Record<string, unknown>, more: Record<string, unknown> = {}) =>
      settings({ kind: 'app', startCall: { ...call, ...startCall }, ...more }, 'online')
    expect(helloStage(settings({ kind: 'nothing', startCall: call }))).toBe('signing_in')
    // It answered while someone was talking to it there, which proves nothing.
    expect(helloStage(app({}, { helloAnsweredAt: '2027-01-01T00:00:00Z' }))).toBe('calling')
    expect(helloStage(app({ set: true }, { helloAnsweredAt: '2027-01-01T00:00:00Z' }))).toBe('starting')
    expect(helloStage(app({ set: true, proven: true }))).toBe('done')
    const at = { linkEndsAt: null, now: 1_000_000, waitedMs: 0 }
    expect(whatHoldsItUp(app({}), { ...at, waitedMs: PATIENCE_MS })).toBeNull()
    expect(whatHoldsItUp(app({ set: true }), at)).toBeNull()
    expect(whatHoldsItUp(app({ set: true }), { ...at, waitedMs: PATIENCE_MS })?.fix).toBe('start_call')
    // Moved from another app whose call is still set: its message to paste comes first.
    const moved = settings({ kind: 'nothing', startCall: { ...call, set: true, problem: 'the receiver refused the call' } })
    expect(helloStage(moved)).toBe('signing_in')
    expect(whatHoldsItUp(moved, at)).toBeNull()
    const failed = whatHoldsItUp(app({ set: true, problem: 'the receiver refused the call' }), at)
    expect(failed?.fix).toBe('start_call')
    expect(failed?.words).toContain('the receiver refused the call. Check')
  })

  const at = { linkEndsAt: null, now: 1_000_000, waitedMs: 0 }
  it('says nothing while most would still be starting', () => {
    expect(whatHoldsItUp(settings({ kind: 'app' }), at)).toBeNull()
    expect(whatHoldsItUp(settings({ kind: 'app' }), { ...at, waitedMs: PATIENCE_MS })).not.toBeNull()
  })

  it('passes on what it wrote instead of an answer', () => {
    const message = (id: string, authorId: string, text: string) => ({ id, authorId, text })
    const messages = [message('1', 'rook', 'Before'), message('2', 'ana', 'Hi!'), message('3', 'rook', 'Welcome'), message('4', 'rook', 'Something\n  went wrong.')]
    const wrote = wroteInstead(messages, 'rook', '2')
    expect(wrote).toBe('Something went wrong.')
    expect(wroteInstead(messages.slice(0, 2), 'rook', '2')).toBeNull()
    expect(whatHoldsItUp(settings({ kind: 'computer', inTouch: true }), { ...at, wrote })).toBeNull()
    expect(whatHoldsItUp(settings({ kind: 'computer', inTouch: true }), { ...at, wrote, waitedMs: LISTEN_MS })?.words).toContain('“Something went wrong.”')
  })

  it('says at once what the computer knows', () => {
    const words = (runsOn: Record<string, unknown>) => whatHoldsItUp(settings(runsOn), at)?.words
    expect(words({ kind: 'computer', name: 'Laptop', inTouch: true, problem: 'it isn’t signed in.' })).toBe('Laptop says: it isn’t signed in.')
    expect(words({ kind: 'computer', name: 'Laptop', inTouch: false })).toContain('Laptop isn’t in touch')
  })

  it('offers a new message once the old one ran out, and to ask again when it only signed in', () => {
    const over = { ...at, linkEndsAt: new Date(at.now - 1).toISOString() }
    expect(whatHoldsItUp(settings({ kind: 'app' }), over)?.fix).toBe('new_message')
    expect(whatHoldsItUp(settings({ kind: 'app' }, 'online'), { ...over, waitedMs: PATIENCE_MS })?.fix).toBe('ask_again')
    expect(whatHoldsItUp(settings({ helloAnsweredAt: 'then' }), { ...over, waitedMs: PATIENCE_MS })).toBeNull()
  })
})
