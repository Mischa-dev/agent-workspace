import { WEEKDAYS } from './ruleModel'
import type { Trigger } from './api'

export type Schedule = Extract<Trigger, { kind: 'schedule' }>

const WORK_WEEK = '1,2,3,4,5'

/** When a schedule runs, in a sentence's words: "Every weekday at 08:00". `here` is the reader's own time zone, which needs no naming. */
export function describeSchedule(schedule: Pick<Schedule, 'frequency' | 'every' | 'weekdays' | 'monthDay' | 'time' | 'timezone'>, here?: string): string {
  const unit = { daily: 'day', weekly: 'week', monthly: 'month' }[schedule.frequency]
  const days = [...(schedule.weekdays ?? [])].sort((a, b) => a - b)
  const zone = here === schedule.timezone ? '' : ` (${schedule.timezone})`
  if (schedule.frequency === 'weekly' && schedule.every === 1 && days.length) {
    const when = days.join(',') === WORK_WEEK ? 'weekday' : days.map((day) => WEEKDAYS[day - 1]).join(', ')
    return `Every ${when} at ${schedule.time}${zone}`
  }
  const every = schedule.every > 1 ? `Every ${schedule.every} ${unit}s` : `Every ${unit}`
  const on =
    schedule.frequency === 'weekly' && days.length
      ? ` on ${days.map((day) => WEEKDAYS[day - 1]).join(', ')}`
      : schedule.frequency === 'monthly' && schedule.monthDay
        ? ` on day ${schedule.monthDay}`
        : ''
  return `${every}${on} at ${schedule.time}${zone}`
}
