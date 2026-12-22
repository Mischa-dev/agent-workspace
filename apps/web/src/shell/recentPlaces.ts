import { legacyPathOf } from '../app/href'
import type { IconName } from '../ui'

/**
 * The places you opened last (channels, threads, DMs, tasks, pages), kept in
 * this browser per person so the command menu can offer them with nothing
 * typed. Losing them costs nothing, so storage failures are ignored.
 */

export type RecentPlace = {
  path: string
  title: string
  at: number
  /** How much you use it: one for each time you opened it, halved every two weeks since. */
  weight?: number
}

const LIMIT = 60
const HALF_LIFE = 14 * 86_400_000
/** Coming back sooner than this is the same visit. */
const SAME_VISIT = 5 * 60_000
const keyFor = (actorId: string) => `aw.recent-places.${actorId}`

/** Pages that are already one keystroke away, or that aren't a place. */
const SKIPPED = [/^\/home\/?$/, /^\/inbox\/?$/, /^\/later\/?$/, /^\/jobs\/?$/, /^\/my-work\/?$/, /^\/search\/?$/, /^\/settings(\/|$)/, /^\/messages\/?$/, /^\/projects\/?$/, /^\/projects\/new\/?$/, /^\/dev\//, /^\/welcome\/?$/, /^\/new-task\/?$/, /^\/share\/?$/]

/** Addresses whose title comes from the page once it has loaded. */
const NAMED_BY_PAGE = [
  /\/channels\/[^/]+\/?$/,
  /\/threads\/[^/]+\/?$/,
  /^\/messages\/(?!agents)[^/]+\/?$/,
  /\/work-items\/[^/]+\/?$/,
  /\/pages\/[^/]+\/?$/,
  /^\/runs\/[^/]+\/?$/,
  /^\/whiteboards\/[^/]+\/?$/,
]

/** Whether a page is worth remembering, given its title and whether the page named itself. */
export function isRememberedPlace(address: string, title: string, namedByPage: boolean) {
  const path = legacyPathOf(address)
  if (!title.trim()) return false
  if (SKIPPED.some((pattern) => pattern.test(path))) return false
  // Before the page loads, its title is only "Channel" or "Task": wait for the real one.
  if (!namedByPage && NAMED_BY_PAGE.some((pattern) => pattern.test(path))) return false
  return true
}

/** How much a place is used, as of `now`. */
export function usedWeight(place: RecentPlace, now: number): number {
  return (place.weight ?? 1) * 0.5 ** (Math.max(0, now - place.at) / HALF_LIFE)
}

/** Puts `place` first, without duplicates, keeping the newest `LIMIT` and counting the visit. */
export function withPlace(places: RecentPlace[], place: RecentPlace): RecentPlace[] {
  const before = places.find((existing) => existing.path === place.path)
  const used = before ? usedWeight(before, place.at) : 0
  const weight = before && place.at - before.at < SAME_VISIT ? (before.weight ?? 1) : used + 1
  return [{ ...place, weight }, ...places.filter((existing) => existing.path !== place.path)].slice(0, LIMIT)
}

export function readRecentPlaces(actorId: string): RecentPlace[] {
  try {
    const raw = window.localStorage.getItem(keyFor(actorId))
    const parsed: unknown = raw ? JSON.parse(raw) : []
    if (!Array.isArray(parsed)) return []
    return parsed.filter(
      (entry): entry is RecentPlace =>
        Boolean(entry) &&
        typeof entry === 'object' &&
        typeof (entry as RecentPlace).path === 'string' &&
        (entry as RecentPlace).path.startsWith('/') &&
        typeof (entry as RecentPlace).title === 'string' &&
        typeof (entry as RecentPlace).at === 'number',
    )
  } catch {
    return []
  }
}

export function rememberPlace(actorId: string, place: RecentPlace) {
  try {
    window.localStorage.setItem(keyFor(actorId), JSON.stringify(withPlace(readRecentPlaces(actorId), place)))
  } catch {
    // Private windows and full storage just don't remember.
  }
}

export function forgetRecentPlaces(actorId: string) {
  try {
    window.localStorage.removeItem(keyFor(actorId))
  } catch {
    // Nothing to forget.
  }
}

/** An icon for the kind of place an address is. */
export function placeIcon(address: string): IconName {
  const path = legacyPathOf(address)
  if (/\/channels\//.test(path)) return 'hash'
  if (/\/threads\//.test(path)) return 'messages'
  if (/^\/messages\//.test(path)) return 'message'
  if (/\/work-items\/[^/]+/.test(path)) return 'checklist'
  if (/\/pages\//.test(path)) return 'list'
  if (/\/collections\//.test(path)) return 'table'
  if (/^\/whiteboards\//.test(path)) return 'whiteboard'
  if (/^\/runs\//.test(path)) return 'activity'
  return 'clock'
}
