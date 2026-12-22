import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import { callOp } from '../api/ops'
import { createLiveStore } from '../realtime/liveStore'
import { liveReplyIntake } from './liveReplyIntake'

vi.mock('../api/ops', () => ({ callOp: vi.fn() }))

const id = (n: number) => `00000000-0000-7000-8000-00000000000${n}`
const wire = (at: number, words: string) => ({ conversationId: id(1), requestId: id(2), agentId: id(3), generation: 1, text: { at, words }, steps: [] })
const work = (draft: string) => ({ requestId: id(2), generation: 1, status: 'claimed', draft, progress: null, steps: [], stepCount: 0 })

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
    let answer: (value: unknown) => void = () => undefined
    vi.mocked(callOp).mockReturnValue(new Promise((resolve) => (answer = resolve)) as never)
    const live = createLiveStore()
    const intake = liveReplyIntake(live)
    intake.hear(wire(40, 'the end'))
    vi.advanceTimersByTime(20)
    intake.reset()
    answer(work('From before'))
    await vi.advanceTimersByTimeAsync(0)
    expect(live.get().replies).toEqual({})
  })
})
