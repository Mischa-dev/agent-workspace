import type { Query } from '@tanstack/react-query'

import { aiKeys } from '../../ai/keys'
import { queryKeys } from '../../api/queryKeys'
import { TASK_EVENTS } from '../workItemEvent'
import { dashboards, myWork, payloadId, references, thing, treesHolding, opAnswers, waitingTasks, type Handler } from './touches'

// Tasks' events. A changed task is patched into lists, boards and its detail
// in place (workItemPatches.ts); these are the other places that show it.

type TimelineData = {
  linkedWorkItems?: Array<{ id?: unknown }>
  entries?: Array<{ message?: { referencedWorkItems?: Array<{ id?: unknown }> } | null }>
}

/** Whether a cached conversation timeline shows the task as a chip (linked, or referenced in a message). */
function showsTask(query: Query, projectId: string, workItemId: string) {
  const key = query.queryKey
  const timeline = queryKeys.timeline(projectId, '')
  if (key[0] !== timeline[0] || key[1] !== projectId || key[2] !== timeline[2] || key[4] !== timeline[4]) return false
  const data = query.state.data as TimelineData | undefined
  return Boolean(
    data?.linkedWorkItems?.some((chip) => chip.id === workItemId) ||
      data?.entries?.some((entry) => entry.message?.referencedWorkItems?.some((reference) => reference.id === workItemId)),
  )
}

const workItemUpdated: Handler = (event) => {
  const workItemId = payloadId(event, 'workItemId', 'work_item_id')
  if (!workItemId) return []
  const projectId = event.projectId
  return [
    { id: `task-timeline:${workItemId}`, filters: { queryKey: queryKeys.workItemTimeline(projectId, workItemId) } },
    // An assignment, a claim, a blocker or a move on stamps the task's wake-ups.
    { id: `task-wakes:${workItemId}`, filters: { queryKey: queryKeys.workItemWakes(projectId, workItemId) } },
    myWork,
    waitingTasks,
    dashboards,
    // A parent's overview counts the tasks of the projects inside it.
    treesHolding(projectId),
    thing('task', workItemId),
    // Its description or comments may have added or dropped a link.
    references,
    // Planning ranks, graphs and checks readiness from tasks.
    { id: `ai:${projectId}`, filters: { queryKey: aiKeys.root(projectId) } },
    { id: `timelines-showing:${workItemId}`, filters: { predicate: (query) => showsTask(query, projectId, workItemId) } },
  ]
}

// One payload under each of a task's events: made, changed, or only moved.
export const taskHandlers: Record<string, Handler> = {
  ...Object.fromEntries(TASK_EVENTS.map((type) => [type, workItemUpdated])),
  // Which agent looks at it, on its line and its card.
  'task.team_changed': () => [waitingTasks],
  // A health, a target date, or an update offered, posted or turned down.
  'space.status_changed': () => [opAnswers('space_status_get'), opAnswers('initiative_list')],
}
