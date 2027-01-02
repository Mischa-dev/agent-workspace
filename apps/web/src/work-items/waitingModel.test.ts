import { describe, expect, it } from 'vitest'

import { lookWords, teamWords, waitingWords, type TeamLook, type WaitingTask } from './waitingModel'

const task = (change: Partial<WaitingTask>): WaitingTask => ({ taskId: 't', since: '2026-12-18T10:00:00Z', openSubtasks: 0, openCriteria: 0, waitingOn: null, person: null, pullRequest: null, live: null, team: null, ...change })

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

describe('teamWords', () => {
  const team = (wantedFor: TeamLook['wantedFor'], ...states: Array<TeamLook['agents'][number]['state']>): TeamLook => ({
    wantedFor,
    since: '2027-01-02T10:00:00Z',
    agents: states.map((state, index) => ({ id: String(index), name: ['Ada', 'Bo', 'Cy', 'Di'][index], state })),
  })

  it('says who is on it before who was told', () => {
    expect(teamWords(team('check', 'told', 'looking')).sentence).toBe('Bo is taking a second look')
    expect(teamWords(team('check', 'told', 'told')).sentence).toBe('Waiting for a second look, 2 agents were told')
    expect(teamWords(team('check', 'told', 'answered', 'left_it')).sentence).toBe('Bo took a second look')
    expect(teamWords(team('work', 'looking', 'looking', 'looking')).sentence).toBe('Ada, Bo and 1 more are looking at this')
  })

  it('offers to tell them again only once nobody is still deciding', () => {
    expect(teamWords(team('work', 'told', 'left_it'))).toMatchObject({ sentence: 'Nobody has this yet, 2 agents were told', open: true })
    expect(teamWords(team('work', 'missed', 'left_it'))).toMatchObject({ sentence: 'Nobody took this, 2 agents were told', open: false })
  })

  it('speaks for a review nobody was asked to do by name', () => {
    expect(waitingWords(task({ waitingOn: 'nobody', team: team('check', 'looking') }), 'me')?.label).toBe('Ada is checking')
    expect(waitingWords(task({ waitingOn: 'person', person: { id: 'me', name: 'Me' }, team: team('check', 'looking') }), 'me')?.label).toBe('Needs you')
  })

  it('gives an agent’s own reason for leaving it', () => {
    expect(lookWords({ id: 'a', name: 'Ada', state: 'left_it', words: 'Not my field' })).toBe('left it to others: “Not my field”')
  })
})
