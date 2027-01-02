import { localDateLabel, localDateTooltip } from './time'

/** Dates are plain `YYYY-MM-DD` strings in local time, never instants. */
export function toIsoDate(date: Date) {
  const month = String(date.getMonth() + 1).padStart(2, '0')
  const day = String(date.getDate()).padStart(2, '0')
  return `${date.getFullYear()}-${month}-${day}`
}

export function fromIsoDate(value: string | null | undefined): Date | null {
  const match = value ? /^(\d{4})-(\d{2})-(\d{2})$/.exec(value) : null
  if (!match) return null
  const date = new Date(Number(match[1]), Number(match[2]) - 1, Number(match[3]))
  return Number.isNaN(date.getTime()) ? null : date
}

/** "Oct 15", with the year when it isn't this year. Pass `options` to choose the parts yourself. */
export function formatDateLabel(value: string | null | undefined, options?: Intl.DateTimeFormatOptions, now = new Date()) {
  const date = fromIsoDate(value)
  if (!date) return ''
  return options ? date.toLocaleDateString([], options) : localDateLabel(date, now)
}

/** A task shows its due date twice, in the row and in a tooltip. */
export function dueDateLabels(value: string, now = new Date()) {
  const date = fromIsoDate(value)
  return date ? { label: localDateLabel(date, now), full: localDateTooltip(date) } : { label: '', full: '' }
}

export function addDays(date: Date, days: number) {
  return new Date(date.getFullYear(), date.getMonth(), date.getDate() + days)
}

export function addMonths(date: Date, months: number) {
  const target = new Date(date.getFullYear(), date.getMonth() + months, 1)
  const lastDay = new Date(target.getFullYear(), target.getMonth() + 1, 0).getDate()
  return new Date(target.getFullYear(), target.getMonth(), Math.min(date.getDate(), lastDay))
}

/** The six weeks shown for a month, starting on Monday. */
export function monthGrid(month: Date) {
  const first = new Date(month.getFullYear(), month.getMonth(), 1)
  const offset = (first.getDay() + 6) % 7
  const start = addDays(first, -offset)
  return Array.from({ length: 42 }, (_, index) => addDays(start, index))
}

