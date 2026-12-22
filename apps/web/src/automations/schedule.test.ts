import { describe, expect, it } from 'vitest'

import { formatClock } from '../ui/time'
import { describeSchedule, type Schedule } from './schedule'

// The clock follows the reader's own settings.
const eight = formatClock('08:00')

const schedule = (change: Partial<Schedule> = {}): Schedule => ({ kind: 'schedule', frequency: 'daily', every: 1, time: '08:00', timezone: 'Europe/Berlin', ...change })

describe('describeSchedule', () => {
  it('says when in plain words', () => {
    expect(describeSchedule(schedule(), 'Europe/Berlin')).toBe(`Every day at ${eight}`)
    expect(describeSchedule(schedule({ every: 2 }), 'Europe/Berlin')).toBe(`Every 2 days at ${eight}`)
    expect(describeSchedule(schedule({ frequency: 'weekly', weekdays: [5, 1, 2, 4, 3] }), 'Europe/Berlin')).toBe(`Every weekday at ${eight}`)
    expect(describeSchedule(schedule({ frequency: 'weekly', weekdays: [5] }), 'Europe/Berlin')).toBe(`Every Friday at ${eight}`)
    expect(describeSchedule(schedule({ frequency: 'weekly', every: 2, weekdays: [1, 5] }), 'Europe/Berlin')).toBe(`Every 2 weeks on Monday and Friday at ${eight}`)
    expect(describeSchedule(schedule({ frequency: 'monthly', monthDay: 3 }), 'Europe/Berlin')).toBe(`Every month on day 3 at ${eight}`)
  })

  it('names the time zone only when it isn’t the reader’s', () => {
    expect(describeSchedule(schedule(), 'America/New_York')).toBe(`Every day at ${eight} (Europe/Berlin)`)
    expect(describeSchedule(schedule())).toBe(`Every day at ${eight} (Europe/Berlin)`)
  })
})
