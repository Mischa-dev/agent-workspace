/**
 * Every date and time the app shows is formatted here, so pages agree on how
 * "5 min ago", "Oct 15, 3:04 PM" and "Yesterday" read.
 */

function parse(iso: string | null | undefined): Date | null {
  if (!iso) return null
  const date = new Date(iso)
  return Number.isNaN(date.getTime()) ? null : date
}

function startOfDay(value: Date) {
  return new Date(value.getFullYear(), value.getMonth(), value.getDate()).getTime()
}

/** Whole calendar days from `date` to `now`, in local time. */
function daysBetween(date: Date, now: Date) {
  return Math.round((startOfDay(now) - startOfDay(date)) / 86_400_000)
}

/** "3:04 PM". Empty for a missing or invalid time. */
export function formatTime(iso: string | null | undefined) {
  const date = parse(iso)
  return date ? date.toLocaleTimeString([], { hour: 'numeric', minute: '2-digit' }) : ''
}

/** A time of day kept as "15:04", the way this reader's clock shows it: "3:04 PM". What isn't one comes back as it is. */
export function formatClock(time: string) {
  const [hour, minute] = time.split(':').map(Number)
  if (!Number.isInteger(hour) || !Number.isInteger(minute)) return time
  return new Date(2026, 0, 1, hour, minute).toLocaleTimeString([], { hour: 'numeric', minute: '2-digit' })
}

/** A weekday's name from its number, 1 being Monday. */
export function weekdayName(day: number, length: 'long' | 'short' = 'long') {
  return new Date(2026, 5, day).toLocaleDateString('en', { weekday: length })
}

// A list can format hundreds of dates in one render. Share a formatter
// for that turn only, so the next one picks up device time zone changes.
function listDate(options: Intl.DateTimeFormatOptions) {
  let formatter: Intl.DateTimeFormat | undefined
  return (date: Date) => {
    if (!formatter) {
      formatter = Intl.DateTimeFormat([], options)
      queueMicrotask(() => { formatter = undefined })
    }
    return formatter.format(date)
  }
}

const full = listDate({ weekday: 'long', month: 'long', day: 'numeric', year: 'numeric', hour: 'numeric', minute: '2-digit' })
const weekdayDate = listDate({ weekday: 'long', month: 'long', day: 'numeric', year: 'numeric' })
const short = listDate({ month: 'short', day: 'numeric' })
const shortWithYear = listDate({ month: 'short', day: 'numeric', year: 'numeric' })

/** "Thursday, October 15, 2026 at 3:04 PM", for tooltips. */
export function formatFullDate(iso: string | null | undefined) {
  const date = parse(iso)
  return date ? full(date) : ''
}

/** "Oct 15, 3:04 PM", with the year when it isn't this year. Empty when invalid. */
export function formatDateTime(iso: string | null | undefined, now = new Date()) {
  const date = parse(iso)
  if (!date) return ''
  return date.toLocaleString([], {
    month: 'short',
    day: 'numeric',
    hour: 'numeric',
    minute: '2-digit',
    ...(date.getFullYear() === now.getFullYear() ? {} : { year: 'numeric' }),
  })
}

/** "Oct 15", with the year when it isn't this year. Empty when invalid. */
export function formatShortDate(iso: string | null | undefined, now = new Date()) {
  const date = parse(iso)
  if (!date) return ''
  return localDateLabel(date, now)
}

/** Local calendar dates, including due dates which have no time zone. */
export function localDateLabel(date: Date, now: Date) {
  return date.getFullYear() === now.getFullYear() ? short(date) : shortWithYear(date)
}

export function localDateTooltip(date: Date) {
  return weekdayDate(date)
}

/** A stable key for grouping by calendar day. */
export function dayKey(iso: string | null | undefined) {
  const date = parse(iso)
  return date ? `${date.getFullYear()}-${date.getMonth()}-${date.getDate()}` : ''
}

/** "Today", "Yesterday", or "Monday, October 12". */
export function dayLabel(iso: string | null | undefined, now = new Date()) {
  const date = parse(iso)
  if (!date) return ''
  const days = daysBetween(date, now)
  if (days === 0) return 'Today'
  if (days === 1) return 'Yesterday'
  return date.toLocaleDateString([], {
    weekday: 'long',
    month: 'long',
    day: 'numeric',
    ...(date.getFullYear() === now.getFullYear() ? {} : { year: 'numeric' }),
  })
}

/** "today", "yesterday" or "Oct 12": when something happened, by day. */
export function relativeDay(iso: string | null | undefined, now = new Date()) {
  const date = parse(iso)
  if (!date) return ''
  const days = daysBetween(date, now)
  if (days === 0) return 'today'
  if (days === 1) return 'yesterday'
  return formatShortDate(iso, now)
}

/**
 * "just now", "5 min ago", "3 hr ago", "2 days ago", then the date. Future
 * times read "in 5 min". Empty when invalid.
 */
export function formatRelative(iso: string | null | undefined, now = new Date()) {
  const date = parse(iso)
  if (!date) return ''
  const seconds = (now.getTime() - date.getTime()) / 1000
  const ahead = seconds < 0
  const magnitude = Math.abs(seconds)
  const phrase = (value: number, unit: string) => (ahead ? `in ${value} ${unit}` : `${value} ${unit} ago`)
  if (magnitude < 45) return ahead ? 'in a moment' : 'just now'
  if (magnitude < 3_600) return phrase(Math.max(1, Math.round(magnitude / 60)), 'min')
  if (magnitude < 86_400) return phrase(Math.round(magnitude / 3_600), 'hr')
  const days = Math.round(magnitude / 86_400)
  if (days < 7) return phrase(days, days === 1 ? 'day' : 'days')
  return formatShortDate(iso, now)
}

/**
 * The compact form for right-aligned time columns in dense lists: "now",
 * "5m", "3h", "2d", then the date. Pair it with `formatFullDate` as a title.
 */
export function formatRelativeShort(iso: string | null | undefined, now = new Date()) {
  const date = parse(iso)
  if (!date) return ''
  const distance = Math.abs(now.getTime() - date.getTime()) / 1000
  if (distance < 60) return 'now'
  if (distance < 3_600) return `${Math.round(distance / 60)}m`
  if (distance < 86_400) return `${Math.round(distance / 3_600)}h`
  if (distance < 7 * 86_400) return `${Math.round(distance / 86_400)}d`
  return formatShortDate(iso, now)
}

/** "run_started" → "Run started". */
export function eventLabel(kind: string) {
  const words = kind.split('_').join(' ')
  return words.charAt(0).toUpperCase() + words.slice(1)
}
