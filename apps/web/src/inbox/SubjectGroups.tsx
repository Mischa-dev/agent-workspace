import {
  Avatar,
  Icon,
  IconButton,
  RowLabel,
  formatFullDate,
  formatRelativeShort,
  formatShortDate,
  formatTime,
  plainPreview,
} from '../ui'
import type { groupBySubject, InboxNotification, InboxView } from './api'
import { FAILURE_KINDS, KIND_ICON, notificationTitle, saysNothingNew } from './kinds'
import { useSwipe } from './useSwipe'

/** When a snoozed row comes back, short enough for the time column. */
function backAt(iso: string, now = new Date()) {
  const days = Math.round((new Date(iso).setHours(0, 0, 0, 0) - new Date(now).setHours(0, 0, 0, 0)) / 86_400_000)
  if (days <= 0) return formatTime(iso)
  if (days === 1) return 'tomorrow'
  return formatShortDate(iso, now)
}

/** Notifications under the subject they're about. */
export function SubjectGroups({
  groups,
  heading: Heading,
  onArchive,
  onPick,
  onRead,
  onSelect,
  picked,
  selectedId,
  view,
}: {
  groups: ReturnType<typeof groupBySubject>
  heading: 'h2' | 'h3'
  onArchive: (item: InboxNotification) => void
  onPick: (item: InboxNotification) => void
  /** Read or unread, from a swipe right. */
  onRead: (item: InboxNotification) => void
  onSelect: (item: InboxNotification) => void
  picked: Set<string>
  selectedId: string | null
  view: InboxView
}) {
  return (
    <ul className="aw-inbox__subjects">
      {groups.map((group) => {
        const showHeading = group.title && group.items.length > 1
        return (
          <li className="aw-inbox__group" key={group.key}>
            {showHeading ? (
              <Heading className="aw-inbox__group-title">
                <span>{group.title}</span>
                <span className="aw-inbox__group-project">{group.projectName}</span>
              </Heading>
            ) : null}
            {group.items.map((item) => (
              <NotificationRow
                item={item}
                key={item.id}
                onArchive={() => onArchive(item)}
                onPick={() => onPick(item)}
                onRead={() => onRead(item)}
                onSelect={() => onSelect(item)}
                picked={picked.has(item.id)}
                selected={item.id === selectedId}
                showProject={!showHeading}
                view={view}
              />
            ))}
          </li>
        )
      })}
    </ul>
  )
}

function NotificationRow({
  item,
  onArchive,
  onPick,
  onRead,
  onSelect,
  picked,
  selected,
  showProject,
  view,
}: {
  item: InboxNotification
  onArchive: () => void
  onPick: () => void
  onRead: () => void
  onSelect: () => void
  picked: boolean
  selected: boolean
  showProject: boolean
  view: InboxView
}) {
  const preview = plainPreview(item.preview, 240)
  const subject = showProject && item.subject.title && item.subject.title !== item.projectName && !item.title.includes(item.subject.title) ? item.subject.title : null
  const detail = [subject, saysNothingNew(preview, item) ? null : preview].filter(Boolean).join(' · ')
  const kindTone = FAILURE_KINDS.has(item.kind) ? ' is-failure' : ''
  // C2.31: on a touch screen, swipe left to archive (restore in Archived), right to read or unread.
  const swipe = useSwipe({ onLeft: onArchive, onRight: view === 'archived' ? undefined : onRead })
  return (
    <div
      aria-current={selected ? 'true' : undefined}
      className={`aw-inbox__row${item.read ? '' : ' is-unread'}${selected ? ' is-selected' : ''}${picked ? ' is-picked' : ''}`}
      data-notification={item.id}
      data-swipe-row=""
      data-swipe={swipe.outcome ?? undefined}
      role="group"
      style={swipe.shift ? { transform: `translateX(${swipe.shift}px)` } : undefined}
      {...swipe.handlers}
    >
      <label className="aw-inbox__pick-target">
        <input
          aria-label={`Pick: ${item.title}`}
          checked={picked}
          className="aw-inbox__pick"
          onChange={onPick}
          type="checkbox"
        />
      </label>
      <button className="aw-inbox__row-main" onClick={onSelect} type="button">
        <span aria-hidden="true" className="aw-inbox__dot" />
        {item.actor ? (
          <Avatar kind={item.actor.kind} name={item.actor.name} seed={item.actor.id} size={28} />
        ) : (
          <span className={`aw-inbox__kind-icon${kindTone}`}>
            <Icon name={KIND_ICON[item.kind] ?? 'info'} size={16} />
          </span>
        )}
        <RowLabel
          detail={detail || null}
          title={
            <>
              {item.read ? null : <span className="visually-hidden">Unread: </span>}
              {notificationTitle(item)}
              {item.count > 1 ? <span className="aw-inbox__count"> ×{item.count}</span> : null}
            </>
          }
        />
        <span className="aw-inbox__when">
          {showProject && item.projectName ? <span className="aw-inbox__space">{item.projectName}</span> : null}
          {item.snoozedUntil ? (
            <time className="aw-inbox__time" dateTime={item.snoozedUntil} title={`Back ${formatFullDate(item.snoozedUntil)}`}>
              <Icon name="clock" size={12} /> {backAt(item.snoozedUntil)}
            </time>
          ) : item.untilActivity ? (
            <span className="aw-inbox__time" title="Back when something new happens">
              <Icon name="activity" size={12} /> when new
            </span>
          ) : (
            <time className="aw-inbox__time" dateTime={item.at} title={formatFullDate(item.at)}>
              {formatRelativeShort(item.at)}
            </time>
          )}
        </span>
      </button>
      <IconButton
        className="aw-inbox__row-action"
        icon={view === 'archived' ? 'undo' : 'archive'}
        label={view === 'archived' ? `Restore: ${item.title}` : `Archive: ${item.title}`}
        onClick={onArchive}
        size="sm"
        tooltip={false}
      />
    </div>
  )
}
