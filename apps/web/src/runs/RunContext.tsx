import { useId, useState, type ReactNode } from 'react'

import { threadHref } from '../launch/launchModel'
import { Button, ButtonLink, DetailList, formatDateTime, formatFullDate } from '../ui'
import { workItemHref } from '../work-items/links'
import type { RunLine } from './api'

type Context = Pick<RunLine, 'projectName' | 'projectId' | 'taskId' | 'taskKey' | 'conversationId' | 'threadName' | 'requestedByName' | 'createdAt' | 'finishedAt'>

/** Keep the way back to the work visible, even on runs with many technical details. */
export function RunContext({ details, run, showThread = true }: {
  details: { label: string; value: ReactNode }[]
  run: Context
  showThread?: boolean
}) {
  const [open, setOpen] = useState(false)
  const id = useId()
  const items = []
  if (run.projectName) items.push({ label: 'Project', value: run.projectName })
  items.push(...details)
  if (run.requestedByName) items.push({ label: 'Requested by', value: run.requestedByName })
  items.push({ label: 'Requested', value: <time dateTime={run.createdAt} title={formatFullDate(run.createdAt)}>{formatDateTime(run.createdAt)}</time> })
  if (run.finishedAt) {
    items.push({ label: 'Finished', value: <time dateTime={run.finishedAt} title={formatFullDate(run.finishedAt)}>{formatDateTime(run.finishedAt)}</time> })
  }
  return (
    <div className="aw-runs__details">
      <div className="aw-runs__actions">
        {run.projectId && run.taskId ? (
          <ButtonLink icon="checklist" size="sm" to={workItemHref(run.projectId, run.taskId)} variant="ghost">
            {run.taskKey ?? 'Open task'}
          </ButtonLink>
        ) : null}
        {showThread && run.projectId && run.conversationId ? (
          <ButtonLink icon="message" size="sm" title={run.threadName ?? undefined} to={threadHref(run.projectId, run.conversationId)} variant="ghost">
            Open thread
          </ButtonLink>
        ) : null}
        <Button aria-controls={id} aria-expanded={open} icon={open ? 'chevron-down' : 'chevron-right'} onClick={() => setOpen(!open)} size="sm" variant="ghost">
          Run details
        </Button>
      </div>
      <div hidden={!open} id={id}>
        <DetailList items={items} />
      </div>
    </div>
  )
}
