import type { OpOutput } from '../api/ops'
import type { ChipTone } from '../ui'

export type ProjectStatus = OpOutput<'space_status_get'>
export type LatestUpdate = NonNullable<ProjectStatus['latestUpdate']>
export type OfferedUpdate = NonNullable<ProjectStatus['offer']>

/** The healths a project can have, as the server stores and shows them. */
export const HEALTHS = [
  { value: 'on_track', label: 'On track' },
  { value: 'at_risk', label: 'At risk' },
  { value: 'off_track', label: 'Off track' },
] as const

export type Health = (typeof HEALTHS)[number]['value']

/** How a health reads as a chip, by its key or its label. */
export function healthTone(health: string | null | undefined): ChipTone {
  const word = (health ?? '').toLowerCase().replace(/[_-]/g, ' ')
  if (word === 'on track') return 'success'
  if (word === 'at risk') return 'warning'
  if (word === 'off track') return 'danger'
  return 'muted'
}

/** How long an update speaks for a project; the server's `old` says the same for the health itself. */
const SPEAKS_FOR_DAYS = 14

/** The health an update gave, as its line says it: an old one is told as what it was. */
export function updateHealth(update: Pick<LatestUpdate, 'health' | 'postedAt'>, now = Date.now()): { label: string; tone: ChipTone } | null {
  if (!update.health) return null
  const old = now - Date.parse(update.postedAt) >= SPEAKS_FOR_DAYS * 86_400_000
  return old ? { label: `Was ${update.health.toLowerCase()}`, tone: 'muted' } : { label: update.health, tone: healthTone(update.health) }
}

/** What asking an agent for a fresh update says. */
export function freshText(project?: string) {
  return `Read what moved in ${project ? `“${project}”` : 'this project'} lately: finished tasks, open pull requests, threads and anything blocked. Then offer its next status update for me to post: how it’s going, what moved, what’s next and what’s in the way. Offer it, don’t post it.`
}
