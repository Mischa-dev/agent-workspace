import { useQuery } from '@tanstack/react-query'

import { opQuery, useOp } from '../api/ops'
import { toastError } from '../app/mutations'
import { useWorkspaceId } from '../app/workspace'
import { useAuthenticatedSession } from '../auth/session'
import { Button, StatusChip, formatFullDate } from '../ui'
import { relativeDay } from '../ui/time'
import type { WorkItemCard } from './types'
import { offerWords, waitingWords, type WaitingTask } from './waitingModel'
import './waitingOn.css'

/**
 * What one card in review or verification waits on. Every card of a project
 * reads the same answer, so a full column asks once.
 */
export function WaitingMark({ card }: { card: Pick<WorkItemCard, 'id' | 'projectId'> }) {
  const me = useAuthenticatedSession().user.actorId
  const workspaceId = useWorkspaceId() ?? undefined
  const task = useQuery({
    ...opQuery('task_waiting_list', { space: card.projectId }, { workspaceId }),
    staleTime: 30_000,
    select: (answer) => answer.tasks.find((entry) => entry.taskId === card.id) ?? null,
  }).data
  const words = task ? waitingWords(task, me) : null
  // Empty until there is something to say, so the labels beside it are measured again when it comes.
  if (!words || !task) return <span className="aw-waiting" />
  return (
    <span className="aw-waiting" title={`${words.sentence} since ${formatFullDate(task.since)}`}>
      {words.tone === 'muted' ? <span className="aw-taskmeta__text">{words.label}</span> : <StatusChip tone={words.tone}>{words.label}</StatusChip>}
    </span>
  )
}

/** The same on the task's own page, in a sentence; once its work is live, since when. */
export function TaskWaitingLine({ taskId }: { taskId: string }) {
  const me = useAuthenticatedSession().user.actorId
  const workspaceId = useWorkspaceId() ?? undefined
  const answer = useQuery({ ...opQuery('task_waiting_list', { task: taskId }, { workspaceId }), staleTime: 30_000 })
  const task = answer.data?.tasks[0]
  return task ? <WaitingLine me={me} task={task} /> : null
}

/**
 * Who is being found for a task: to do it while it is ready, to check it
 * once it is finished (AWD-365). `free` is a ready task nobody has: it can
 * be put to the agents here again.
 */
export function TaskOfferLine({ canOffer, free, taskId }: { canOffer: boolean; free: boolean; taskId: string }) {
  const workspaceId = useWorkspaceId() ?? undefined
  const answer = useQuery({ ...opQuery('task_offer_list', { task: taskId }, { workspaceId }), staleTime: 30_000 })
  const offer = useOp('task_offer', { workspaceId, invalidates: ['task_offer_list'] })
  if (!answer.data) return null
  const current = answer.data.offers.at(-1)
  if (!current && !free) return null
  const words = current ? offerWords(current) : 'Nobody has this yet'
  return (
    <p className="aw-waitingline aw-offerline" role="status">
      <span>{words}</span>
      {canOffer && current?.state !== 'open' ? (
        <Button busy={offer.isPending} onClick={() => offer.mutate({ taskId }, { onError: (error) => toastError('Nobody was asked', error) })} size="sm" variant="ghost">
          Find someone
        </Button>
      ) : null}
    </p>
  )
}

function WaitingLine({ me, task }: { me: string; task: WaitingTask }) {
  const words = waitingWords(task, me)
  if (words) {
    const sentence = (
      <>
        {words.sentence}, <time dateTime={task.since}>since {relativeDay(task.since)}</time>
      </>
    )
    return (
      <p className={`aw-waitingline is-${words.tone}`} title={formatFullDate(task.since)}>
        {task.waitingOn === 'pull_request' && task.pullRequest ? (
          <a href={task.pullRequest.url} rel="noreferrer" target="_blank">
            {sentence}
          </a>
        ) : (
          sentence
        )}
      </p>
    )
  }
  if (!task.live) return null
  return (
    <p className="aw-waitingline is-success" title={formatFullDate(task.live.since)}>
      Went live <time dateTime={task.live.since}>{relativeDay(task.live.since)}</time>
      {task.live.name ? ` in ${task.live.name}` : ''}
    </p>
  )
}
