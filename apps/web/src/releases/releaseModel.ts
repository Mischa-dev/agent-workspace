import type { ReleaseListOutput } from '../api/generated/operations'
import { countLabel } from '../ui'

export type FinishOn = ReleaseListOutput['finishOn']
type Release = ReleaseListOutput['releases'][number]

/** Why the last look at a repository's address found nothing. */
export function failureWords(failure: string | null | undefined): string | null {
  switch (failure) {
    case 'unreachable':
      return 'Can’t reach it'
    case 'refused':
      return 'It answered with an error'
    case 'no_commit':
      return 'Its answer names no commit'
    default:
      return null
  }
}

/** What one version that went live did for the project's tasks. */
export function releaseLine(release: Pick<Release, 'commits' | 'unreadBecause' | 'tasks'>): string {
  const closed = release.tasks.filter((task) => task.became === 'closed').length
  if (closed) return `Closed ${countLabel(closed, 'task')}`
  if (release.commits === 'reading') return 'Reading what’s in it'
  if (release.commits === 'unread') {
    if (release.unreadBecause === 'older') return 'Went back to an earlier version'
    return release.unreadBecause === 'not_connected' ? 'Its commits can’t be read: the repository isn’t connected' : 'Its commits couldn’t be read'
  }
  return release.tasks.length ? `${countLabel(release.tasks.length, 'task')} in it, none closed` : 'No tasks in it'
}
