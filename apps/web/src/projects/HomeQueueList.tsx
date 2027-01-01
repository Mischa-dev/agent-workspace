import { useState, type ReactNode } from 'react'
import { Link } from 'react-router-dom'

import { here } from '../app/href'
import type { InboxNotification } from '../inbox/api'
import { FAILURE_KINDS, KIND_ICON } from '../inbox/kinds'
import { Avatar, Banner, ErrorState, Icon, ListSkeleton, countLabel, formatFullDate, formatRelativeShort } from '../ui'
import { useDoing, type WorkingAnswer } from '../conversations/working'
import { queueWords, type AtWork, type HomeQueue, type useAtWork } from './homeQueue'

/** How many of what needs you show before "Show more". */
const FIRST = 6

function Group({ children, count, label, to }: { children: ReactNode; count?: number; label: string; to?: string }) {
  return (
    <section aria-label={label} className="aw-queue__group">
      <h2 className="aw-queue__label">
        {to ? <Link to={to}>{label}</Link> : label}
        {count ? <span>{count}</span> : null}
      </h2>
      <ul>{children}</ul>
    </section>
  )
}

export function Mark({ item }: { item: InboxNotification }) {
  if (item.actor) return <Avatar kind={item.actor.kind} name={item.actor.name} seed={item.actor.id} showPresence size={24} />
  return (
    <span className={FAILURE_KINDS.has(item.kind) ? 'aw-queue__icon is-failed' : 'aw-queue__icon'}>
      <Icon name={KIND_ICON[item.kind] ?? 'inbox'} size={14} />
    </span>
  )
}

export function QueueItem({ current, item, onPick }: { current: boolean; item: InboxNotification; onPick: (item: InboxNotification) => void }) {
  const { title, detail } = queueWords(item)
  return (
    <li>
      <button aria-current={current || undefined} className={`aw-queue__row${item.read ? '' : ' is-new'}`} onClick={() => onPick(item)} type="button">
        <Mark item={item} />
        <span className="aw-queue__words">
          <strong>{title}</strong>
          <span>{detail}</span>
        </span>
        <time dateTime={item.at} title={formatFullDate(item.at)}>
          {formatRelativeShort(item.at)}
        </time>
      </button>
    </li>
  )
}

/** What an answering agent is doing now, as it says so. */
function Doing({ answer }: { answer: WorkingAnswer }) {
  return useDoing(answer)
}

/** Somebody at work: an answer being written opens into its live view, anything else where it is. */
export function WorkingItem({ current = false, onWatch, work }: { current?: boolean; onWatch: (answer: WorkingAnswer) => void; work: AtWork }) {
  const { answer } = work
  if (answer) {
    return (
      <li>
        <button aria-current={current || undefined} className="aw-queue__row" onClick={() => onWatch(answer)} type="button">
          <Avatar kind={work.who.kind} name={work.who.name} seed={work.who.id} size={24} working={!answer.waiting} />
          <span className="aw-queue__words">
            <strong>{work.on}</strong>
            <span>
              {work.who.name} · <Doing answer={answer} />
            </span>
          </span>
          {work.since ? (
            <time dateTime={work.since} title={formatFullDate(work.since)}>
              {formatRelativeShort(work.since)}
            </time>
          ) : null}
        </button>
      </li>
    )
  }
  return (
    <li>
      <Link className="aw-queue__row" to={work.href}>
        <Avatar kind={work.who.kind} name={work.who.name} seed={work.who.id} showPresence size={24} working />
        <span className="aw-queue__words">
          <strong>{work.on}</strong>
          <span>{[work.who.name, work.state].filter(Boolean).join(' · ')}</span>
        </span>
        {work.since ? (
          <time dateTime={work.since} title={formatFullDate(work.since)}>
            {formatRelativeShort(work.since)}
          </time>
        ) : null}
      </Link>
    </li>
  )
}

export function InboxProblem({ queue }: { queue: HomeQueue }) {
  const { inbox, inboxOn, page } = queue
  if (!inboxOn || !inbox.isError) return null
  const retry = () => void inbox.refetch()
  return page
    ? <Banner tone="warning" onRetry={retry}>Your inbox may be out of date.</Banner>
    : <ErrorState error={inbox.error} onRetry={retry} title="The inbox didn’t load" />
}

export function WorkingProblem({ work }: { work: ReturnType<typeof useAtWork> | null }) {
  if (!work?.error) return null
  return work.items.length || work.queued
    ? <Banner tone="warning" onRetry={work.retry}>Working now may be out of date.</Banner>
    : <ErrorState error={work.error} onRetry={work.retry} title="Working now didn’t load" />
}

/**
 * Everything going on, in one column: what needs you, who is working for
 * you, and what came back since you looked.
 */
export function HomeQueueList({ openId, queue, today, work }: { openId: string | null; queue: HomeQueue; /** The row that leads back to your own day, where the list sits beside it. */
  today?: ReactNode; work: ReturnType<typeof useAtWork> | null }) {
  const { inbox, inboxOn, needs, news } = queue
  const [all, setAll] = useState(false)
  // Long enough to work through, short enough that who is working stays in view.
  const shown = all || needs.length <= FIRST + 1 ? needs : needs.filter((item, index) => index < FIRST || item.id === openId)
  const beyond = queue.unread - needs.length - news.length
  return (
    <div className="aw-queue">
      {today && inboxOn ? <div className="aw-queue__group">
        <button aria-current={(openId === null && !queue.watching) || undefined} className="aw-queue__row aw-queue__today" onClick={() => queue.pick(null)} type="button">
          {today}
        </button>
      </div> : null}
      <InboxProblem queue={queue} />
      {inboxOn && inbox.isPending ? <ListSkeleton label="Loading what needs you" rows={4} /> : null}
      {queue.page ? (
        <Group count={needs.length} label="Needs you" to={here('/inbox')}>
          {shown.map((item) => (
            <QueueItem current={openId === item.id} item={item} key={item.id} onPick={queue.pick} />
          ))}
          {shown.length < needs.length ? (
            <li>
              <button className="aw-queue__row aw-queue__rest" onClick={() => setAll(true)} type="button">
                Show {needs.length - shown.length} more
              </button>
            </li>
          ) : null}
          {needs.length ? null : (
            <li className="aw-queue__none">
              <Icon name="check" size={14} /> Nothing needs you.
            </li>
          )}
        </Group>
      ) : null}
      <WorkingProblem work={work} />
      {work && (work.items.length || work.queued) ? (
        <Group count={work.items.length + work.more} label="Working now">
          {work.items.map((item) => (
            <WorkingItem current={queue.watching?.requestId === item.key} key={item.key} onWatch={queue.watch} work={item} />
          ))}
          {work.more || work.queued ? (
            <li className="aw-queue__none">
              {[work.more ? `${work.more} more working` : null, work.queued ? `${countLabel(work.queued, 'run')} waiting for a slot` : null].filter(Boolean).join(' · ')}
            </li>
          ) : null}
        </Group>
      ) : null}
      {news.length ? (
        <Group count={news.length} label="New">
          {news.map((item) => (
            <QueueItem current={openId === item.id} item={item} key={item.id} onPick={queue.pick} />
          ))}
        </Group>
      ) : null}
      {beyond > 0 ? (
        <Link className="aw-textlink aw-queue__more" to={here('/inbox?view=unread')}>
          {countLabel(beyond, 'more unread item')}
        </Link>
      ) : null}
    </div>
  )
}
