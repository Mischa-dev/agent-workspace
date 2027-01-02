import { describe, expect, it } from 'vitest'

import { agendaGroup, canMoveTo, feedbackSummary, groupAgenda, nextStages } from './opportunityModel'

const NOW = Date.parse('2026-12-16T12:00:00Z')

describe('the agenda', () => {
  it('puts what was suggested first and leaves closed ones out', () => {
    expect(agendaGroup({ stage: 'suggested', closed: false, wait: null }, NOW)).toBe('suggested')
    expect(agendaGroup({ stage: 'investigating', closed: false, wait: null }, NOW)).toBe('working')
    expect(agendaGroup({ stage: 'done', closed: true, wait: null }, NOW)).toBeNull()
  })

  it('keeps an eye on what waits, until its time has passed', () => {
    const waiting = { stage: 'revisit' as const, closed: false, wait: { until: '2026-12-20T00:00:00Z', note: '' } }
    expect(agendaGroup(waiting, NOW)).toBe('watching')
    expect(agendaGroup({ ...waiting, wait: { until: '2026-12-01T00:00:00Z', note: '' } }, NOW)).toBe('reconsidering')
    expect(agendaGroup({ stage: 'noticed', closed: false, wait: { event: 'task.updated', note: '' } }, NOW)).toBe('watching')
    expect(agendaGroup({ stage: 'checked', closed: false, wait: null }, NOW)).toBe('curious')
  })

  it('groups in order and drops empty groups', () => {
    const groups = groupAgenda(
      [
        { stage: 'noticed' as const, closed: false, wait: null },
        { stage: 'suggested' as const, closed: false, wait: null },
      ],
      NOW,
    )
    expect(groups.map((group) => group.id)).toEqual(['suggested', 'curious'])
  })
})

describe('moves and feedback', () => {
  it('offers reopening a closed one and nothing for a promoted one', () => {
    expect(nextStages('dismissed')).toEqual(['noticed'])
    expect(nextStages('promoted')).toEqual([])
    expect(nextStages('noticed')).toContain('investigating')
    expect(nextStages('suggested')).not.toContain('suggested')
  })

  it('never offers to put one back to expired or promoted', () => {
    expect(canMoveTo('expired')).toBe(false)
    expect(canMoveTo('promoted')).toBe(false)
    expect(canMoveTo('dismissed')).toBe(true)
  })

  it('says feedback in a line', () => {
    expect(feedbackSummary({ interest: 'yes', timing: 'too_late', permission: 'just_do' })).toBe('Worth it · Too late · Just do it')
  })
})
