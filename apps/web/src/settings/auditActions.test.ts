import { describe, expect, it } from 'vitest'

import { actionPhrase, actionSentence, derivedPhrase } from './auditActions'

describe('audit action words', () => {
  it('reads a written phrase, the same for a change made over MCP', () => {
    expect(actionPhrase('work_item.created')).toBe('created a task')
    expect(actionPhrase('work_item.mcp_created')).toBe('created a task')
    expect(actionPhrase('nothing.like_this')).toBeNull()
  })

  it('reads an event name with no phrase off its shape', () => {
    expect(derivedPhrase('label.created')).toBe('created a label')
    expect(derivedPhrase('agent.paused')).toBe('paused an agent')
    expect(derivedPhrase('sheet.updated')).toBe('changed a sheet')
    expect(derivedPhrase('thread.status_changed')).toBe('changed a thread’s status')
    expect(derivedPhrase('workspace.updated')).toBe('changed the workspace')
    expect(derivedPhrase('budgets.changed')).toBe('changed budgets')
  })

  it('has no words for a name that does not end in what happened', () => {
    expect(derivedPhrase('run.activity')).toBeNull()
    expect(derivedPhrase('message_send')).toBeNull()
    expect(actionSentence('run.activity')).toBe('Other change')
    expect(actionSentence('label.created')).toBe('Created a label')
  })
})
