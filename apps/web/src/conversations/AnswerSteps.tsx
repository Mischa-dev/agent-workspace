import { useId, useState } from 'react'
import { useQuery } from '@tanstack/react-query'

import { opQuery } from '../api/ops'
import { queryKeys } from '../api/queryKeys'
import { useWorkspaceId } from '../app/workspace'
import { FileText, Globe, Lightbulb } from '../files/icons'
import { Dots, Icon, countLabel, describeError, type IconGlyph } from '../ui'
import { parseSteps, workedFor, type LiveStep } from './liveReplies'
import type { AnswerWork } from './types'
import './live.css'

/** The icon of a step by what the agent says it is; any other word gets the plain one. */
const KINDS: Record<string, IconGlyph> = {
  read: FileText,
  edit: 'pencil',
  write: 'pencil',
  run: 'terminal',
  command: 'terminal',
  search: 'search',
  web: Globe,
  message: 'message',
  think: Lightbulb,
}

const STATE_WORDS = { running: 'going on', done: 'done', failed: 'failed' } as const

function StepRow({ step }: { step: LiveStep }) {
  const [open, setOpen] = useState(false)
  const id = useId()
  const line = (
    <>
      <span className="aw-steps__icon">
        {step.state === 'running' ? (
          <Icon className="aw-spin" name="loader" size={14} />
        ) : (
          <Icon name={step.state === 'failed' ? 'triangle-alert' : (KINDS[step.kind ?? ''] ?? 'check')} size={14} />
        )}
      </span>
      <span className="aw-steps__title">
        {step.title}
        <span className="visually-hidden">, {STATE_WORDS[step.state]}</span>
      </span>
    </>
  )
  return (
    <li className={`aw-steps__item is-${step.state}`}>
      {step.detail ? (
        <>
          <button aria-controls={id} aria-expanded={open} className="aw-steps__line" onClick={() => setOpen(!open)} type="button">
            {line}
            <Icon className="aw-steps__more" name={open ? 'chevron-down' : 'chevron-right'} size={14} />
          </button>
          {open ? (
            <pre className="aw-steps__detail" id={id} tabIndex={0}>
              {step.detail}
            </pre>
          ) : null}
        </>
      ) : (
        <span className="aw-steps__line">{line}</span>
      )}
    </li>
  )
}

/** The steps of an agent's work, in order. Steps let go of are counted. */
export function StepList({ steps, total }: { steps: readonly LiveStep[]; total: number }) {
  const before = total - steps.length
  return (
    <ol className="aw-steps" data-part="answer-steps">
      {before > 0 ? <li className="aw-steps__before">{countLabel(before, 'earlier step')}</li> : null}
      {steps.map((step) => (
        <StepRow key={step.id} step={step} />
      ))}
    </ol>
  )
}

/**
 * The work behind an answer, folded to one line on the answer itself:
 * "Worked 2m, 6 steps". The steps load when it is opened.
 */
export function WorkedLine({ work }: { work: AnswerWork }) {
  const [open, setOpen] = useState(false)
  const id = useId()
  return (
    <div className="aw-worked" data-part="answer-work">
      <button aria-controls={id} aria-expanded={open} className="aw-worked__toggle" onClick={() => setOpen(!open)} type="button">
        Worked {workedFor(work.seconds)}, {countLabel(work.steps, 'step')}
        <Icon name={open ? 'chevron-down' : 'chevron-right'} size={14} />
      </button>
      {open ? (
        <div id={id}>
          <WorkedSteps requestId={work.requestId} />
        </div>
      ) : null}
    </div>
  )
}

function WorkedSteps({ requestId }: { requestId: string }) {
  const workspaceId = useWorkspaceId() ?? undefined
  // What was done to answer doesn't change once the answer is in.
  const work = useQuery({ ...opQuery('reply_work_get', { requestId }, { workspaceId }), staleTime: Number.POSITIVE_INFINITY })
  if (work.isPending) {
    return (
      <p className="aw-worked__note">
        <Dots label="Loading the steps" />
      </p>
    )
  }
  if (work.isError) return <p className="aw-worked__note">The steps didn’t load. {describeError(work.error).message}</p>
  return <StepList steps={parseSteps(work.data.steps)} total={work.data.stepCount} />
}

/** Steps as they happen, with what a step holds read when the list is opened. */
export function LiveSteps({ requestId, steps, total }: { requestId: string; steps: readonly LiveStep[]; total: number }) {
  const workspaceId = useWorkspaceId() ?? undefined
  // Frames leave the details out: they are read while someone is looking,
  // again as steps end.
  const ended = steps.filter((step) => step.state !== 'running').length
  const work = useQuery({
    ...opQuery('reply_work_get', { requestId }, { workspaceId }),
    queryKey: queryKeys.replyWorkLive(workspaceId, requestId, total, ended),
    placeholderData: (previous) => previous,
    retry: false,
  })
  const details = new Map(parseSteps(work.data?.steps).map((step) => [step.id, step.detail]))
  return <StepList steps={steps.map((step) => (step.detail ? step : { ...step, detail: details.get(step.id) ?? null }))} total={total} />
}
