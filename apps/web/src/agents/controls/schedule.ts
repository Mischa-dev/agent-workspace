import { formatTime } from '../../ui'

/** The times most jobs want; anything else is typed. */
export const USUAL_TIMES: { value: string; label: string }[] = [
  { value: 'every 1h', label: 'Every hour' },
  { value: '0 9 * * *', label: 'Every day at 9 AM' },
  { value: '0 9 * * 1-5', label: 'Every weekday at 9 AM' },
  { value: '0 9 * * 1', label: 'Every Monday at 9 AM' },
]

const DAYS = ['Sunday', 'Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday', 'Sunday']

/** A schedule in words when it is a plain one, and as it was written when it isn't. */
export function scheduleWords(schedule: string): string {
  const usual = USUAL_TIMES.find((time) => time.value === schedule)
  if (usual) return usual.label
  const cron = /^(\d{1,2}) (\d{1,2}) \* \* (\*|1-5|[0-7])$/.exec(schedule.trim())
  if (cron) {
    const at = formatTime(new Date(2000, 0, 1, Number(cron[2]), Number(cron[1])).toISOString())
    if (cron[3] === '*') return `Every day at ${at}`
    if (cron[3] === '1-5') return `Every weekday at ${at}`
    return `Every ${DAYS[Number(cron[3])]} at ${at}`
  }
  return schedule ? schedule[0].toUpperCase() + schedule.slice(1) : ''
}
