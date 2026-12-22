import { useEffect, useRef, useState, type CSSProperties, type ReactNode } from 'react'
import { Link } from 'react-router-dom'

import { here } from '../app/href'
import { NotificationDetail } from '../inbox/NotificationDetail'
import type { InboxNotification } from '../inbox/api'
import { Avatar, Button, ErrorState, ListSkeleton, PageHeader, countLabel, faceColor, swatchFor } from '../ui'
import { WatchedAnswer } from '../conversations/WatchedAnswer'
import { useDoing, type WorkingAnswer } from '../conversations/working'
import { QueueItem } from './HomeQueueList'
import type { AtWork, HomeQueue } from './homeQueue'
import './homeDeck.css'

/** The colour of whoever asks, so the whole card is theirs. */
const whoIs = ({ actor }: InboxNotification) =>
  (actor ? { '--who': actor.kind === 'person' ? `var(--swatch-${swatchFor(actor.id)})` : faceColor(actor.id) } : undefined) as CSSProperties | undefined

function Tile({ onWatch, work }: { onWatch: (answer: WorkingAnswer) => void; work: AtWork }) {
  const { answer } = work
  const inside = (
    <>
      <Avatar kind={work.who.kind} name={work.who.name} seed={work.who.id} size={56} working={!answer?.waiting} />
      <span>
        <strong>{work.who.name}</strong>
        <span>{answer ? <TileDoing answer={answer} /> : (work.state ?? work.on)}</span>
      </span>
    </>
  )
  const who = { '--who': faceColor(work.who.id) } as CSSProperties
  return (
    <li>
      {answer ? (
        <button className="aw-deck__tile" onClick={() => onWatch(answer)} style={who} type="button">
          {inside}
        </button>
      ) : (
        <Link className="aw-deck__tile" style={who} to={work.href}>
          {inside}
        </Link>
      )}
    </li>
  )
}

/** What an answering agent is doing now, as it says so. */
function TileDoing({ answer }: { answer: WorkingAnswer }) {
  return useDoing(answer)
}

/** Home one question at a time: answer the card on top and the next one comes up. */
export default function HomeDeck({ greeting, handover, queue, today, work }: { greeting: string; handover: ReactNode; queue: HomeQueue; today: ReactNode; work: { items: AtWork[] } | null }) {
  // Put behind the others with "Later in the stack"; nothing is changed in the inbox.
  const [behind, setBehind] = useState<string[]>([])
  const { inbox, inboxOn, needs, news } = queue
  const ordered = [...needs.filter((item) => !behind.includes(item.id)), ...behind.flatMap((id) => needs.filter((item) => item.id === id))]
  // Something new, opened from below, takes the top of the stack until it is closed.
  const top = queue.open ?? ordered[0]
  const others = needs.filter((item) => item.id !== top?.id).length
  const card = useRef<HTMLElement>(null)
  const { watching } = queue
  const openId = watching?.requestId ?? queue.open?.id
  useEffect(() => {
    if (openId) card.current?.scrollIntoView({ block: 'nearest' })
  }, [openId])
  const waiting = needs.filter((item) => !item.read || item.id === top?.id).length
  return (
    <div className="aw-page aw-deckhome">
      <PageHeader title={greeting}>
        {!inboxOn || inbox.isPending || inbox.isError ? null : needs.length ? `${countLabel(waiting, 'thing')} ${waiting === 1 ? 'needs' : 'need'} you.` : 'Nothing needs you.'}
      </PageHeader>
      {inboxOn && inbox.isPending ? <ListSkeleton label="Loading what needs you" rows={3} /> : null}
      {inboxOn && inbox.isError ? <ErrorState error={inbox.error} onRetry={() => void inbox.refetch()} title="The inbox didn’t load" /> : null}
      {watching ? (
        <section aria-label="Working now" className="aw-deck" data-part="home-deck" ref={card}>
          <div className="aw-deck__card" key={watching.requestId} style={{ '--who': faceColor(watching.agent.id) } as CSSProperties}>
            <span className="aw-deck__face">
              <Avatar kind="agent" name={watching.agent.name} seed={watching.agent.id} size={112} working />
            </span>
            <div className="aw-deck__body">
              <WatchedAnswer answer={watching} back="Home" onBack={queue.close} />
            </div>
          </div>
        </section>
      ) : top ? (
        <section aria-label="Needs you" className="aw-deck" data-left={Math.min(2, others) || undefined} data-part="home-deck" ref={card}>
          <div className="aw-deck__card" key={top.id} style={whoIs(top)}>
            {top.actor ? (
              <span className="aw-deck__face">
                <Avatar kind={top.actor.kind} name={top.actor.name} seed={top.actor.id} showPresence size={112} />
              </span>
            ) : null}
            <div className="aw-deck__body">
              <NotificationDetail
                back="Home"
                item={top}
                onAnswered={() => queue.settled(top)}
                onArchive={() => queue.archive(top)}
                onBack={queue.close}
                onOpen={() => {
                  if (top.href) window.open(top.href, '_blank', 'noopener,noreferrer')
                }}
                onReplied={() => queue.settled(top)}
                onSnooze={(until) => queue.snooze(top, until)}
                onToggleRead={() => queue.toggleRead(top)}
                onUnsnooze={() => undefined}
                replaceOnOpen={false}
                view="unread"
              />
              {others ? (
                <Button
                  className="aw-deck__next"
                  iconEnd="arrow-right"
                  onClick={() => {
                    setBehind([...behind.filter((id) => id !== top.id), top.id])
                    queue.close()
                  }}
                  variant="ghost"
                >
                  {others} more
                </Button>
              ) : null}
            </div>
          </div>
        </section>
      ) : null}
      {handover}
      {work?.items.length ? (
        <section aria-label="Working now" className="aw-deckhome__block">
          <h2>Working now</h2>
          <ul className="aw-deck__tiles">
            {work.items.map((item) => (
              <Tile key={item.key} onWatch={queue.watch} work={item} />
            ))}
          </ul>
        </section>
      ) : null}
      {news.length ? (
        <section aria-label="New" className="aw-deckhome__block aw-queue">
          <h2>
            <Link to={here('/inbox')}>New</Link>
          </h2>
          <ul>
            {news.map((item) => (
              <QueueItem current={false} item={item} key={item.id} onPick={queue.pick} />
            ))}
          </ul>
        </section>
      ) : null}
      {today}
    </div>
  )
}
