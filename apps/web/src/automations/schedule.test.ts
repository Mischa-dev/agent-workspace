import { describe, expect, it } from 'vitest'

import { describeSchedule, type Schedule } from './schedule'

const schedule = (change: Partial<Schedule> = {}): Schedule => ({ kind: 'schedule', frequency: 'daily', every: 1, time: '08:00', timezone: 'Europe/Berlin', ...change })

describe('describeSchedule', () => {
  it('says when in plain words', () => {
    expect(describeSchedule(schedule(), 'Europe/Berlin')).toBe('Every day at 08:00')
    expect(describeSchedule(schedule({ every: 2 }), 'Europe/Berlin')).toBe('Every 2 days at 08:00')
    expect(describeSchedule(schedule({ frequency: 'weekly', weekdays: [5, 1, 2, 4, 3] }), 'Europe/Berlin')).toBe('Every weekday at 08:00')
    expect(describeSchedule(schedule({ frequency: 'weekly', weekdays: [5] }), 'Europe/Berlin')).toBe('Every Fri at 08:00')
    expect(describeSchedule(schedule({ frequency: 'weekly', every: 2, weekdays: [1, 5] }), 'Europe/Berlin')).toBe('Every 2 weeks on Mon, Fri at 08:00')
    expect(describeSchedule(schedule({ frequency: 'monthly', monthDay: 3 }), 'Europe/Berlin')).toBe('Every month on day 3 at 08:00')
  })

  it('names the time zone only when it isn’t the reader’s', () => {
    expect(describeSchedule(schedule(), 'America/New_York')).toBe('Every day at 08:00 (Europe/Berlin)')
    expect(describeSchedule(schedule())).toBe('Every day at 08:00 (Europe/Berlin)')
  })
})
