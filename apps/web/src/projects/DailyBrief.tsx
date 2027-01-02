import { keepPreviousData, useQuery, useQueryClient } from '@tanstack/react-query'
import { useState, type ReactNode } from 'react'
import { Link, useNavigate } from 'react-router-dom'

import { opQuery, type OpOutput } from '../api/ops'
import { toastError } from '../app/mutations'
import { useWorkspaceId } from '../app/workspace'
import { isExternalHref, notificationQuery } from '../inbox/api'
import { KIND_ICON } from '../inbox/kinds'
import { Avatar, ErrorState, Icon, ListSkeleton, Section, SelectField, countLabel, formatFullDate, formatRelativeShort, type IconName } from '../ui'
import { actorKind } from '../ui/identityModel'
import type { HomeQueue } from './homeQueue'
import { useWorkspaceProjects } from './hooks'
import './dailyBrief.css'

type Brief = OpOutput<'daily_brief_get'>
type Line = Brief['lines'][number]

/** What kind of reason it is, for a line nobody's face stands for. */
const WHY_ICON: Record<Line['why'], IconName> = {
  waiting: 'circle-help',
  failed: 'circle-alert',
  overdue: 'clock',
  due_today: 'clock',
  holds_up: 'link',
  review: 'circle-check',
  message: 'message',
  due_tomorrow: 'clock',
  assigned: 'work',
  started: 'work',
  stuck: 'lock',
}

/** Late or broken: the only lines drawn in the danger colour. */
const WRONG = new Set<Line['why']>(['failed', 'overdue'])

/** "Saturday, January 2", from the day the server worked out. */
function dayName(date: string) {
  const [year, month, day] = date.split('-').map(Number)
  return new Date(year, month - 1, day).toLocaleDateString(undefined, { weekday: 'long', month: 'long', day: 'numeric' })
}

function LineMark({ line }: { line: Line }) {
  if (line.by) return <Avatar kind={actorKind(line.by.kind)} name={line.by.name} seed={line.by.id} size={24} />
  const icon = (line.why === 'failed' && line.notificationKind && KIND_ICON[line.notificationKind]) || WHY_ICON[line.why]
  return (
    <span className={WRONG.has(line.why) ? 'aw-brief__icon is-wrong' : 'aw-brief__icon'}>
      <Icon name={icon} size={14} />
    </span>
  )
}

function Row({ children, href, mark, onOpen, space }: { children: ReactNode; href: string; mark: ReactNode; onOpen?: () => void; space: ReactNode }) {
  return (
    <li>
      <Link
        className="aw-brief__row"
        onClick={(event) => {
          if (!onOpen || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return
          event.preventDefault()
          onOpen()
        }}
        to={href}
      >
        {mark}
        <span className="aw-brief__words">
          {children}
          <span className="aw-brief__space is-under">{space}</span>
        </span>
        <span className="aw-brief__space">{space}</span>
      </Link>
    </li>
  )
}

/** What the brief was worked out from, so a short one is told from an empty one. */
function readFrom({ from }: Brief) {
  return `From ${countLabel(from.tasks, 'open task')} and ${countLabel(from.notifications, 'inbox item')}.`
}

/**
 * The daily brief: the few things that matter today, the one to start with
 * first and each with why, then what others finished for you. Something from
 * the inbox opens right here, as it does from the list beside it.
 */
export default function DailyBrief({ queue }: { queue: HomeQueue }) {
  const workspaceId = useWorkspaceId() ?? undefined
  const { projects } = useWorkspaceProjects()
  const [spaceId, setSpaceId] = useState('')
  const timeZone = Intl.DateTimeFormat().resolvedOptions().timeZone
  const brief = useQuery({
    ...opQuery('daily_brief_get', { timeZone, ...(spaceId ? { spaceId } : {}) }, { workspaceId }),
    enabled: Boolean(workspaceId),
    placeholderData: keepPreviousData,
    // The day turns over while Home stays open.
    refetchInterval: 10 * 60_000,
  })
  const data = brief.data
  const queryClient = useQueryClient()
  const navigate = useNavigate()
  /** Opens it here: from the list beside the brief, or read on its own once it is read or too far down to be there. */
  const openHere = async (id: string, href: string) => {
    const listed = [...queue.needs, ...queue.news].find((item) => item.id === id)
    if (listed) return queue.pick(listed)
    try {
      const item = (await queryClient.fetchQuery(notificationQuery(id))).notifications[0]
      if (item) queue.pick(item)
      else if (isExternalHref(href)) window.location.assign(href)
      else void navigate(href)
    } catch (reason) {
      toastError('It didn’t open', reason)
    }
  }

  return (
    <div className="aw-brief" data-part="daily-brief">
      <Section
        actions={
          projects.length > 1 ? (
            <SelectField aria-label="Projects in the brief" compact onChange={(event) => setSpaceId(event.target.value)} value={spaceId}>
              <option value="">All projects</option>
              {projects.map((project) => (
                <option key={project.id} value={project.id}>
                  {project.name}
                </option>
              ))}
            </SelectField>
          ) : null
        }
        description={data ? <time dateTime={data.date}>{dayName(data.date)}</time> : undefined}
        id="home-brief"
        title="Daily brief"
      >
        {brief.isPending ? (
          <ListSkeleton label="Loading your daily brief" rows={5} />
        ) : brief.isError ? (
          <ErrorState error={brief.error} onRetry={() => void brief.refetch()} title="Your daily brief didn’t load" />
        ) : data ? (
          <div aria-busy={brief.isPlaceholderData || undefined} className="aw-brief__body">
            {data.lines.length ? (
              <ol aria-label="What matters today" className="aw-brief__lines">
                {data.lines.map((line, index) => {
                  const notice = line.taskId ? null : line.notificationId
                  return (
                    <Row
                      href={line.href}
                      key={line.notificationId ?? line.taskId ?? line.href}
                      mark={<LineMark line={line} />}
                      onOpen={notice ? () => void openHere(notice, line.href) : undefined}
                      space={line.space}
                    >
                      <strong>{line.title}</strong>
                      <span className={WRONG.has(line.why) && line.taskId ? 'is-wrong' : undefined}>
                        {index === 0 && data.lines.length > 1 ? <b>Start here. </b> : null}
                        {line.reason}
                      </span>
                    </Row>
                  )
                })}
              </ol>
            ) : (
              <p className="aw-home__quiet">Nothing is late, due or waiting for you today.</p>
            )}
            {data.finished.length ? (
              <>
                <h3 className="aw-brief__title" id="home-brief-finished">
                  Finished since yesterday
                </h3>
                <ul aria-labelledby="home-brief-finished" className="aw-brief__lines">
                  {data.finished.map((task) => (
                    <Row
                      href={task.href}
                      key={task.taskId}
                      mark={<Avatar kind={actorKind(task.by.kind)} name={task.by.name} seed={task.by.id} size={24} />}
                      space={task.space}
                    >
                      <strong>{task.title}</strong>
                      <span>
                        {task.by.name} ·{' '}
                        <time dateTime={task.at} title={formatFullDate(task.at)}>
                          {formatRelativeShort(task.at)}
                        </time>
                      </span>
                    </Row>
                  ))}
                </ul>
              </>
            ) : null}
            <p className="aw-brief__from">
              {[
                data.more ? `${data.more} more not shown.` : null,
                data.finishedTotal > data.finished.length ? `${data.finishedTotal} tasks were finished for you in all.` : null,
                readFrom(data),
              ]
                .filter(Boolean)
                .join(' ')}
            </p>
          </div>
        ) : null}
      </Section>
    </div>
  )
}
