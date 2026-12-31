import { Fragment, lazy, Suspense, useContext, useEffect, useLayoutEffect, useRef, useState, type CSSProperties, type ReactNode, type RefObject } from 'react'
import { useLocation, useNavigate } from 'react-router-dom'

import { currentWorkspaceSlug } from '../app/href'
import { WorkspaceContext } from '../app/workspace'
import { ThingDetail } from '../pieces/ThingDetail'
import BackCloses from '../shell/BackCloses'
import { ActivityRow, ActorTag, Avatar, Button, Dialog, DocumentSkeleton, Dots, Icon, IconButton, Sheet, actorKind, countLabel, faceColor, type IconName } from '../ui'
import { usePhoneWidth } from '../ui/useCoarsePointer'
import { Markdown } from '../ui/markdown/Markdown'
import { Attachments, LinkPreviews } from '../files/Attachments'
import { LinkAttachments } from '../files/LinkAttachments'
import type { ComposerLink, FileAttachment } from '../files/model'
import { normalizeFiles, normalizeLinkPreviews, normalizeLinks } from '../files/model'
import './chat.css'
import type { ComposerSubmission } from './composerModel'
import { ForwardedQuote } from './ForwardedQuote'
import { ReplyQuote } from './ReplyQuote'
import { useLongPress } from './useLongPress'
import { taskTarget, type TaskTarget } from './inspectTask'
import { TaskJump } from './TaskJump'
import { useTyping } from '../realtime/realtimeContext'
import { WorkedLine } from './AnswerSteps'
import { MessageContent } from './MessageContent'
import { parseMessageContent } from './messageContentModel'
import { ReferenceModules, type ReferenceLayout } from '../modules/references/referenceModules'
import { thingsLinkedIn } from '../modules/references/thingLinks'
import { dayKey, dayLabel, eventLabel, formatFullDate, formatTime } from './timeFormat'
import { formatDateTime } from '../ui/time'
import type {
  ConversationActor,
  ConversationMessage,
  ConversationSystemEvent,
  ConversationTimelineEntry,
  ConversationWorkItemChip,
  ConversationWorkerEvent,
  MessageContentV1,
  ReplyTarget,
} from './types'
import type { TimelineNote } from './useAgentTalk'
import '../styles/conversation.css'

const GROUP_WINDOW_MS = 5 * 60 * 1000
/** Within this many pixels of the bottom counts as reading the newest message. */
const PINNED_SLACK = 120
/** Scrolling up to within this many pixels of the top loads earlier messages. */
const NEAR_TOP = 300

const ProfileDialog = lazy(() => import('../profiles/ProfileDialog'))
const LinkedTask = lazy(() => import('./LinkedTask'))
const LinkCards = lazy(() => import('../modules/references/LinkCards'))
const MadeThing = lazy(() => import('../modules/references/MadeThing'))
const MadeIntoChips = lazy(() => import('../modules/references/MadeThing').then((module) => ({ default: module.MadeIntoChips })))

/** A message's own words, with its links, for finding the things it links to. */
function linkedThings(message: ConversationMessage) {
  const parsed = parseMessageContent(message.content)
  const text = parsed ? parsed.nodes.map((node) => (node.type === 'text' ? node.text : ' ')).join('') : message.plainText
  return thingsLinkedIn(text ?? '')
}

function prefersReducedMotion() {
  return typeof window.matchMedia === 'function' && window.matchMedia('(prefers-reduced-motion: reduce)').matches
}

/** Sample a single visible row, without measuring the history on every scroll.
 * A pointer over a sheet or the jump bar must never become our anchor. */
function readingPosition(list: HTMLElement) {
  const box = list.getBoundingClientRect()
  const hit = document.elementFromPoint?.(box.left + box.width / 2, box.top + Math.min(40, box.height / 2))
  if (!hit || hit === list || !list.contains(hit)) return null
  let row = hit
  while (row.parentElement && row.parentElement !== list) row = row.parentElement
  return { row, offset: row.getBoundingClientRect().top - box.top }
}

function restorePosition(list: HTMLElement, anchor: ReturnType<typeof readingPosition>) {
  if (!anchor || !list.contains(anchor.row) || !list.clientHeight) return
  const row = anchor.row.getBoundingClientRect()
  const offset = row.top - list.getBoundingClientRect().top
  // The keyboard can leave less room than the original offset. Bring
  // the whole preview into view until the reader has that room again.
  let wanted = anchor.offset
  if (anchor.row.matches('a')) {
    const preview = anchor.row.closest('.aw-linkcards__item')?.getBoundingClientRect() ?? row
    wanted = Math.min(wanted, Math.max(0, list.clientHeight - (preview.bottom - row.top)))
  }
  if (Math.abs(offset - wanted) >= 1) list.scrollTop += offset - wanted
}

/** Kept by a channel only while switching between Messages and its page
 * tabs. No message text, DOM nodes or persistent storage. */
export type TimelinePlace = {
  path: string
  top: number
  rowId?: string
  offset: number
  revision: string | number
  showLatest: boolean
}

export function DayDivider({ label }: { label: string }) {
  return (
    <div aria-label={label} className="aw-day" role="separator">
      <span>{label}</span>
    </div>
  )
}

export function NewDivider() {
  return (
    <div aria-label="New messages" className="aw-newline" role="separator">
      <span>New</span>
    </div>
  )
}

/** Where unread starts when a conversation opens, for the "new messages" bar. */
export type UnreadSummary = {
  /** Unread messages from others among those loaded. */
  count: number
  /** Unread goes back past the loaded messages. */
  more: boolean
  /** When the first unread message was sent, if it's loaded. */
  since: string | null
}

function unreadLabel(unread: UnreadSummary) {
  const count = unread.more ? `${unread.count}+ new messages` : countLabel(unread.count, 'new message')
  if (!unread.since) return count
  const sameDay = new Date(unread.since).toDateString() === new Date().toDateString()
  return `${count} since ${sameDay ? formatTime(unread.since) : formatDateTime(unread.since)}`
}

/**
 * The scrolling message list. Sticks to the newest message unless you've
 * scrolled up to read, keeps your place when earlier messages load above, and
 * scrolls a linked message (`#message-…`) into view, loading earlier pages to
 * find it.
 */
export function ConversationTimeline({
  busy = false,
  children,
  followLinks = true,
  hasOlder = false,
  label,
  olderKey = 0,
  onLoadOlder,
  place,
  referenceLayout,
  revision,
  stickKey,
  taskJumpLabel,
  unread = null,
}: {
  busy?: boolean
  children: ReactNode
  /** Answer `#message-…` links. Only the page's main list does, not a thread beside it. */
  followLinks?: boolean
  /** There are earlier messages to load. */
  hasOlder?: boolean
  label: string
  /** Changes when earlier messages are added above, such as how many are loaded. */
  olderKey?: number
  /** Loads the page before the oldest shown; called near the top and to find a linked message. */
  onLoadOlder?: () => void
  /** A channel may temporarily replace its log with a page. */
  place?: RefObject<TimelinePlace | null>
  /** One resolved layout for every link in the conversation. */
  referenceLayout?: ReferenceLayout
  /** Changes when content is added at the bottom, for example the highest sequence plus pending sends. */
  revision: string | number
  /** Changes when you send: the list goes back to the newest message. */
  stickKey?: string | number
  /** The current layout can omit the task preview and its jump commands. */
  taskJumpLabel?: string
  /** Unread when the conversation opened; shows a bar to jump up to the New line while it's out of sight. */
  unread?: UnreadSummary | null
}) {
  const scroller = useRef<HTMLDivElement>(null)
  const pinned = useRef(true)
  const reading = useRef<ReturnType<typeof readingPosition>>(null)
  const workspace = useContext(WorkspaceContext)
  const location = useLocation()
  const navigate = useNavigate()
  const [showLatest, setShowLatest] = useState(false)
  const [jumpHidden, setJumpHidden] = useState(false)
  const [newlineAbove, setNewlineAbove] = useState(false)
  const [inspection, setInspection] = useState<{ link: HTMLAnchorElement; target: TaskTarget } | null>(null)
  const closeTask = () => {
    const list = scroller.current
    if (list) {
      restorePosition(list, reading.current)
      pinned.current = !showLatest && list.scrollHeight - list.scrollTop - list.clientHeight < PINNED_SLACK
    }
    setInspection(null)
  }
  // Where the list stood after the last render, to keep your place when older messages load.
  const last = useRef({ height: 0, top: 0, olderKey, revision, showLatest })
  const lastTop = useRef(0)
  const linking = followLinks && location.hash.startsWith('#message-')

  // Earlier messages went in above: move down by what they added, so the
  // message you were reading stays put.
  useLayoutEffect(() => {
    const element = scroller.current
    if (!element) return
    if (last.current.olderKey !== olderKey && !pinned.current) {
      element.scrollTop = last.current.top + (element.scrollHeight - last.current.height)
    }
    last.current = { height: element.scrollHeight, top: element.scrollTop, olderKey, revision, showLatest }
  })

  useLayoutEffect(() => {
    const element = scroller.current
    if (!element || linking) return
    if (pinned.current) {
      element.scrollTop = element.scrollHeight
      setShowLatest(false)
    } else {
      setShowLatest(true)
    }
    // Only new content at the bottom moves the list, never older pages.
  }, [revision, linking])

  // Your own message goes to the bottom, wherever you were reading.
  useLayoutEffect(() => {
    const element = scroller.current
    if (!element || stickKey === undefined) return
    pinned.current = true
    element.scrollTop = element.scrollHeight
    setShowLatest(false)
  }, [stickKey])

  useLayoutEffect(() => {
    const list = scroller.current
    if (!place || !list) return
    const saved = place.current
    if (saved?.path === location.pathname && !window.location.hash.startsWith('#message-')) {
      const row = saved.rowId ? document.getElementById(saved.rowId) : null
      pinned.current = false
      list.scrollTop = saved.top
      reading.current = row && list.contains(row) ? { row, offset: saved.offset } : readingPosition(list)
      restorePosition(list, reading.current)
      lastTop.current = list.scrollTop
      last.current.top = list.scrollTop
      setShowLatest(saved.showLatest || saved.revision !== last.current.revision)
    }
    return () => {
      const row = reading.current?.row.closest('.aw-msg[id]')
      place.current = pinned.current ? null : {
        path: location.pathname,
        top: list.scrollTop,
        rowId: row?.id,
        offset: row ? row.getBoundingClientRect().top - list.getBoundingClientRect().top : 0,
        revision: last.current.revision,
        showLatest: last.current.showLatest,
      }
    }
  }, [location.pathname, place])

  // Stay on the newest message, or hold the visible row still when resizing,
  // rewrapping text or loading a preview above the reader's place.
  useEffect(() => {
    const element = scroller.current
    if (!element || typeof ResizeObserver === 'undefined') return undefined
    const stick = () => {
      if (pinned.current) {
        if (!window.location.hash.startsWith('#message-')) element.scrollTop = element.scrollHeight
      } else {
        restorePosition(element, reading.current)
      }
      last.current = { ...last.current, height: element.scrollHeight, top: element.scrollTop }
    }
    const observer = new ResizeObserver(stick)
    observer.observe(element)
    for (const child of element.children) observer.observe(child)
    // Parts that arrive on their own (a thread's first message loads
    // separately) are new children: watch them too, or the list stays at the
    // top while they push the newest message out of sight.
    const added =
      typeof MutationObserver === 'undefined'
        ? null
        : new MutationObserver((changes) => {
            for (const change of changes) {
              for (const node of change.removedNodes) if (node instanceof Element) observer.unobserve(node)
              for (const node of change.addedNodes) if (node instanceof Element) observer.observe(node)
            }
            stick()
          })
    added?.observe(element, { childList: true })
    return () => {
      observer.disconnect()
      added?.disconnect()
    }
  }, [])

  // A copied message link scrolls to that message and highlights it, loading
  // earlier pages until it's there. The link then leaves the address, so new
  // messages are followed again.
  useEffect(() => {
    if (!linking) return
    const id = location.hash.slice(1)
    const found = document.getElementById(id)
    const target = found && scroller.current?.contains(found) ? found : null
    if (!target) {
      if (busy) return
      if (hasOlder && onLoadOlder) onLoadOlder()
      // Not here at all (removed, or never in this conversation): stop looking.
      else navigate({ pathname: location.pathname, search: location.search }, { replace: true, preventScrollReset: true })
      return
    }
    pinned.current = false
    reading.current = null
    target.scrollIntoView({ block: 'center' })
    target.classList.add('is-linked')
    window.setTimeout(() => target.classList.remove('is-linked'), 2600)
    navigate({ pathname: location.pathname, search: location.search }, { replace: true, preventScrollReset: true })
  }, [busy, hasOlder, linking, location.hash, location.pathname, location.search, navigate, olderKey, onLoadOlder, revision])

  // Whether the New line is above what's on screen, for the jump bar.
  const checkNewline = () => {
    const element = scroller.current
    const line = element?.querySelector<HTMLElement>('.aw-newline')
    if (!element || !line) {
      setNewlineAbove(false)
      return
    }
    const above = line.getBoundingClientRect().bottom < element.getBoundingClientRect().top + 8
    setNewlineAbove(above)
    // Once you've seen it, the bar has done its job.
    if (!above) setJumpHidden(true)
  }
  useLayoutEffect(() => {
    if (unread && !jumpHidden) checkNewline()
    // Re-check as the list settles on the newest message.
  }, [unread, jumpHidden, revision])

  const jumpToNew = () => {
    const element = scroller.current
    const line = element?.querySelector<HTMLElement>('.aw-newline')
    setJumpHidden(true)
    if (!element) return
    if (!line) {
      element.scrollTo({ top: 0, behavior: prefersReducedMotion() ? 'auto' : 'smooth' })
      return
    }
    pinned.current = false
    line.scrollIntoView({ block: 'start', behavior: prefersReducedMotion() ? 'auto' : 'smooth' })
  }

  return (
    <div className="aw-timeline-wrap">
      {unread && unread.count > 0 && newlineAbove && !jumpHidden ? (
        <div className="aw-jumpbar" role="status">
          <span className="aw-jumpbar__text">{unreadLabel(unread)}</span>
          <Button icon="arrow-up" onClick={jumpToNew} size="sm" variant="ghost">
            Jump
          </Button>
          <IconButton icon="x" label="Hide" onClick={() => setJumpHidden(true)} size="sm" tooltip={false} />
        </div>
      ) : null}
      <div
        aria-busy={busy}
        aria-label={label}
        className="aw-timeline"
        onClickCapture={(event) => {
          if (!taskJumpLabel) return
          const selected = taskTarget(event, workspace?.slug ?? currentWorkspaceSlug(), workspace?.id)
          if (!selected) return
          event.preventDefault()
          // Keep the link itself in place through reflow and new messages.
          // A hit test while the sheet is up would find the sheet instead.
          const offset = selected.link.getBoundingClientRect().top - event.currentTarget.getBoundingClientRect().top
          reading.current = { row: selected.link, offset }
          pinned.current = false
          setInspection(selected)
        }}
        onKeyDown={(event) => {
          if (event.key !== 'End' || event.defaultPrevented || event.nativeEvent.isComposing) return
          if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return
          if (!(event.target instanceof Element) || !event.target.matches('.aw-msg, .aw-msg a')) return
          const scope = event.currentTarget.closest('.aw-threadpanel, main')
          const box = scope?.querySelector<HTMLTextAreaElement>('[data-composer="conversation"] textarea:enabled')
          if (!box) return
          event.preventDefault()
          event.currentTarget.scrollTop = event.currentTarget.scrollHeight
          box.focus({ preventScroll: true })
        }}
        onScroll={(event) => {
          if (inspection) return
          const element = event.currentTarget
          if (!element.clientHeight) return
          pinned.current = element.scrollHeight - element.scrollTop - element.clientHeight < PINNED_SLACK
          // A resize that moved the link into view isn't a new reading
          // position. Only a scroll away from it should replace the anchor.
          const restored = reading.current?.row.matches('a') && element.scrollTop === last.current.top
          if (!restored) reading.current = pinned.current ? null : readingPosition(element)
          if (pinned.current) setShowLatest(false)
          const movingUp = element.scrollTop < lastTop.current
          lastTop.current = element.scrollTop
          last.current = { ...last.current, top: element.scrollTop }
          if (movingUp && element.scrollTop < NEAR_TOP && hasOlder && onLoadOlder) onLoadOlder()
          if (unread && !jumpHidden) checkNewline()
        }}
        ref={scroller}
        role="log"
      >
        <ReferenceModules.Provider value={referenceLayout}>{children}</ReferenceModules.Provider>
      </div>
      {inspection ? (
        <Dialog detail onClose={closeTask} open returnFocus={{ current: inspection.link }} title="Linked task">
          <BackCloses alsoOnDesktop close={closeTask} open />
          <Suspense
            fallback={
              <ThingDetail busy label="Opening task" onClose={closeTask}>
                <DocumentSkeleton label="Opening task" paragraphs={2} />
              </ThingDetail>
            }
          >
            <LinkedTask onClose={closeTask} target={inspection.target} />
          </Suspense>
        </Dialog>
      ) : null}
      {showLatest ? (
        <button
          className="aw-latest"
          onClick={() => {
            const element = scroller.current
            if (!element) return
            element.scrollTo({ top: element.scrollHeight, behavior: prefersReducedMotion() ? 'auto' : 'smooth' })
            pinned.current = true
            setShowLatest(false)
          }}
          type="button"
        >
          <Icon name="arrow-down" size={14} />
          New messages
        </button>
      ) : null}
      {taskJumpLabel ? <TaskJump label={taskJumpLabel} list={scroller} quiet={showLatest} /> : null}
    </div>
  )
}

/** "This message was removed." or, when someone else removed it, who did. */
function removedLabel(message: ConversationMessage) {
  const remover = message.removed?.removedBy
  return remover && remover.id !== message.author.id ? `Removed by ${remover.displayName}.` : 'This message was removed.'
}

function EditedMark({ message, onOpenHistory }: { message: ConversationMessage; onOpenHistory?: (message: ConversationMessage) => void }) {
  const title = message.editedAt ? `Edited ${formatFullDate(message.editedAt)}` : 'Edited'
  if (!onOpenHistory) {
    return (
      <span className="aw-msg__edited" title={title}>
        (edited)
      </span>
    )
  }
  return (
    <button
      aria-label={`${title}. Show earlier versions`}
      className="aw-msg__edited"
      onClick={() => onOpenHistory(message)}
      title={title}
      type="button"
    >
      (edited)
    </button>
  )
}

export function MessageRow({
  anchor = true,
  continued = false,
  conversationId,
  editor,
  entry,
  extras,
  highlighted = false,
  onOpenHistory,
  reactions,
  showWork = true,
  toolbar,
  viewerId,
}: {
  /** Links to the message land here. Off for a copy shown elsewhere, such as atop its thread. */
  anchor?: boolean
  continued?: boolean
  /** Where the message is, for hiding one of its link previews. */
  conversationId?: string
  /** Replaces the body while the message is being edited. */
  editor?: ReactNode
  entry: ConversationTimelineEntry
  extras?: ReactNode
  highlighted?: boolean
  /** Opens the message's earlier versions from its "(edited)" mark. */
  onOpenHistory?: (message: ConversationMessage) => void
  /** The reaction chips, shown under the body (never for a removed message). */
  reactions?: ReactNode
  /** Say how long an agent worked on it, with its steps (layout part `talk.agent_work`). */
  showWork?: boolean
  /** The hover actions; none for a message shown read-only. */
  toolbar?: ReactNode
  viewerId?: string
}) {
  const [profileOpen, setProfileOpen] = useState(false)
  // C2.31: on a phone, holding a message opens its actions in a bottom sheet.
  const phone = usePhoneWidth()
  const [sheetOpen, setSheetOpen] = useState(false)
  const sheeted = phone && Boolean(toolbar) && !editor
  const press = useLongPress(sheeted ? () => setSheetOpen(true) : undefined)
  const message = entry.message
  if (!message) return null
  const kind = actorKind(message.author.kind)
  const removed = Boolean(message.removed)
  const edited = !removed && (message.revision > 1 || Boolean(message.editedAt))
  const linked = removed ? [] : linkedThings(message)
  return (
    <article
      aria-label={`${message.author.displayName}, ${formatTime(entry.createdAt)}`}
      className={[
        'aw-msg',
        continued ? 'is-continued' : '',
        message.author.id === viewerId ? 'is-mine' : '',
        kind === 'agent' ? 'is-agent' : '',
        highlighted && !removed ? 'is-highlighted' : '',
        removed ? 'is-removed' : '',
        editor ? 'is-editing' : '',
      ]
        .filter(Boolean)
        .join(' ')}
      id={anchor ? `message-${message.id}` : undefined}
      style={kind === 'agent' ? ({ '--msg-who': faceColor(message.author.id) } as CSSProperties) : undefined}
      // Focusable by tap, not Tab: touch screens have no hover, so tapping a
      // message is how its toolbar appears (see .aw-msg:focus-within).
      tabIndex={-1}
      {...press}
      onContextMenu={sheeted ? (event) => event.preventDefault() : undefined}
    >
      <div className="aw-msg__gutter">
        {continued ? (
          <time className="aw-msg__gutter-time" dateTime={entry.createdAt} title={formatFullDate(entry.createdAt)}>
            {formatTime(entry.createdAt).replace(/\s?[AP]M$/i, '')}
          </time>
        ) : (
          <Avatar kind={kind} name={message.author.displayName} seed={message.author.id} size={36} src={message.author.avatarUrl} />
        )}
      </div>
      <div className="aw-msg__main">
        {continued ? null : (
          <div className="aw-msg__meta">
            <span className="aw-msg__author">
              {/* C2.17: the name opens their profile. */}
              <button
                aria-haspopup="dialog"
                className="aw-msg__author-button"
                onClick={() => setProfileOpen(true)}
                type="button"
              >
                {message.author.displayName}
              </button>
            </span>
            <ActorTag kind={kind} />
            {message.via ? <span className="aw-msg__via">via {message.via}</span> : null}
            {message.saved && !removed ? <Icon className="aw-msg__saved" label="Saved for later" name="bookmark" size={14} /> : null}
            <time className="aw-msg__time" dateTime={entry.createdAt} title={formatFullDate(entry.createdAt)}>
              {formatTime(entry.createdAt)}
            </time>
            {edited ? <EditedMark message={message} onOpenHistory={onOpenHistory} /> : null}
          </div>
        )}
        {removed ? (
          <p className="aw-msg__removed">{removedLabel(message)}</p>
        ) : editor ? (
          editor
        ) : (
          <div className="aw-msg__body">
            {message.replyTo ? <ReplyQuote value={message.replyTo} /> : null}
            {message.work && showWork ? <WorkedLine work={message.work} /> : null}
            <MessageContent
              actors={message.mentionedActors ?? []}
              content={message.content}
              fallbackPlainText={message.plainText}
              previews={linked}
              viewerId={viewerId}
              workItems={message.referencedWorkItems ?? []}
            />
            {continued && edited ? (
              <>
                {' '}
                <EditedMark message={message} onOpenHistory={onOpenHistory} />
              </>
            ) : null}
            {message.attachments?.length ? <Attachments files={normalizeFiles(message.attachments)} /> : null}
            {message.links?.length ? <LinkAttachments links={normalizeLinks(message.links)} /> : null}
            {message.linkPreviews?.length ? (
              <LinkPreviews
                canHide={Boolean(viewerId) && viewerId === message.author.id}
                conversationId={conversationId}
                messageId={message.id}
                previews={normalizeLinkPreviews(message.linkPreviews)}
              />
            ) : null}
            {/* C2.20: what this message was made into, as the reader may see it. */}
            {message.madeInto?.length ? (
              <Suspense fallback={null}>
                <MadeIntoChips things={message.madeInto} />
              </Suspense>
            ) : null}
            {/* C2.23: a card for each thing in this app it links to, as the reader may see it. */}
            {linked.length ? (
              <Suspense fallback={null}>
                <LinkCards addresses={linked} />
              </Suspense>
            ) : null}
          </div>
        )}
        {removed || editor || !message.forwarded ? null : <ForwardedQuote value={message.forwarded} />}
        {profileOpen ? (
          <Suspense fallback={null}>
            <ProfileDialog accountId={message.author.id} name={message.author.displayName} onClose={() => setProfileOpen(false)} />
          </Suspense>
        ) : null}
        {removed || editor ? null : reactions}
        {extras}
      </div>
      {editor || !toolbar || (sheeted && sheetOpen) ? null : (
        <div aria-label="Message actions" className="aw-msg__toolbar" role="toolbar">
          {toolbar}
        </div>
      )}
      {sheeted && sheetOpen ? (
        <Sheet label="Message actions" onClose={() => setSheetOpen(false)}>
          <div
            aria-label="Message actions"
            className="aw-msg__sheet-actions"
            onClickCapture={(event) => {
              // An action that opens a menu keeps the sheet; any other closes it once done.
              const button = (event.target as HTMLElement).closest('button')
              if (button && !button.hasAttribute('aria-haspopup')) window.setTimeout(() => setSheetOpen(false), 0)
            }}
            role="toolbar"
          >
            {toolbar}
          </div>
        </Sheet>
      ) : null}
    </article>
  )
}

function eventIcon(kind: string): IconName {
  if (kind.includes('approval') || kind.includes('question')) return 'circle-help'
  if (kind.includes('failed')) return 'triangle-alert'
  if (kind.includes('interrupt') || kind.includes('cancel')) return 'stop'
  if (kind.includes('completed') || kind.includes('succeeded')) return 'circle-check'
  if (kind.includes('pull_request')) return 'pull-request'
  if (kind.includes('publish') || kind.includes('branch')) return 'branch'
  if (kind.includes('recovery')) return 'retry'
  return 'terminal'
}

function eventTone(kind: string) {
  if (kind.includes('failed')) return 'danger' as const
  if (kind.includes('completed')) return 'success' as const
  if (kind.includes('approval') || kind.includes('question') || kind.includes('blocked')) return 'warning' as const
  return undefined
}

export function WorkerEventRow({ actor = 'The agent', createdAt, event }: { actor?: string; createdAt: string; event: ConversationWorkerEvent }) {
  const label = eventLabel(event.kind)
  // The icon already says what kind of step it was; the words say what happened.
  return (
    <ActivityRow compact createdAt={createdAt} icon={eventIcon(event.kind)} tone={eventTone(event.kind)}>
      <span className="aw-event__who"><strong>{actor}</strong>{' · '}</span>
      <span title={label}>{event.summary.trim() || label}</span>
    </ActivityRow>
  )
}

export function SystemRow({ createdAt, event }: { createdAt: string; event?: ConversationSystemEvent | null }) {
  if (event?.type === 'made_into') {
    const word = event.thingKind.replace(/_/g, ' ')
    return (
      <ActivityRow actor={event.actorName ?? 'Someone'} compact createdAt={createdAt} icon="link">
        made {event.messageId ? 'a message here' : 'this'} into{' '}
        <Suspense fallback={`a ${word}`}>
          <MadeThing id={event.thingId} kind={event.thingKind} />
        </Suspense>
      </ActivityRow>
    )
  }
  return (
    <ActivityRow compact createdAt={createdAt} icon="info">
      The conversation settings changed.
    </ActivityRow>
  )
}

/** "Mara", "Mara and Rook", "Mara, Rook and 2 others". */
function namesLabel(names: readonly string[]) {
  if (names.length <= 2) return names.join(' and ')
  return `${names[0]}, ${names[1]} and ${countLabel(names.length - 2, 'other')}`
}

/**
 * A run of working notes (AWD-220), folded to one line: how many, who wrote
 * them, when, and the start of the newest. Opening it shows the notes as
 * they were written. A link to one of them opens the fold.
 */
function NotesFold({ children, entries }: { children: ReactNode; entries: readonly ConversationTimelineEntry[] }) {
  const location = useLocation()
  const linked = entries.some((entry) => entry.message && location.hash === `#message-${entry.message.id}`)
  const [open, setOpen] = useState(linked)
  if (linked && !open) setOpen(true)
  const first = entries[0]
  const last = entries[entries.length - 1]
  const names = [...new Set(entries.map((entry) => entry.message?.author.displayName ?? ''))].filter(Boolean)
  const from = formatTime(first.createdAt)
  const to = formatTime(last.createdAt)
  const preview = last.message?.plainText.trim().split('\n')[0] ?? ''
  return (
    <div className={open ? 'aw-notes is-open' : 'aw-notes'} data-part="working-notes">
      <button aria-expanded={open} className="aw-notes__toggle" onClick={() => setOpen(!open)} type="button">
        <span className="aw-notes__icon">
          <Icon name={open ? 'chevron-down' : 'chevron-right'} size={14} />
        </span>
        <span className="aw-notes__line">
          <span className="aw-notes__count">{countLabel(entries.length, 'working note')}</span>
          <span className="aw-notes__meta">
            {' · '}
            {namesLabel(names)}
            {' · '}
            <time dateTime={first.createdAt} title={formatFullDate(first.createdAt)}>
              {from === to ? from : `${from} to ${to}`}
            </time>
          </span>
          {open || !preview ? null : <span className="aw-notes__preview">{preview}</span>}
        </span>
      </button>
      {open ? <div className="aw-notes__list">{children}</div> : null}
    </div>
  )
}

/**
 * An agent's work on one reply, folded into one box (AWD-338): its interim
 * messages, or a run's steps, the way a coding agent shows its work. Open
 * while it is the newest thing here, so it can be watched; once anything
 * follows (usually the answer), it closes on its own unless someone opened
 * or closed it by hand. A link to one of its messages opens it.
 */
function WorkFold({
  children,
  entries,
  name,
  state,
}: {
  children: ReactNode
  entries: readonly ConversationTimelineEntry[]
  name: string
  state: WorkState
}) {
  const location = useLocation()
  const linked = entries.some((entry) => entry.message && location.hash === `#message-${entry.message.id}`)
  const [chosen, setChosen] = useState<boolean | null>(linked ? true : null)
  if (linked && chosen !== true) setChosen(true)
  const open = chosen ?? (state !== 'past')
  const title = state === 'updates' ? `Updates from ${name}` : state === 'working' ? `${name} is working` : `${name} worked`
  const first = entries[0]
  const last = entries[entries.length - 1]
  const from = formatTime(first.createdAt)
  const to = formatTime(last.createdAt)
  const latest = last.message?.plainText.trim().split('\n')[0] ?? last.workerEvent?.summary ?? ''
  return (
    <div className={open ? 'aw-work is-open' : 'aw-work'} data-part="agent-work">
      <button aria-expanded={open} className="aw-work__toggle" onClick={() => setChosen(!open)} type="button">
        <span className="aw-work__icon">{state === 'working' ? <Dots /> : <Icon name={open ? 'chevron-down' : 'chevron-right'} size={14} />}</span>
        <span className="aw-work__line">
          <span className="aw-work__title">{title}</span>
          <span className="aw-work__meta">
            {' · '}
            {countLabel(entries.length, 'step')}
            {' · '}
            <time dateTime={first.createdAt} title={formatFullDate(first.createdAt)}>
              {from === to ? from : `${from} to ${to}`}
            </time>
          </span>
          {open || !latest ? null : <span className="aw-work__preview">{latest}</span>}
        </span>
      </button>
      {open ? <div className="aw-work__list">{children}</div> : null}
    </div>
  )
}

/** Who a work fold's entry belongs to: the author of an interim message, or the run behind a step. */
function workOwner(entry: ConversationTimelineEntry): string | null {
  if (entry.message) return entry.message.interim && !entry.message.removed ? `message:${entry.message.author.id}` : null
  if (entry.workerEvent) return `run:${entry.workerEvent.agentRunId}`
  return null
}

/** How long after its last interim message an agent still reads as working. */
const INTERIM_LIVE_MS = 10 * 60 * 1000

type WorkState = 'working' | 'updates' | 'past'

/** An answer on screen owns the working line. Its updates stay open.
 * Only fall back to the age of a note when the claim doesn't tell us. */
function workState(
  run: { entries: ConversationTimelineEntry[]; work: string | null } | null,
  activeRunId: string | null,
  interim: WorkState | undefined,
): WorkState {
  if (!run?.work) return 'past'
  if (run.work.startsWith('run:')) return activeRunId !== null && run.work === `run:${activeRunId}` ? 'working' : 'past'
  if (interim) return interim
  const last = run.entries[run.entries.length - 1]
  return Date.now() - new Date(last.createdAt).getTime() < INTERIM_LIVE_MS ? 'working' : 'past'
}

/** Day dividers, the New line and Slack-style grouping for a run of timeline entries. */
export function TimelineEntries({
  activeRunId = null,
  agentName,
  conversationId,
  entries,
  firstUnreadSequence,
  foldNotes = true,
  foldWork = true,
  interim,
  notes,
  onOpenHistory,
  renderEditor,
  renderExtras,
  renderReactions,
  renderToolbar,
  viewerId,
}: {
  /** The run still working here, if any: only its steps show as work going on. */
  activeRunId?: string | null
  /** The name of the agent behind a run's events, by run id. */
  agentName?: (agentRunId: string) => string | undefined
  /** Where the entries are, for actions on a message such as hiding a link preview. */
  conversationId?: string
  entries: ConversationTimelineEntry[]
  /** Show the New line before the first entry at or past this sequence (above them all when unread starts earlier). */
  firstUnreadSequence?: number | null
  /**
   * Fold runs of working notes to one line each. Off in a working channel,
   * where notes are what you came to read. Your own notes, and notes that
   * mention you, are never folded.
   */
  foldNotes?: boolean
  /** Fold an agent's interim messages and run steps into one box (layout part `talk.agent_work`). */
  foldWork?: boolean
  /** How the newest interim notes relate to a live or settled answer. */
  interim?: WorkState
  /** Lines that stand among the messages by when they happened, oldest first. */
  notes?: readonly TimelineNote[]
  onOpenHistory?: (message: ConversationMessage) => void
  /** The inline editor for the message being edited, if any. */
  renderEditor?: (entry: ConversationTimelineEntry) => ReactNode
  renderExtras?: (entry: ConversationTimelineEntry) => ReactNode
  /** The reaction chips for a message. */
  renderReactions?: (entry: ConversationTimelineEntry) => ReactNode
  renderToolbar?: (entry: ConversationTimelineEntry) => ReactNode
  viewerId?: string
}) {
  const rows: ReactNode[] = []
  let previous: ConversationTimelineEntry | null = null
  let previousFolded = false
  let newShown = false
  // The run of notes or of one agent's work being folded, and its rows.
  let run: { entries: ConversationTimelineEntry[]; rows: ReactNode[]; work: string | null } | null = null
  const closeRun = (state: WorkState = 'past') => {
    if (!run) return
    const first = run.entries[0]
    if (run.work === null) {
      rows.push(
        <NotesFold entries={run.entries} key={`notes-${first.id}`}>
          {run.rows}
        </NotesFold>,
      )
    } else if (run.entries.length === 1 && !first.message) {
      // One step on its own needs no box.
      rows.push(run.rows[0])
    } else {
      const name = first.message?.author.displayName ?? (first.workerEvent ? agentName?.(first.workerEvent.agentRunId) : undefined) ?? 'The agent'
      rows.push(
        <WorkFold entries={run.entries} key={`work-${first.id}`} name={name} state={state}>
          {run.rows}
        </WorkFold>,
      )
    }
    run = null
  }
  // Notes from before the first message shown belong with what isn't loaded.
  const started = entries.length ? Date.parse(entries[0].createdAt) : 0
  const waiting = (notes ?? []).filter((note) => Date.parse(note.at) >= started)
  let noted = false
  const placeNotes = (before: number) => {
    while (waiting.length && Date.parse(waiting[0].at) < before) {
      const note = waiting.shift()!
      closeRun()
      rows.push(<Fragment key={`note-${note.id}`}>{note.node}</Fragment>)
      noted = true
    }
  }
  for (const entry of entries) {
    placeNotes(Date.parse(entry.createdAt))
    const dividers: ReactNode[] = []
    if (!previous || dayKey(previous.createdAt) !== dayKey(entry.createdAt)) {
      dividers.push(<DayDivider key="day" label={dayLabel(entry.createdAt)} />)
    }
    // What you wrote yourself is never new to you, even when it was sent from
    // somewhere that didn't mark the conversation read (a notification reply).
    const own = Boolean(viewerId && entry.message?.author.id === viewerId)
    // A note that doesn't name you: it never made the conversation unread.
    const quiet = Boolean(
      entry.message?.note &&
        !entry.message.removed &&
        !own &&
        !(viewerId && entry.message.mentionedActors?.some((actor) => actor.id === viewerId)),
    )
    const folded = foldNotes && quiet
    // So it is never what's new, folded or not (a working channel shows its notes in full).
    if (!newShown && firstUnreadSequence != null && entry.sequence >= firstUnreadSequence && !own && !quiet) {
      newShown = true
      dividers.push(<NewDivider key="new" />)
    }
    const continued = Boolean(
      entry.message &&
        previous?.message &&
        dividers.length === 0 &&
        !noted &&
        previousFolded === folded &&
        previous.message.author.id === entry.message.author.id &&
        previous.message.via === entry.message.via &&
        Date.parse(entry.createdAt) - Date.parse(previous.createdAt) < GROUP_WINDOW_MS,
    )
    previous = entry
    noted = false
    previousFolded = folded
    let row: ReactNode
    if (entry.message) {
      const highlighted = Boolean(viewerId && entry.message.mentionedActors?.some((actor) => actor.id === viewerId))
      row = (
        <MessageRow
          continued={continued}
          conversationId={conversationId}
          editor={renderEditor?.(entry)}
          entry={entry}
          extras={renderExtras?.(entry)}
          highlighted={highlighted}
          onOpenHistory={onOpenHistory}
          reactions={renderReactions?.(entry)}
          showWork={foldWork}
          toolbar={renderToolbar?.(entry)}
          viewerId={viewerId}
        />
      )
    } else if (entry.workerEvent) {
      row = <WorkerEventRow actor={agentName?.(entry.workerEvent.agentRunId)} createdAt={entry.createdAt} event={entry.workerEvent} />
    } else {
      row = <SystemRow createdAt={entry.createdAt} event={entry.system} />
    }
    const work = folded || !foldWork ? null : workOwner(entry)
    if (folded || work) {
      // A day or New line ends the run: it stays where it belongs.
      if (dividers.length) {
        closeRun()
        rows.push(<Fragment key={`dividers-${entry.id}`}>{dividers}</Fragment>)
      }
      if (run && run.work !== work) closeRun()
      run ??= { entries: [], rows: [], work }
      run.entries.push(entry)
      run.rows.push(<Fragment key={entry.id}>{row}</Fragment>)
      continue
    }
    closeRun()
    rows.push(
      <Fragment key={entry.id}>
        {dividers}
        {row}
      </Fragment>,
    )
  }
  placeNotes(Number.POSITIVE_INFINITY)
  // Work still going on is the newest thing here: it stays open to watch.
  closeRun(workState(run, activeRunId, interim))
  return <>{rows}</>
}

/** A message on its way to the server, shown dimmed and formatted until the timeline has it. */
export function PendingMessageRow({
  actors = [],
  attachments,
  links,
  content,
  continued = false,
  name,
  replyTo,
  seed,
  text,
  workItems = [],
}: {
  actors?: ConversationActor[]
  attachments?: FileAttachment[]
  links?: ComposerLink[]
  content?: MessageContentV1
  continued?: boolean
  name: string
  replyTo?: ReplyTarget
  seed?: string
  text?: string
  workItems?: ConversationWorkItemChip[]
}) {
  const hasText = Boolean(text?.trim())
  return (
    <article aria-label="Message sending" className={continued ? 'aw-msg is-pending is-continued' : 'aw-msg is-pending'}>
      <div className="aw-msg__gutter">{continued ? null : <Avatar name={name} seed={seed} size={36} />}</div>
      <div className="aw-msg__main">
        {continued ? null : (
          <div className="aw-msg__meta">
            <span className="aw-msg__author">{name}</span>
            <span className="aw-msg__time">Sending…</span>
          </div>
        )}
        <div className="aw-msg__body">
          {replyTo ? (
            <ReplyQuote value={{ messageId: replyTo.messageId, available: true, authorName: replyTo.authorName, text: replyTo.text }} />
          ) : null}
          {hasText ? (
            <MessageContent actors={actors} content={content} fallbackPlainText={text ?? ''} workItems={workItems} />
          ) : null}
          {attachments?.length ? <Attachments files={attachments} /> : null}
          {links?.length ? <LinkAttachments links={links} /> : null}
        </div>
      </div>
    </article>
  )
}

/** Whether your next message joins your last one, the way the timeline groups them. */
function continuesFrom(entries: readonly ConversationTimelineEntry[], authorId: string, now = Date.now()) {
  const last = entries.at(-1)
  return Boolean(
    last?.message &&
      last.message.author.id === authorId &&
      !last.message.via &&
      dayKey(last.createdAt) === dayKey(new Date(now).toISOString()) &&
      now - Date.parse(last.createdAt) < GROUP_WINDOW_MS,
  )
}

/** Your messages on their way, after the timeline they'll join. */
export function PendingMessages({
  entries,
  items,
  viewer,
}: {
  entries: readonly ConversationTimelineEntry[]
  items: readonly ComposerSubmission[]
  viewer: { actorId: string; displayName: string }
}) {
  if (!items.length) return null
  const joins = continuesFrom(entries, viewer.actorId)
  return (
    <>
      {items.map((item, index) => (
        <PendingMessageRow
          actors={item.mentions}
          attachments={item.attachments}
          links={item.links}
          content={item.content}
          continued={index > 0 || joins}
          key={item.idempotencyKey}
          name={viewer.displayName}
          replyTo={item.replyTo}
          seed={viewer.actorId}
          text={item.text}
          workItems={item.workItems}
        />
      ))}
    </>
  )
}

/** The name a timeline gives an account, from the last message it wrote there. */
function nameIn(entries: readonly ConversationTimelineEntry[], actorId: string) {
  for (let index = entries.length - 1; index >= 0; index -= 1) {
    const author = entries[index].message?.author
    if (author?.id === actorId) return author.displayName
  }
  return null
}

/**
 * Who else is writing a message here now (W1.6), named from the timeline.
 * The line is always there, empty when nobody is, so screen readers hear it
 * change.
 */
export function TypingNow({
  conversationId,
  entries,
  viewerId,
}: {
  conversationId: string
  entries: readonly ConversationTimelineEntry[]
  viewerId: string
}) {
  const typing = useTyping(conversationId)
  const others = Object.keys(typing).filter((id) => id !== viewerId)
  const names = others.map((id) => nameIn(entries, id)).filter((name): name is string => name !== null)
  return (
    <div aria-live="polite" className="aw-typing" data-part="conversation-typing">
      {others.length ? (
        <>
          <Dots />
          <span>{typingText(others.length, names)}</span>
        </>
      ) : null}
    </div>
  )
}

/** "Dana is typing", with names the timeline knows and "someone" for the rest. */
function typingText(count: number, names: readonly string[]) {
  if (count >= 3) return 'Several people are typing'
  if (count === 2) {
    if (names.length === 2) return `${names[0]} and ${names[1]} are typing`
    return names.length === 1 ? `${names[0]} and someone else are typing` : 'Two people are typing'
  }
  return `${names[0] ?? 'Someone'} is typing`
}

/** What an agent is writing right now, formatted as it streams in. */
export function StreamingMessageRow({ name, seed, text }: { name: string; seed: string; text: string }) {
  return (
    <article aria-label={`${name} is writing`} className="aw-msg is-streaming">
      <div className="aw-msg__gutter">
        <Avatar kind="agent" name={name} seed={seed} size={36} working />
      </div>
      <div className="aw-msg__main">
        <div className="aw-msg__meta">
          <span className="aw-msg__author">{name}</span>
          <ActorTag kind="agent" />
          <Dots label="Writing" />
        </div>
        <div className="aw-msg__body">
          <Markdown className="aw-content" source={text} />
        </div>
      </div>
    </article>
  )
}

export function OlderMessagesButton({ busy, onClick }: { busy: boolean; onClick: () => void }) {
  return (
    <div className="aw-older">
      <button className="aw-older__button" disabled={busy} onClick={onClick} type="button">
        {busy ? <Icon className="aw-spin" name="loader" size={14} /> : <Icon name="clock" size={14} />}
        {busy ? 'Loading earlier messages…' : 'Load earlier messages'}
      </button>
    </div>
  )
}
