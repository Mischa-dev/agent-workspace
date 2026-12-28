import type { ArtifactDependency, ArtifactFileView, ArtifactView } from '../api/generated/operations'
import { formatRelative, formatShortDate } from '../ui'

/** How long an artifact lasts, in words; null when there is nothing to say (kept, the usual state once someone keeps it). */
export function lifeLine(artifact: Pick<ArtifactView, 'archivedAt' | 'archivedReason' | 'expiresAt' | 'restorableUntil' | 'retention'>, now = new Date()): string | null {
  if (artifact.archivedAt) {
    const why = artifact.archivedReason === 'expired' ? 'Expired' : 'Archived'
    return artifact.restorableUntil ? `${why}, kept until ${formatShortDate(artifact.restorableUntil, now)}` : why
  }
  if (artifact.retention === 'scratch') return artifact.expiresAt ? `Temporary, archived ${formatRelative(artifact.expiresAt, now)}` : 'Temporary'
  return artifact.retention === 'pinned' ? 'Pinned' : null
}

/** A commit as people say it: its first seven characters. */
export function shortCommit(commit: string) {
  return commit.slice(0, 7)
}

/** Where in code a design was made from, in words; null when it names neither a label nor a commit. */
export function sourceLine(design: { sourceCommit?: string | null; sourceLabel?: string | null } | undefined): string | null {
  const label = design?.sourceLabel?.trim()
  const commit = design?.sourceCommit?.trim()
  if (label && commit) return `From ${label} at ${shortCommit(commit)}`
  if (label) return `From ${label}`
  return commit ? `From commit ${shortCommit(commit)}` : null
}

/** Who made it, and who keeps it when that is someone else (a person who kept what an agent made). */
export function madeLine(artifact: Pick<ArtifactView, 'createdBy' | 'createdByName' | 'owner' | 'ownerName'>) {
  return artifact.owner === artifact.createdBy ? `by ${artifact.createdByName}` : `by ${artifact.createdByName}, kept by ${artifact.ownerName}`
}

/** Why a design's data isn't shown to this viewer, or null when it is. */
export function dependencyProblem(dependency: ArtifactDependency): string | null {
  const what = dependency.title ? `${dependency.title}${dependency.range ? ` (${dependency.range})` : ''}` : 'A sheet it reads'
  switch (dependency.state) {
    case 'ok':
      return null
    case 'unavailable':
      return `${what} isn’t shared with you, so its numbers are left out for you.`
    case 'module_off':
      return `${what} is in a space where Sheets is off, so its numbers are left out.`
    case 'range_missing':
      return `${what} no longer has the cells this design reads.`
    case 'needs_review':
      return `${what} can no longer be read by whoever saved this design. Someone who can read it needs to save the design again.`
    default:
      return `${what} can’t be read right now.`
  }
}

export type FileChange = { path: string; change: 'added' | 'removed' | 'changed' }

/** What differs between two designs, file by file, by content. */
export function fileChanges(from: Pick<ArtifactFileView, 'path' | 'sha256'>[], to: Pick<ArtifactFileView, 'path' | 'sha256'>[]): FileChange[] {
  const before = new Map(from.map((file) => [file.path, file.sha256]))
  const after = new Map(to.map((file) => [file.path, file.sha256]))
  const changes: FileChange[] = []
  for (const [path, sha] of after) {
    const old = before.get(path)
    if (old === undefined) changes.push({ path, change: 'added' })
    else if (old !== sha) changes.push({ path, change: 'changed' })
  }
  for (const path of before.keys()) if (!after.has(path)) changes.push({ path, change: 'removed' })
  return changes.sort((left, right) => left.path.localeCompare(right.path))
}

/** A response's payload as label and value pairs a person can read; a field is called what its channel's labels say, or by its key. */
export function payloadLines(payload: unknown, labels?: Record<string, string> | null): { key: string; label: string; value: string }[] {
  if (!payload || typeof payload !== 'object' || Array.isArray(payload)) return [{ key: '', label: 'Response', value: plain(payload) }]
  return Object.entries(payload as Record<string, unknown>).map(([key, value]) => ({ key, label: labels?.[key] ?? key, value: plain(value) }))
}

/** A file's kind without its character set, which every text file here shares. */
export function kindOf(contentType: string): string {
  return contentType.split(';')[0].trim()
}

function plain(value: unknown): string {
  if (value === null || value === undefined || value === '') return '—'
  if (typeof value === 'string') return value
  if (typeof value === 'number' || typeof value === 'boolean') return String(value)
  return JSON.stringify(value)
}

/**
 * What a frame was opened under. A design is told once, as it opens,
 * whether it collects, and its pass dies when the artifact is archived, so
 * keeping, archiving or restoring an artifact opens its frame again.
 */
export function frameState(artifact: Pick<ArtifactView, 'archivedAt' | 'retention'>): string {
  return `${artifact.retention === 'scratch' ? 'scratch' : 'kept'}:${artifact.archivedAt ? 'archived' : 'open'}`
}

/** The ways the responses list is narrowed by what was decided about each. */
export type ReviewFilter = 'all' | 'waiting' | 'approved' | 'declined'

export const REVIEW_FILTERS: readonly { value: ReviewFilter; label: string }[] = [
  { value: 'all', label: 'All' },
  { value: 'waiting', label: 'Waiting' },
  { value: 'approved', label: 'Approved' },
  { value: 'declined', label: 'Declined' },
]

/** What was decided about a response and by whom: "Approved by Mara". */
export function reviewLine(response: { review?: string | null; reviewedByName?: string | null }): string {
  const word = response.review === 'approved' ? 'Approved' : response.review === 'declined' ? 'Declined' : 'Waiting'
  return response.review && response.reviewedByName ? `${word} by ${response.reviewedByName}` : word
}
