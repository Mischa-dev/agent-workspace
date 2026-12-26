import { here, legacyPathOf } from '../app/href'
import { useState, type FormEvent } from 'react'

import { AlertsOffer } from '../alerts/AlertsOffer'
import { localDraftOwner, readLocal, writeLocal } from '../app/localDrafts'
import { callOp } from '../api/ops'
import { toastError } from '../app/mutations'
import { atPhrase } from '../later/when'
import {
  Avatar,
  Button,
  ButtonLink,
  Icon,
  IconButton,
  Menu,
  TextArea,
  countLabel,
  eventLabel,
  formatDateTime,
  formatFullDate,
  plainPreview,
  showToast,
} from '../ui'
import { RequestReview } from '../pieces/RequestReview'
import { BatchLaunch } from './BatchLaunch'
import { isExternalHref, snoozeMenu, type InboxNotification, type InboxView, type SnoozeTarget } from './api'
import { KIND_ICON, saysNothingNew } from './kinds'

/** Answers a mention, DM or thread reply where it was said, without leaving the inbox (C2.10). */
function ReplyInPlace({ conversationId, onSent, to }: { conversationId: string; onSent: () => void; to: string | null }) {
  const draftKey = `inbox-reply:${conversationId}`
  const [text, setText] = useState(() => readLocal<string>(draftKey) ?? '')
  const [busy, setBusy] = useState(false)
  const send = (event?: FormEvent<HTMLFormElement>) => {
    event?.preventDefault()
    const message = text.trim()
    if (!message || busy) return
    const owner = localDraftOwner()
    setBusy(true)
    void callOp('message_send', { conversationId, text: message })
      .then(() => {
        if (owner !== localDraftOwner()) return
        if (readLocal(draftKey) === text) writeLocal(draftKey, null)
        setText('')
        showToast({ tone: 'success', title: to ? `Replied to ${to}` : 'Replied' })
        onSent()
      })
      .catch((reason: unknown) => toastError('Your reply wasn’t sent', reason))
      .finally(() => setBusy(false))
  }
  return (
    <form className="aw-inbox__reply" onSubmit={send}>
      <TextArea
        id="inbox-reply"
        label="Reply"
        maxLength={4000}
        readOnly={busy}
        onChange={(event) => {
          setText(event.target.value)
          writeLocal(draftKey, event.target.value || null)
        }}
        onKeyDown={(event) => {
          // Enter sends, Shift+Enter starts a new line, as in the composer.
          if (event.key === 'Enter' && !event.shiftKey && !event.nativeEvent.isComposing) {
            event.preventDefault()
            send()
          }
        }}
        placeholder={to ? `Reply to ${to}` : 'Reply'}
        rows={2}
        value={text}
      />
      <Button busy={busy} disabled={!text.trim()} size="sm" type="submit" variant="primary">
        Send
      </Button>
    </form>
  )
}

/** The preview pane: what happened, and every way to act on it. */
export function NotificationDetail({
  back = 'Inbox',
  item,
  onAnswered,
  onArchive,
  onBack,
  onOpen,
  onReplied,
  replaceOnOpen,
  onSnooze,
  onToggleRead,
  onUnsnooze,
  view,
}: {
  /** Where the phone's back button goes, by name. */
  back?: string
  item: InboxNotification
  /** After a request card here was answered. */
  onAnswered: () => void
  onArchive: () => void
  onBack: () => void
  onOpen: () => void
  /** After a reply in place went out. */
  onReplied: () => void
  replaceOnOpen: boolean
  onSnooze: (until: SnoozeTarget) => void
  onToggleRead: () => void
  onUnsnooze: () => void
  view: InboxView
}) {
  const external = isExternalHref(item.href)
  const preview = plainPreview(item.preview)
  const runPage = item.subject.kind === 'agent_run' ? here(`/runs/${encodeURIComponent(item.subject.id)}`) : null
  // What it is on, unless the title or the project's name says so already.
  const about = [item.title, item.request?.title, item.projectName, item.actor?.name].includes(item.subject.title) || item.title.includes(item.subject.title ?? '') ? null : item.subject.title
  return (
    <article aria-label={item.request?.title} aria-labelledby={item.request ? undefined : 'inbox-detail-title'} className="aw-inbox__card">
      <div className="aw-inbox__return">
        <Button className="aw-inbox__back" icon="arrow-left" onClick={onBack} variant="ghost">
          {back}
        </Button>
      </div>
      <p className="aw-inbox__card-meta">
        {item.actor ? (
          <>
            <Avatar kind={item.actor.kind} name={item.actor.name} seed={item.actor.id} size={24} />
            <strong>{item.actor.name}</strong>
          </>
        ) : (
          <Icon name={KIND_ICON[item.kind] ?? 'info'} size={16} />
        )}
        {item.request ? <span className="aw-inbox__card-kind">{eventLabel(item.request.kind)}</span> : null}
        <span>{item.projectName}</span>
        {about ? <span>{about}</span> : null}
        <time dateTime={item.at} title={formatFullDate(item.at)}>
          {formatDateTime(item.at)}
        </time>
        {item.count > 1 ? <span>{countLabel(item.count, 'time')}</span> : null}
        {item.snoozedUntil ? (
          <span title={formatFullDate(item.snoozedUntil)}>Snoozed until {atPhrase(item.snoozedUntil)}</span>
        ) : item.untilActivity ? (
          <span>Snoozed until something new happens</span>
        ) : null}
        <IconButton className="aw-inbox__close" icon="x" label="Close preview" onClick={onBack} />
      </p>
      {/* A request asks its own question; nothing above it needs saying twice. */}
      {item.request ? null : <h2 className="aw-inbox__card-title" id="inbox-detail-title">{item.title}</h2>}
      {item.request ? (
        <RequestReview
          heading={item.actor ? null : undefined}
          key={item.request.id}
          onAnswered={onAnswered}
          summary={item.request}
          titleAs="h2"
          variant="inline"
        />
      ) : preview && !saysNothingNew(preview, item) ? (
        <blockquote className="aw-inbox__quote">{preview}</blockquote>
      ) : null}
      {item.request?.status === 'open' ? <AlertsOffer approving key={`alerts:${item.request.id}`} /> : null}
      {item.replyConversationId && !item.request && view !== 'archived' ? (
        <ReplyInPlace conversationId={item.replyConversationId} key={item.id} onSent={onReplied} to={item.actor?.name ?? null} />
      ) : null}
      <div className="aw-inbox__actions">
        {item.request && legacyPathOf(item.href) === '/inbox' ? null : external ? (
          <Button icon="external" onClick={onOpen} variant="primary">
            Open on GitHub
          </Button>
        ) : (
          <ButtonLink replace={replaceOnOpen} to={item.href} variant="primary">
            Open
          </ButtonLink>
        )}
        {runPage ? (
          <ButtonLink replace={replaceOnOpen} icon="activity" to={runPage}>
            Open run
          </ButtonLink>
        ) : null}
        {item.batch ? (
          <BatchLaunch replaceOnOpen={replaceOnOpen} batch={item.batch} reviewHref={item.launchHref} />
        ) : item.launchHref ? (
          <ButtonLink replace={replaceOnOpen} icon="play" to={item.launchHref}>
            Launch
          </ButtonLink>
        ) : null}
        <Button icon={view === 'archived' ? 'undo' : 'archive'} onClick={onArchive} variant="ghost">
          {view === 'archived' ? 'Restore' : 'Archive'}
        </Button>
        {view === 'snoozed' ? (
          <Button icon="undo" onClick={onUnsnooze} variant="ghost">
            Unsnooze
          </Button>
        ) : view !== 'archived' ? (
          <Menu
            items={snoozeMenu(onSnooze)}
            label="Snooze until"
            trigger={
              <Button data-snooze="one" icon="clock" iconEnd="chevron-down" variant="ghost">
                Snooze
              </Button>
            }
          />
        ) : null}
        <Button onClick={onToggleRead} variant="ghost">
          {item.read ? 'Mark unread' : 'Mark read'}
        </Button>
      </div>
    </article>
  )
}
