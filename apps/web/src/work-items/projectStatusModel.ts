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

/** What asking an agent for a fresh update says. */
export function freshText(project?: string) {
  return `Read what moved in ${project ? `“${project}”` : 'this project'} lately: finished tasks, open pull requests, threads and anything blocked. Then offer its next status update for me to post: how it’s going, what moved, what’s next and what’s in the way. Offer it, don’t post it.`
}
