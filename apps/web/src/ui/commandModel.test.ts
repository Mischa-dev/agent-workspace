import { describe, expect, it } from 'vitest'

import { matchScore } from './commandModel'

describe('what the command menu matches (AWD-348)', () => {
  it('finds a command by the first letters of its words, but not by a whole word scattered through it', () => {
    expect(matchScore('Go to settings', 'gs')).toBeGreaterThan(0)
    expect(matchScore('Create task in Fleet Telemetry & Release Engineering', 'amara')).toBe(0)
    expect(matchScore('Create task in Fleet Telemetry & Release Engineering', 'telem')).toBeGreaterThan(0)
  })
})
