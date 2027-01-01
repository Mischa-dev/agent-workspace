import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import { dueDateLabels, formatDateLabel } from './dateModel'
import { dayKey, dayLabel, eventLabel, formatFullDate, formatRelative, formatShortDate, formatTime } from './time'

describe('timeline time formatting', () => {
  beforeEach(() => vi.stubEnv('TZ', 'UTC'))
  afterEach(() => vi.unstubAllEnvs())

  it('returns empty display values for invalid timestamps', () => {
    expect(formatTime('not-a-date')).toBe('')
    expect(formatFullDate('not-a-date')).toBe('')
    expect(dayLabel('not-a-date')).toBe('')
    expect(dayKey('not-a-date')).toBe('')
  })

  it('uses calendar dates for stable grouping keys', () => {
    expect(dayKey('2026-10-15T12:30:00Z')).toBe('2026-9-15')
    expect(dayKey('2026-10-15T23:59:59Z')).toBe(dayKey('2026-10-15T00:00:00Z'))
  })

  it('formats an entire board of due dates with one local formatter per label style', () => {
    const formats = vi.spyOn(Intl, 'DateTimeFormat')
    try {
      const now = new Date(2026, 11, 31)
      for (let i = 0; i < 250; i++) {
        const value = i % 2 ? '2026-12-31' : '2027-01-01'
        const date = i % 2 ? now : new Date(2027, 0, 1)
        const full = date.toLocaleDateString([], { weekday: 'long', month: 'long', day: 'numeric', year: 'numeric' })
        const label = date.toLocaleDateString([], { month: 'short', day: 'numeric', ...(i % 2 ? {} : { year: 'numeric' }) })
        expect(dueDateLabels(value, now)).toEqual({ full, label })
        expect(formatDateLabel(value, undefined, now)).toBe(label)
      }
      expect(formats).toHaveBeenCalledTimes(3)
    } finally {
      formats.mockRestore()
    }
  })

  it('reuses local list formatters for one render and refreshes them on the next turn', async () => {
    const formats = vi.spyOn(Intl, 'DateTimeFormat')
    try {
      const now = new Date(2026, 8, 4)
      const dates = [new Date(2026, 2, 8, 1, 30), new Date(2025, 11, 31, 23, 55)]
      for (let batch = 1; batch <= 2; batch++) {
        for (const date of dates) {
          expect(formatFullDate(date.toISOString())).toBe(
            date.toLocaleString([], { weekday: 'long', month: 'long', day: 'numeric', year: 'numeric', hour: 'numeric', minute: '2-digit' }),
          )
          expect(formatShortDate(date.toISOString(), now)).toBe(
            date.toLocaleDateString([], { day: 'numeric', month: 'short', ...(date.getFullYear() === 2026 ? {} : { year: 'numeric' }) }),
          )
        }
        expect(formats).toHaveBeenCalledTimes(3 * batch)
        await Promise.resolve()
      }
    } finally {
      formats.mockRestore()
    }
  })

  it('labels today, yesterday, older dates, and dates from prior years', () => {
    const now = new Date('2026-10-15T12:00:00Z')
    expect(dayLabel('2026-10-15T01:00:00Z', now)).toBe('Today')
    expect(dayLabel('2026-10-14T23:00:00Z', now)).toBe('Yesterday')
    expect(dayLabel('2026-10-10T00:00:00Z', now)).not.toContain('2026')
    expect(dayLabel('2025-10-10T00:00:00Z', now)).toContain('2025')
  })

  it('humanizes event identifiers', () => {
    expect(eventLabel('run_started')).toBe('Run started')
    expect(eventLabel('')).toBe('')
  })

  it('says how long ago something happened, then falls back to the date', () => {
    const now = new Date('2026-10-15T12:00:00Z')
    expect(formatRelative('2026-10-15T11:59:40Z', now)).toBe('just now')
    expect(formatRelative('2026-10-15T11:55:00Z', now)).toBe('5 min ago')
    expect(formatRelative('2026-10-15T09:00:00Z', now)).toBe('3 hr ago')
    expect(formatRelative('2026-10-14T12:00:00Z', now)).toBe('1 day ago')
    expect(formatRelative('2026-10-15T12:10:00Z', now)).toBe('in 10 min')
    expect(formatRelative('2026-09-01T12:00:00Z', now)).not.toContain('ago')
    expect(formatRelative('nope', now)).toBe('')
  })
})
