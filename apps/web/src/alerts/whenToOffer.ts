import type { ConversationTimelineEntry, ReplyRequest } from '../conversations/types'
import { pushSupport } from '../settings/account/pushDevice'

// Whether to offer alerts on this device (AWD-292). Phones only ask for
// permission once and a "no" is hard to take back, so the app offers first,
// in its own words, at a moment an alert would help, and the browser's
// question only follows a yes. What someone chose is kept in this browser,
// per person.

/** What the offer can do on this device. */
export type AlertsOffer =
  /** Ask, then turn them on. */
  | 'ask'
  /** An iPhone or iPad in the browser, where only an app on the Home Screen gets alerts. */
  | 'install'

const DAY_MS = 24 * 60 * 60 * 1000
/** How long "Not now" lasts: a while, then a season, then for good. */
const QUIET_DAYS = [14, 90]

type Kept = {
  /** How many times they said not now, and when they last did. */
  declined?: number
  declinedAt?: number
  /** They turned alerts on here: the hash of the address this browser had then. */
  on?: string
}

const keyFor = (actorId: string) => `aw.alerts.${actorId}`

export function readAlerts(actorId: string): Kept {
  try {
    const parsed: unknown = JSON.parse(window.localStorage.getItem(keyFor(actorId)) ?? '{}')
    return parsed && typeof parsed === 'object' && !Array.isArray(parsed) ? (parsed as Kept) : {}
  } catch {
    return {}
  }
}

function writeAlerts(actorId: string, kept: Kept) {
  try {
    window.localStorage.setItem(keyFor(actorId), JSON.stringify(kept))
  } catch {
    // Private browsing: the offer may come back sooner than it should.
  }
}

/** Alerts are on in this browser, at the address with this hash; null when they were turned off. */
export function rememberAlertsOn(actorId: string, endpointHash: string | null) {
  const kept = { ...readAlerts(actorId) }
  delete kept.on
  writeAlerts(actorId, endpointHash ? { ...kept, on: endpointHash } : kept)
}

export function declineAlerts(actorId: string, now = Date.now()) {
  const kept = readAlerts(actorId)
  writeAlerts(actorId, { ...kept, declined: (kept.declined ?? 0) + 1, declinedAt: now })
}

/** Whether they said "Not now" too recently, or often enough, to ask again. */
export function declinedAlerts(actorId: string, now = Date.now()) {
  const { declined = 0, declinedAt = 0 } = readAlerts(actorId)
  if (!declined) return false
  const quiet = QUIET_DAYS[declined - 1]
  return quiet === undefined || now - declinedAt < quiet * DAY_MS
}

/** An iPhone or iPad. An iPad says it is a Mac, but a Mac has no touch screen. */
export function isAppleTouch(agent: Pick<Navigator, 'userAgent' | 'maxTouchPoints'> = navigator) {
  return /iPhone|iPad|iPod/.test(agent.userAgent) || (/Macintosh/.test(agent.userAgent) && agent.maxTouchPoints > 1)
}

/** Opened from the Home Screen or the dock, not in a browser tab. */
export function isInstalled() {
  return window.matchMedia?.('(display-mode: standalone)').matches || (navigator as Navigator & { standalone?: boolean }).standalone === true
}

/** What to call this device in a sentence. */
export function deviceWord(agent: Pick<Navigator, 'userAgent' | 'maxTouchPoints'> = navigator) {
  if (/iPad/.test(agent.userAgent) || (/Macintosh/.test(agent.userAgent) && agent.maxTouchPoints > 1)) return 'iPad'
  return /iPhone|iPod|Android|Mobile/.test(agent.userAgent) ? 'phone' : 'computer'
}

/** What to offer here, or null when there is nothing to: alerts are on, blocked, impossible or declined. */
export function alertsOffer(actorId: string): AlertsOffer | null {
  if (declinedAlerts(actorId)) return null
  const support = pushSupport()
  if (support === 'supported') return Notification.permission === 'default' ? 'ask' : null
  return support === 'unsupported' && isAppleTouch() && !isInstalled() ? 'install' : null
}

/** Who hasn't answered what the reader wrote here: one name, or "someone" for several; null when nobody. */
export function waitingOn(requests: ReplyRequest[], entries: ConversationTimelineEntry[], readerId: string): string | null {
  const written = new Set(entries.filter((entry) => entry.message?.author.id === readerId).map((entry) => entry.message?.id))
  const waiting = [
    ...new Set(
      requests
        .filter((request) => (request.status === 'pending' || request.status === 'claimed') && written.has(request.messageId))
        .map((request) => request.agent.displayName),
    ),
  ]
  if (!waiting.length) return null
  return waiting.length === 1 ? waiting[0] : 'someone'
}
