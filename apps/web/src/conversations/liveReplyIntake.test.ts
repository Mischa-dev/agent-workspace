import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import { callOp } from '../api/ops'
import { createLiveStore } from '../realtime/liveStore'
import { liveReplyIntake } from './liveReplyIntake'

vi.mock('../api/ops', () => ({ callOp: vi.fn() }))

const id = (n: number) => `00000000-0000-7000-8000-00000000000${n}`
const wire = (at: number, words: string) => ({ conversationId: id(1), requestId: id(2), agentId: id(3), generation: 1, text: { at, words }, steps: [] })
const work = (draft: string) => ({ requestId: id(2), generation: 1, status: 'claimed', draft, progress: null, steps: [], stepCount: 0 })

function delayedRead() {
  let resolve!: (value: unknown) => void
  vi.mocked(callOp).mockReturnValueOnce(new Promise((done) => { resolve = done }) as never)
  return resolve
}

describe('taking in answers as they are written', () => {
  beforeEach(() => {
    vi.useFakeTimers()
  })
  afterEach(() => {
    vi.useRealTimers()
    vi.mocked(callOp).mockReset()
  })

  it('puts the frames of one painted frame together, and drops a malformed one', () => {
    const live = createLiveStore()
    const heard = vi.fn()
    live.subscribe(heard)
    const intake = liveReplyIntake(live)
    intake.hear(wire(0, 'It went '))
    intake.hear({ ...wire(0, 'x'), requestId: 'nonsense' })
    intake.hear(wire(8, 'well'))
    vi.advanceTimersByTime(20)
    expect(live.get().replies[id(2)].text).toBe('It went well')
    expect(heard).toHaveBeenCalledTimes(1)
    expect(callOp).not.toHaveBeenCalled()
  })

  it('reads the whole answer when words are missing, once a second at most', async () => {
    vi.mocked(callOp).mockResolvedValue(work('Everything so far') as never)
    const live = createLiveStore()
    const intake = liveReplyIntake(live)
    intake.hear(wire(40, 'the end'))
    vi.advanceTimersByTime(20)
    intake.hear(wire(60, 'and more'))
    await vi.advanceTimersByTimeAsync(20)
    expect(callOp).toHaveBeenCalledTimes(1)
    expect(live.get().replies[id(2)].text).toBe('Everything so far')
  })

  it('still reads the whole answer when a step or a line comes right after the missing words', async () => {
    vi.mocked(callOp).mockResolvedValue(work('Everything so far') as never)
    const live = createLiveStore()
    const intake = liveReplyIntake(live)
    intake.hear(wire(40, 'the end'))
    intake.hear({ ...wire(0, ''), text: undefined, progress: 'Reading the plan' })
    await vi.advanceTimersByTimeAsync(20)
    expect(callOp).toHaveBeenCalledTimes(1)
    expect(live.get().replies[id(2)].text).toBe('Everything so far')
  })

  it('forgets what it heard when the connection is lost, and a read that was on its way', async () => {
    const answer = delayedRead()
    const live = createLiveStore()
    const intake = liveReplyIntake(live)
    intake.hear(wire(40, 'the end'))
    vi.advanceTimersByTime(20)
    intake.reset()
    answer(work('From before'))
    await vi.advanceTimersByTimeAsync(0)
    expect(live.get().replies).toEqual({})
  })

  it('does not let a slow repair replace a newer draft from the same claim', async () => {
    const resolve = delayedRead()
    const live = createLiveStore()
    const intake = liveReplyIntake(live)
    intake.hear(wire(4, 'draft'))
    await vi.advanceTimersByTimeAsync(20)
    intake.hear(wire(0, 'Rewritten answer'))
    await vi.advanceTimersByTimeAsync(20)
    resolve(work('Old draft'))
    await vi.advanceTimersByTimeAsync(1_100)
    expect(live.get().replies[id(2)].text).toBe('Rewritten answer')
    expect(callOp).toHaveBeenCalledTimes(1)
  })

  it('repairs the last gap after the rate limit even if no further frame arrives', async () => {
    vi.mocked(callOp).mockResolvedValueOnce(work('First') as never).mockResolvedValueOnce(work('First, second, third') as never)
    const live = createLiveStore()
    const intake = liveReplyIntake(live)
    intake.hear(wire(2, 'rst'))
    await vi.advanceTimersByTimeAsync(20)
    intake.hear(wire(10, 'ond'))
    intake.hear(wire(15, 'third'))
    await vi.advanceTimersByTimeAsync(100)
    expect(callOp).toHaveBeenCalledTimes(1)
    await vi.advanceTimersByTimeAsync(1_000)
    expect(callOp).toHaveBeenCalledTimes(2)
    expect(live.get().replies[id(2)].text).toBe('First, second, third')
  })

  it('does not let a pre-disconnect read block the next connection’s first repair', async () => {
    const resolve = delayedRead()
    vi.mocked(callOp).mockResolvedValueOnce(work('New draft') as never)
    const live = createLiveStore()
    const intake = liveReplyIntake(live)
    intake.hear(wire(4, 'draft'))
    await vi.advanceTimersByTimeAsync(20)
    intake.reset()
    intake.hear(wire(4, 'draft'))
    await vi.advanceTimersByTimeAsync(20)
    expect(callOp).toHaveBeenCalledTimes(2)
    resolve(work('Old draft'))
    await vi.advanceTimersByTimeAsync(1_100)
    expect(live.get().replies[id(2)].text).toBe('New draft')
  })

  it('keeps the steps that changed while a draft was being read', async () => {
    const resolve = delayedRead()
    const live = createLiveStore()
    const intake = liveReplyIntake(live)
    const step = { id: 'sort', title: 'Sort the forms', at: '2026-12-10T12:40:00Z' }
    intake.hear(wire(4, 'draft'))
    await vi.advanceTimersByTimeAsync(20)
    intake.hear({ ...wire(0, ''), text: undefined, progress: 'Counting', stepCount: 2, steps: [{ ...step, state: 'done' }, { ...step, id: 'count', state: 'running' }] })
    await vi.advanceTimersByTimeAsync(20)
    resolve({ ...work('New draft'), progress: 'Sorting', stepCount: 1, steps: [{ ...step, state: 'running', detail: 'By site' }] })
    await vi.advanceTimersByTimeAsync(20)
    expect(live.get().replies[id(2)]).toMatchObject({
      text: 'New draft', progress: 'Counting', stepCount: 2,
      steps: [{ id: 'sort', state: 'done', detail: 'By site' }, { id: 'count', state: 'running' }],
    })
  })

  it('still reads a newer claim’s missing words if an old frame follows in the same paint', async () => {
    vi.mocked(callOp).mockResolvedValue({ ...work('Second claim'), generation: 2 } as never)
    const live = createLiveStore()
    const intake = liveReplyIntake(live)
    intake.hear({ ...wire(4, 'claim'), generation: 2 })
    intake.hear(wire(0, 'First claim'))
    await vi.advanceTimersByTimeAsync(20)
    expect(live.get().replies[id(2)]).toMatchObject({ generation: 2, text: 'Second claim' })
  })

  it.each(['reset', 'replaced'])('cancels a queued reread when the draft is %s', async (end) => {
    vi.mocked(callOp).mockResolvedValue(work('First') as never)
    const live = createLiveStore()
    const intake = liveReplyIntake(live)
    intake.hear(wire(2, 'rst'))
    await vi.advanceTimersByTimeAsync(20)
    intake.hear(wire(10, 'ond'))
    await vi.advanceTimersByTimeAsync(20)
    if (end === 'reset') intake.reset()
    else intake.hear(wire(0, 'Second'))
    await vi.advanceTimersByTimeAsync(1_100)
    expect(callOp).toHaveBeenCalledTimes(1)
    expect(live.get().replies[id(2)]?.text).toBe(end === 'reset' ? undefined : 'Second')
  })
})
