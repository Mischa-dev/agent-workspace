import { describe, expect, it } from 'vitest'

import { offerWords, waitingWords, type WaitingTask } from './waitingModel'

const task = (change: Partial<WaitingTask>): WaitingTask => ({ taskId: 't', since: '2026-12-18T10:00:00Z', openSubtasks: 0, openCriteria: 0, waitingOn: null, person: null, pullRequest: null, live: null, ...change })

describe('offerWords', () => {
  it('says who has it in hand, and when nobody does', () => {
    const asked = { id: 'a', name: 'Codex', looking: false }
    expect(offerWords({ state: 'open', wantedFor: 'work', asked: null })).toBe('Finding someone for this')
    expect(offerWords({ state: 'open', wantedFor: 'work', asked })).toBe('Asking Codex to take this')
    expect(offerWords({ state: 'open', wantedFor: 'check', asked: { ...asked, looking: true } })).toBe('Codex is checking this')
    expect(offerWords({ state: 'nobody', wantedFor: 'work', asked: null })).toBe('No agent could take this')
  })
})

describe('waitingWords', () => {
  it('says “Needs you” only to the person it waits on', () => {
    const waiting = task({ waitingOn: 'person', person: { id: 'mira', name: 'Mira' } })
    expect(waitingWords(waiting, 'mira')).toMatchObject({ label: 'Needs you', tone: 'warning' })
    expect(waitingWords(waiting, 'jon')).toMatchObject({ label: 'Waiting on Mira', tone: 'muted' })
  })

  it('names a pull request whose checks fail', () => {
    const pullRequest = { id: 'p', number: 12, url: 'https://example.com/12', checks: 'failure' }
    expect(waitingWords(task({ waitingOn: 'pull_request', pullRequest }), 'me')).toMatchObject({ label: 'Checks failing', sentence: 'Waiting on pull request #12, whose checks are failing' })
    expect(waitingWords(task({ waitingOn: 'pull_request', pullRequest: null }), 'me')?.sentence).toBe('Waiting on pull request')
  })

  it('counts in plain words', () => {
    expect(waitingWords(task({ waitingOn: 'subtasks', openSubtasks: 1 }), 'me')?.sentence).toBe('Waiting on 1 open subtask')
    expect(waitingWords(task({ waitingOn: 'criteria', openCriteria: 1 }), 'me')?.sentence).toBe('Waiting on 1 unticked criterion')
    expect(waitingWords(task({ waitingOn: 'criteria', openCriteria: 3 }), 'me')?.sentence).toBe('Waiting on 3 unticked criteria')
  })

  it('says nothing for a task that waits on nothing, or whose block its card already shows', () => {
    expect(waitingWords(task({}), 'me')).toBeNull()
    expect(waitingWords(task({ waitingOn: 'blocked' }), 'me')).toBeNull()
  })
})
