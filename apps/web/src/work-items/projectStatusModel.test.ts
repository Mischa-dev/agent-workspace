import { describe, expect, it } from 'vitest'

import { healthTone, updateHealth } from './projectStatusModel'

describe('project status', () => {
  it('reads a health by key or label', () => {
    expect(healthTone('at_risk')).toBe('warning')
    expect(healthTone('Off track')).toBe('danger')
    expect(healthTone('on_track')).toBe('success')
    expect(healthTone(null)).toBe('muted')
  })

  it('tells an old update as what it was', () => {
    const now = Date.parse('2026-12-21T12:00:00Z')
    expect(updateHealth({ health: 'On track', postedAt: '2026-12-15T12:00:00Z' }, now)).toEqual({ label: 'On track', tone: 'success' })
    expect(updateHealth({ health: 'On track', postedAt: '2026-12-01T12:00:00Z' }, now)).toEqual({ label: 'Was on track', tone: 'muted' })
    expect(updateHealth({ health: null, postedAt: '2026-12-01T12:00:00Z' }, now)).toBeNull()
  })
})
