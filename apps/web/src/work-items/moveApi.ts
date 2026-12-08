import { requestJson } from '../api/client'
import { callOp, HeldForReview } from '../api/ops'
import { legacyPathOf } from '../app/href'
import type { FieldType, FieldValue } from '../fields/fieldModel'

/** Moving a task, with its subtasks, to another project (AWD-102). */

export type MoveIssueReason = 'no_matching_field' | 'option_missing' | 'person_not_in_target' | 'link_outside_move' | 'page_link'

export type MoveCandidate = {
  id: string
  name: string
  /** The original value fits this field as it is. */
  takesValue: boolean
  options?: string[]
}

export type MoveIssue = {
  id: string
  taskId: string
  taskKey: string
  fieldId: string
  field: string
  fieldType: FieldType
  linkTarget?: 'task' | 'page'
  reason: MoveIssueReason
  message: string
  /** The value as it reads on the original; only the mover sees it. */
  value: unknown
  candidates?: MoveCandidate[]
}

export type MovePlan = {
  targetProjectId: string
  targetProjectKey: string
  tasks: Array<{ id: string; key: string; title: string; parentId?: string }>
  carried?: Array<{ taskId: string; taskKey: string; field: string; targetField: string; value: unknown; followsMove?: boolean }>
  issues?: MoveIssue[]
  notes?: string[]
  archivedFieldValues?: number
  snapshot: string
}

export type MoveResolution =
  | { issue: string; action: 'leave' }
  | { issue: string; action: 'set'; targetField: string; value?: FieldValue }

export type MoveDone = {
  moved: Array<{ from: string; to: string; id: string; title: string; url: string }>
  notes?: string[]
  created: boolean
  replayed?: boolean
  leftBehind?: number
}

function movePath(projectId: string, taskId: string) {
  return `/api/v1/projects/${encodeURIComponent(projectId)}/work-items/${encodeURIComponent(taskId)}/project-move`
}

/** What a move would do. Changes nothing; only the person asking sees it. */
export function previewMove(projectId: string, taskId: string, targetProjectId: string) {
  return requestJson<MovePlan>(`${movePath(projectId, taskId)}?targetProjectId=${encodeURIComponent(targetProjectId)}`)
}

/**
 * Moves the task with these choices, or nothing, through `task_move`. Send
 * the same idempotencyKey to retry the same move; it returns the first
 * result.
 */
export async function moveTask(
  _projectId: string,
  taskId: string,
  input: { targetProjectId: string; snapshot: string; resolutions: MoveResolution[]; leaveUnresolved: boolean },
  idempotencyKey: string,
): Promise<MoveDone> {
  const done = await callOp(
    'task_move',
    { taskId, toProjectId: input.targetProjectId, snapshot: input.snapshot, resolutions: input.resolutions, leaveUnresolved: input.leaveUnresolved },
    { requestId: idempotencyKey },
  ).catch((error: unknown) => {
    throw error instanceof HeldForReview ? new MoveHeldForReview() : error
  })
  return done as unknown as MoveDone
}

/** A team's review guard holds the move: nothing moved yet. Sending the same request once a reviewer allows it goes through. */
export class MoveHeldForReview extends Error {
  constructor() {
    super('Moving it waits for a reviewer to allow it.')
    this.name = 'MoveHeldForReview'
  }
}

export type MoveDestination = { id: string; key: string; name: string }

/**
 * The projects this task could move into, for you: worked out on the server
 * from your actual permissions in each (custom roles included) and Tasks
 * being on there. The preview and the move check everything again.
 */
export function listMoveDestinations(projectId: string, taskId: string) {
  return requestJson<{ projects: MoveDestination[] }>(`${movePath(projectId, taskId)}/destinations`)
}

/**
 * Where a moved task is, from the link the server returned for it: only a
 * project it let you reach, and possibly not the one you asked for (the
 * task may have been moved there already by another request). Null when
 * the link isn't one of this app's task pages.
 */
export function movedTo(task: MoveDone['moved'][number]): { projectId: string; path: string } | null {
  try {
    const path = new URL(task.url, window.location.origin).pathname
    // Either shape of address: the server writes /w/<ws>/s/<space>/tasks/<id>.
    const match = /^\/projects\/([^/]+)\/work-items\/([^/]+)$/.exec(legacyPathOf(path))
    return match ? { projectId: decodeURIComponent(match[1]), path } : null
  } catch {
    return null
  }
}
