import { useState, type ReactNode } from 'react'
import { useQuery } from '@tanstack/react-query'

import { opQuery, useOp } from '../api/ops'
import { toastError } from '../app/mutations'
import { useWorkspaceId } from '../app/workspace'
import { useAuthenticatedSession } from '../auth/session'
import { Button, Dots, Icon, StatusChip, formatFullDate } from '../ui'
import { relativeDay } from '../ui/time'
import type { WorkItemCard } from './types'
import { lookWords, teamWords, waitingWords, type TeamLook, type WaitingTask } from './waitingModel'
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
  if (!task) return null
  return (
    <>
      {task.waitingOn === 'nobody' && task.team ? null : <WaitingLine me={me} task={task} />}
      {task.team ? <TeamLine team={task.team} /> : null}
    </>
  )
}

/**
 * What the agents here were told about a task, on one quiet line that opens
 * to where each of them is with it (AWD-400). It stands in for the comments
 * that would say the same.
 */
function TeamLine({ action, team }: { action?: ReactNode; team: TeamLook }) {
  const [open, setOpen] = useState(false)
  const { sentence } = teamWords(team)
  return (
    <div className="aw-teamline" data-part="team-line">
      <div className="aw-offerline">
        <button aria-expanded={open} className="aw-teamline__toggle" onClick={() => setOpen(!open)} title={formatFullDate(team.since)} type="button">
          <span role="status">{sentence}</span>
          {team.agents.some((agent) => agent.state === 'looking') ? <Dots /> : null}
          <Icon name={open ? 'chevron-down' : 'chevron-right'} size={14} />
        </button>
        {action}
      </div>
      {open ? (
        <ul className="aw-teamline__agents">
          {team.agents.map((agent) => (
            <li key={agent.id}>
              <strong>{agent.name}</strong> {lookWords(agent)}
            </li>
          ))}
        </ul>
      ) : null}
    </div>
  )
}

/**
 * A ready task nobody has (AWD-365). The agents here heard of it when it
 * became ready; this says how that went and, once none of them is still
 * deciding, tells them again.
 */
export function TaskTeamLine({ taskId }: { taskId: string }) {
  const workspaceId = useWorkspaceId() ?? undefined
  const answer = useQuery({ ...opQuery('task_waiting_list', { task: taskId }, { workspaceId }), staleTime: 30_000 })
  const offer = useOp('task_offer', { workspaceId })
  // What the line said when they were told again, until the new asks are in.
  const [before, setBefore] = useState<string>()
  const team = answer.data?.tasks[0]?.team
  if (answer.isPending) return null
  const telling = offer.isSuccess && (team?.since ?? '') === before
  const tellThem = () => {
    setBefore(team?.since ?? '')
    offer.mutate({ taskId }, { onError: (error) => toastError('The agents weren’t told', error) })
  }
  const tell =
    telling || (team && teamWords(team).open) ? null : (
      <Button busy={offer.isPending} onClick={tellThem} size="sm" variant="ghost">
        {team ? 'Tell them again' : 'Tell the agents'}
      </Button>
    )
  if (team && !telling) return <TeamLine action={tell} team={team} />
  return (
    <div className="aw-offerline">
      <p className="aw-waitingline" role="status">
        {telling ? 'The agents here are being told' : 'Nobody has this yet'}
      </p>
      {tell}
    </div>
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
