import { describe, expect, it } from 'vitest'

import { READY_MADE, asksOnly, fixText, jobMark, keptConversation, lastRunHref, type Job } from './jobModel'

describe('standing jobs', () => {
  it('opens a DM at the answer, and a channel at the question its replies hang under', () => {
    const lastRun = { id: 'r', at: '2026-12-21T08:00:00Z', messageId: 'question', answerMessageId: 'answer' }
    expect(lastRunHref({ conversation: { id: 'talk', kind: 'dm' }, lastRun } as Pick<Job, 'conversation' | 'lastRun'>)).toMatch(/\/talk#message-answer$/)
    expect(lastRunHref({ conversation: { id: 'chan', kind: 'channel', spaceId: 'space' }, lastRun } as Pick<Job, 'conversation' | 'lastRun'>)).toMatch(/\/chan#message-question$/)
    expect(lastRunHref({ conversation: { id: 'talk', kind: 'dm' }, lastRun: { id: 'r', at: lastRun.at } } as Pick<Job, 'conversation' | 'lastRun'>)).toBeNull()
  })

  it('only offers the short form for a job that asks one agent one thing', () => {
    const job = { does: ['ask_agent'], asks: { id: 'agent', name: 'Rook' }, conversation: { id: 'talk', kind: 'dm' } }
    expect(asksOnly(job)).toBe(true)
    expect(asksOnly({ ...job, does: ['ask_agent', 'notify'] })).toBe(false)
    expect(asksOnly({ ...job, conversation: undefined })).toBe(false)
  })

  it('keeps talking where it did when it is edited', () => {
    const job = (kind: string) => ({ asks: { id: 'rook', name: 'Rook' }, conversation: { id: 'talk', kind } }) as Pick<Job, 'asks' | 'conversation'>
    expect(keptConversation(job('group'), 'rook')).toBe('talk')
    expect(keptConversation(job('group'), 'wren')).toBe('talk')
    expect(keptConversation(job('thread'), 'rook')).toBe('talk')
    expect(keptConversation(job('dm'), 'rook')).toBe('talk')
    // Another agent's answers don't belong in this one's DM, and a channel is chosen in the form.
    expect(keptConversation(job('dm'), 'wren')).toBeNull()
    expect(keptConversation(job('channel'), 'rook')).toBeNull()
    expect(keptConversation(undefined, 'rook')).toBeNull()
  })

  it('marks only what isn’t as it should be', () => {
    expect(jobMark({ state: 'fine', enabled: true })).toBeNull()
    expect(jobMark({ state: 'new', enabled: true })).toBeNull()
    expect(jobMark({ state: 'failed', enabled: true })?.label).toBe('Failed')
    expect(jobMark({ state: 'failed', enabled: false })?.label).toBe('Turned off')
  })

  it('tells whoever fixes it what went wrong and what the job is', () => {
    const text = fixText({ name: 'What changed', problem: 'Nobody picked it up.', prompt: 'Tell me what changed.' })
    expect(text).toContain('“What changed” failed: Nobody picked it up.')
    expect(text).toContain('Tell me what changed.')
  })

  it('names the project in every ready-made job that is about one', () => {
    for (const ready of READY_MADE) expect(ready.prompt.includes('{project}'), ready.id).toBe(ready.project ?? false)
  })
})
