import { Link } from 'react-router-dom'

import { here } from '../app/href'
import { useHomeExperience } from '../experience/layout'
import { NotificationDetail } from '../inbox/NotificationDetail'
import { Icon } from '../ui'
import { WatchedAnswer } from '../conversations/WatchedAnswer'
import { HomeQueueList } from '../projects/HomeQueueList'
import { useAtWork, useHomeQueue } from '../projects/homeQueue'
import '../inbox/inbox.css'
import '../projects/home.css'
import './desk.css'

/**
 * The tile beside the page in the one-screen layout: what needs you and who
 * is working, wherever you are. Opening one answers it right there.
 */
export default function DeskTiles() {
  const experience = useHomeExperience()
  const queue = useHomeQueue()
  const work = useAtWork()
  const item = queue.open
  const { watching } = queue
  return (
    <aside aria-label="Needs you and working now" className="aw-desktile" data-part="desk-tile" data-region="content">
      {watching ? (
        <div className="aw-desktile__item">
          <button className="aw-desktile__back" onClick={queue.close} type="button">
            <Icon name="arrow-left" size={16} /> Working now
          </button>
          <WatchedAnswer answer={watching} key={watching.requestId} />
        </div>
      ) : item ? (
        <div className="aw-desktile__item">
          <button className="aw-desktile__back" onClick={queue.close} type="button">
            <Icon name="arrow-left" size={16} /> Needs you
          </button>
          <NotificationDetail
            back="Needs you"
            item={item}
            key={item.id}
            onAnswered={() => queue.settled(item)}
            onArchive={() => queue.archive(item)}
            onBack={queue.close}
            onOpen={() => {
              if (item.href) window.open(item.href, '_blank', 'noopener,noreferrer')
            }}
            onReplied={() => queue.settled(item)}
            onSnooze={(until) => queue.snooze(item, until)}
            onToggleRead={() => queue.toggleRead(item)}
            onUnsnooze={() => undefined}
            replaceOnOpen={false}
            view="unread"
          />
        </div>
      ) : (
        <>
          <HomeQueueList openId={null} queue={queue} work={experience.shows('home.working_now') ? work : null} />
          <Link className="aw-textlink aw-queue__more" to={here('/home')}>
            Open Home
          </Link>
        </>
      )}
    </aside>
  )
}
