import { formatClock, weekdayName } from '../ui/time'
import type { Trigger } from './api'

export type Schedule = Extract<Trigger, { kind: 'schedule' }>

const WORK_WEEK = '1,2,3,4,5'

/** "Monday", "Monday and Thursday", "Mon, Wed, Fri": in full while they are few. */
function dayList(days: readonly number[]): string {
  if (days.length > 2) return days.map((day) => weekdayName(day, 'short')).join(', ')
  return days.map((day) => weekdayName(day)).join(' and ')
}

/** When a schedule runs, in a sentence's words: "Every weekday at 8:00 AM". `here` is the reader's own time zone, which needs no naming. */
export function describeSchedule(schedule: Pick<Schedule, 'frequency' | 'every' | 'weekdays' | 'monthDay' | 'time' | 'timezone'>, here?: string): string {
  const unit = { daily: 'day', weekly: 'week', monthly: 'month' }[schedule.frequency]
  const days = [...(schedule.weekdays ?? [])].sort((a, b) => a - b)
  const at = ` at ${formatClock(schedule.time)}${here === schedule.timezone ? '' : ` (${schedule.timezone})`}`
  if (schedule.frequency === 'weekly' && schedule.every === 1 && days.length) {
    return `Every ${days.join(',') === WORK_WEEK ? 'weekday' : dayList(days)}${at}`
  }
  const every = schedule.every > 1 ? `Every ${schedule.every} ${unit}s` : `Every ${unit}`
  const on =
    schedule.frequency === 'weekly' && days.length ? ` on ${dayList(days)}` : schedule.frequency === 'monthly' && schedule.monthDay ? ` on day ${schedule.monthDay}` : ''
  return `${every}${on}${at}`
}
