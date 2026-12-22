import { describe, expect, it } from 'vitest'

import { answerNow, hear, NO_REPLIES, parseLiveFrame, setRight, withSteps, workedFor, type LiveFrame, type LiveStep } from './liveReplies'

const CONVERSATION = '019f0000-0000-7000-8000-000000000001'
const REQUEST = '019f0000-0000-7000-8000-000000000002'
const AGENT = '019f0000-0000-7000-8000-000000000003'

const frame = (over: Partial<LiveFrame> = {}): LiveFrame => ({
  conversationId: CONVERSATION,
  requestId: REQUEST,
  agentId: AGENT,
  generation: 1,
  text: null,
  stepCount: null,
  steps: [],
  ...over,
})
const step = (id: string, over: Partial<LiveStep> = {}): LiveStep => ({ id, title: `Step ${id}`, kind: null, state: 'running', at: '2026-12-21T10:00:00Z', endedAt: null, ...over })
const nothing = { generation: 1, draft: null, progress: null, steps: [], stepCount: 0 }

describe('an answer heard as it is written', () => {
  it('puts words where the frame says, replacing what the agent took back', () => {
    const first = hear(NO_REPLIES, frame({ text: { at: 0, words: 'It went wel' } }), 1)
    const second = hear(first.replies, frame({ text: { at: 10, words: 'll.' } }), 2)
    expect(second.gap).toBe(false)
    expect(second.replies[REQUEST].text).toBe('It went well.')
    const third = hear(second.replies, frame({ text: { at: 3, words: 'failed.' } }), 3)
    expect(third.replies[REQUEST].text).toBe('It failed.')
  })

  it('says when words before a frame are missing, and is set right by the whole answer', () => {
    const heard = hear(NO_REPLIES, frame({ text: { at: 40, words: 'the end' } }), 1)
    expect(heard.gap).toBe(true)
    // Until then the page shows what the timeline had, not a fragment.
    expect(answerNow({ ...nothing, draft: 'What the timeline had' }, heard.replies[REQUEST]).text).toBe('What the timeline had')
    const right = setRight(heard.replies, { requestId: REQUEST, generation: 1, draft: 'All of it', progress: null, steps: [], stepCount: 0 }, 2)
    expect(hear(right, frame({ text: { at: 9, words: ', more' } }), 3)).toMatchObject({ gap: false, replies: { [REQUEST]: { text: 'All of it, more' } } })
  })

  it('starts over with a new claim and ignores an old one', () => {
    let { replies } = hear(NO_REPLIES, frame({ text: { at: 0, words: 'First try' }, steps: [step('a')] }), 1)
    ;({ replies } = hear(replies, frame({ generation: 2, text: { at: 0, words: 'Again' } }), 2))
    expect(replies[REQUEST]).toMatchObject({ text: 'Again', steps: [], generation: 2 })
    expect(hear(replies, frame({ generation: 1, text: { at: 0, words: 'late' } }), 3).replies).toBe(replies)
    expect(answerNow({ ...nothing, draft: 'First try' }, replies[REQUEST]).text).toBe('Again')
  })

  it('names the step going on, and says it writes once only words come', () => {
    let { replies } = hear(NO_REPLIES, frame({ progress: 'Reading the notes', steps: [step('a')], stepCount: 7 }), 1)
    expect(answerNow(nothing, replies[REQUEST])).toMatchObject({ doing: 'Reading the notes', stepCount: 7 })
    ;({ replies } = hear(replies, frame({ steps: [step('a', { state: 'done' })] }), 2))
    ;({ replies } = hear(replies, frame({ text: { at: 0, words: 'So' } }), 3))
    expect(answerNow(nothing, replies[REQUEST]).doing).toBe('Writing')
  })

  it('changes a step in place', () => {
    expect(withSteps([step('a'), step('b')], [step('a', { state: 'failed' }), step('c')]).map((one) => `${one.id}:${one.state}`)).toEqual(['a:failed', 'b:running', 'c:running'])
  })

  it('drops malformed frames', () => {
    const wire = { conversationId: CONVERSATION, requestId: REQUEST, agentId: AGENT, generation: 1 }
    expect(parseLiveFrame({ ...wire, text: { at: 0, words: 'ok' } })).toMatchObject({ text: { at: 0, words: 'ok' } })
    expect(parseLiveFrame({ ...wire, text: { at: -1, words: 'ok' } })).toBeNull()
    expect(parseLiveFrame({ ...wire, text: { at: 0, words: '\u0000' } })).toBeNull()
    expect(parseLiveFrame({ ...wire, requestId: 'x' })).toBeNull()
  })

  it('says how long work took', () => {
    expect([0, 8, 119, 3_900, 7_200].map(workedFor)).toEqual(['1s', '8s', '2m', '1h 5m', '2h'])
  })
})
