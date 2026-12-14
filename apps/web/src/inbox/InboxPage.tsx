import { ListFilter } from 'lucide-react'
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react'
import { useQueryClient } from '@tanstack/react-query'
import { useNavigate, useSearchParams } from 'react-router-dom'

import { toastError } from '../app/mutations'
import { useSignedInWorkspaceIds } from '../auth/session'
import { useHomeExperience, type Experience } from '../experience/layout'
import { atPhrase } from '../later/when'
import BackCloses from '../shell/BackCloses'
import { useMobileWidth } from '../shell/mobileNavigation'
import { useShellPage } from '../shell/shellStore'
import {
  Button,
  EmptyState,
  ErrorState,
  Kbd,
  ListSkeleton,
  Menu,
  PageHeader,
  SegmentedControl,
  countLabel,
  showToast,
  type ToastInput,
} from '../ui'
import { useTimeToShow } from '../telemetry/useTimeToShow'
import {
  groupBySubject,
  invalidateInbox,
  isExternalHref,
  noteWorkspaces,
  postUpdate,
  needsYou,
  sectionsByNeed,
  snoozeMenu,
  unreadIds,
  useInbox,
  useUpdateInbox,
  type InboxCategory,
  type InboxNotification,
  type InboxUpdate,
  type InboxUpdateResult,
  type InboxView,
  type SnoozeTarget,
} from './api'
import { InboxViewTabs } from './InboxViewTabs'
import { NotificationDetail } from './NotificationDetail'
import { SubjectGroups } from './SubjectGroups'
import { currentView, filterParams, spacesParam, suggestedName, useInboxViews, type InboxFilter } from './views'
import './inbox.css'

const VIEWS: { value: InboxView; label: string }[] = [
  { value: 'inbox', label: 'Inbox' },
  { value: 'unread', label: 'Unread' },
  { value: 'snoozed', label: 'Snoozed' },
  { value: 'archived', label: 'Archived' },
]

/** Each filter, and what "mark all read" marks under it. */
const CATEGORIES: { value: InboxCategory; label: string; markRead: string; module?: string }[] = [
  { value: 'all', label: 'All', markRead: 'Mark all read' },
  { value: 'mentions', label: 'Mentions', markRead: 'Mark mentions read' },
  { value: 'threads', label: 'Threads', markRead: 'Mark thread replies read' },
  { value: 'tasks', label: 'Tasks', markRead: 'Mark task updates read', module: 'tasks' },
  { value: 'runs', label: 'Runs', markRead: 'Mark run updates read', module: 'runs' },
  { value: 'pull_requests', label: 'Pull requests', markRead: 'Mark pull request updates read', module: 'code' },
  { value: 'usage', label: 'Usage', markRead: 'Mark usage alerts read', module: 'runs' },
]

function isView(value: string | null): value is InboxView {
  return VIEWS.some((view) => view.value === value)
}

function isCategory(value: string | null): value is InboxCategory {
  return CATEGORIES.some((category) => category.value === value)
}

/**
 * A restore skips a notification whose group already has one in the inbox
 * (a newer one about the same thing), so it stays archived: say so rather
 * than nothing.
 */
function stayedArchived(skipped: number): string {
  return skipped === 1
    ? 'One stayed archived: a newer notification about the same thing is already in your inbox or snoozed.'
    : `${countLabel(skipped, 'notification')} stayed archived: newer ones about the same things are already in your inbox or snoozed.`
}

function typingTarget(target: EventTarget | null) {
  if (!(target instanceof HTMLElement)) return false
  return target.isContentEditable || ['INPUT', 'TEXTAREA', 'SELECT'].includes(target.tagName)
}

type ChangeOptions = {
  /** What to say when it worked, usually with Undo. */
  success?: (result: InboxUpdateResult) => ToastInput | null
  /** The toast title when it fails. */
  failed: string
}

/** Everything that needs you, from every project: read, archive, snooze and act in place. */
export function InboxPage() {
  const navigate = useNavigate()
  const queryClient = useQueryClient()
  const workspaceIds = useSignedInWorkspaceIds()
  const [params, setParams] = useSearchParams()
  const view: InboxView = isView(params.get('view')) ? (params.get('view') as InboxView) : 'inbox'
  const category: InboxCategory = isCategory(params.get('category'))
    ? (params.get('category') as InboxCategory)
    : 'all'
  const filter = CATEGORIES.find((option) => option.value === category) ?? CATEGORIES[0]
  const spacesValue = params.get('spaces')
  const spaces = useMemo(() => spacesParam(spacesValue), [spacesValue])
  const shown = useMemo<InboxFilter>(() => ({ view, category, spaces }), [view, category, spaces])
  const savedViews = useInboxViews()
  const density = currentView(savedViews.data?.views ?? [], shown)?.density ?? 'detailed'
  const inbox = useInbox(view, category, spaces)
  useTimeToShow('inbox_open', 'inbox', !inbox.isPending)
  // Where each notification lives, noted before a change takes its rows
  // out of the cache, so its Undo goes back to the same workspaces.
  const [known] = useState(() => new Map<string, string>())
  const mutation = useUpdateInbox(view, category, spaces, known)
  const [selectedId, setSelectedId] = useState<string | null>(null)
  const [detailOpen, setDetailOpen] = useState(false)
  const [helpOpen, setHelpOpen] = useState(false)
  const [marking, setMarking] = useState(false)
  // Rows picked for one action on them all (C2.10): x picks, Shift+J and Shift+K extend.
  const [choosing, setChoosing] = useState(false)
  const [picked, setPicked] = useState<Set<string>>(() => new Set())
  // In Unread, rows you read stay put until you leave the view, so you can still act on them.
  const [kept, setKept] = useState<Map<string, InboxNotification>>(() => new Map())
  const listRef = useRef<HTMLDivElement>(null)
  const pageRef = useRef<HTMLDivElement>(null)
  const listScroll = useRef(0)

  const loaded = useMemo(() => inbox.data?.pages.flatMap((page) => page.notifications) ?? [], [inbox.data])
  const notifications = useMemo(() => {
    if (view !== 'unread' || kept.size === 0) return loaded
    const present = new Set(loaded.map((item) => item.id))
    const extra = [...kept.values()].filter((item) => !present.has(item.id))
    if (extra.length === 0) return loaded
    return [...loaded, ...extra].sort((a, b) => (a.at < b.at ? 1 : a.at > b.at ? -1 : 0))
  }, [kept, loaded, view])
  const unreadCount = inbox.data?.pages[0]?.unreadCount ?? 0
  // The inbox and Unread split into what needs you and what's for your
  // information; Snoozed and Archived stay one list.
  // A layout can turn the Needs you / FYI split off; the inbox is one list then.
  const experience = useHomeExperience()
  const triage = experience.shows('workspace.inbox_triage')
  const viewTabs = experience.shows('workspace.inbox_views')
  const split = triage && (view === 'inbox' || view === 'unread')
  const sections = useMemo(
    () =>
      split
        ? sectionsByNeed(notifications)
        : [{ key: 'all' as const, title: '', groups: groupBySubject(notifications), items: notifications }],
    [notifications, split],
  )
  // Keyboard order follows the grouped order on screen.
  const ordered = useMemo(() => sections.flatMap((section) => section.groups.flatMap((group) => group.items)), [sections])
  const selectedIndex = ordered.findIndex((item) => item.id === selectedId)
  const pickedItems = useMemo(() => ordered.filter((item) => picked.has(item.id)), [ordered, picked])
  const selected = selectedIndex >= 0 ? ordered[selectedIndex] : null
  const canMarkAll =
    view !== 'archived' && view !== 'snoozed' && (category === 'all' ? unreadCount > 0 : notifications.some((item) => !item.read) || inbox.hasNextPage)

  const keep = useCallback(
    (item: InboxNotification, read: boolean | null) => {
      if (view !== 'unread') return
      setKept((current) => {
        const next = new Map(current)
        if (read === null) next.delete(item.id)
        else next.set(item.id, { ...item, read })
        return next
      })
    },
    [view],
  )

  // On a phone the preview replaces the list: start it at the top, and come back to the same place in the list.
  const showingDetail = detailOpen && Boolean(selected)
  const mobile = useMobileWidth()
  const returning = useRef(false)
  useLayoutEffect(() => {
    const scroller = pageRef.current?.closest('main')
    if (!scroller || !mobile) return
    if (showingDetail) {
      scroller.scrollTop = 0
      pageRef.current?.querySelector<HTMLElement>('.aw-inbox__back')?.focus({ preventScroll: true })
    } else if (returning.current) {
      scroller.scrollTop = listScroll.current
      listRef.current?.querySelector<HTMLElement>('[aria-current="true"] .aw-inbox__row-main')?.focus({ preventScroll: true })
    }
    returning.current = showingDetail
  }, [mobile, showingDetail])

  const choosingRows = mobile && (choosing || pickedItems.length > 0)
  const closePreview = () => {
    setDetailOpen(false)
    if (!mobile) {
      listRef.current?.querySelector<HTMLElement>('[aria-current="true"] .aw-inbox__row-main')?.focus({ preventScroll: true })
      setSelectedId(null)
    }
  }

  const resetSelection = () => {
    setChoosing(false)
    setSelectedId(null)
    setDetailOpen(false)
    setKept(new Map())
    setPicked(new Set())
  }

  const applyFilter = (next: InboxFilter) => {
    setParams(filterParams(next), { replace: true })
    resetSelection()
  }

  const setFilter = (key: 'view' | 'category', value: string) => {
    const next = new URLSearchParams(params)
    if ((key === 'view' && value === 'inbox') || (key === 'category' && value === 'all')) next.delete(key)
    else next.set(key, value)
    setParams(next, { replace: true })
    resetSelection()
  }

  const togglePick = (item: InboxNotification, on?: boolean) => {
    setChoosing(false)
    setPicked((current) => {
      const next = new Set(current)
      if (on ?? !next.has(item.id)) next.add(item.id)
      else next.delete(item.id)
      return next
    })
  }

  const undo = useCallback(
    (update: InboxUpdate) =>
      postUpdate(update, workspaceIds, noteWorkspaces(queryClient, known)).then((result) => {
        invalidateInbox(queryClient)
        if (result.refused) throw result.refused
      }),
    [known, queryClient, workspaceIds],
  )

  const change = useCallback(
    (update: InboxUpdate, options: ChangeOptions) => {
      mutation.mutate(update, {
        onSuccess: (result) => {
          const toast = options.success?.(result)
          if (toast) showToast(toast)
          // Done in some workspaces, refused in another: what's done stays
          // undoable, and the refusal still shows.
          if (result.refused) toastError(options.failed, result.refused)
        },
        onError: (reason) => toastError(options.failed, reason),
      })
    },
    [mutation],
  )

  const setRead = useCallback(
    (item: InboxNotification, read: boolean) => {
      keep(item, read)
      change({ action: read ? 'read' : 'unread', ids: [item.id] }, { failed: read ? 'It wasn’t marked read' : 'It wasn’t marked unread' })
    },
    [change, keep],
  )

  const select = useCallback(
    (item: InboxNotification | undefined, open = false) => {
      if (!item) return
      if (open && !detailOpen) listScroll.current = pageRef.current?.closest('main')?.scrollTop ?? 0
      setSelectedId(item.id)
      if (open) setDetailOpen(true)
      if (!item.read && view !== 'archived') setRead(item, true)
      // Focus moves along with the selection when it was in the list already.
      const focusRow = !open && Boolean(listRef.current?.contains(document.activeElement))
      window.requestAnimationFrame(() => {
        const row = listRef.current?.querySelector<HTMLElement>(`[data-notification="${CSS.escape(item.id)}"]`)
        row?.scrollIntoView({ block: 'nearest' })
        if (focusRow) row?.querySelector<HTMLElement>('.aw-inbox__row-main')?.focus({ preventScroll: true })
      })
    },
    [detailOpen, setDetailOpen, setRead, view],
  )

  /** After removing the selected row, move to the one that takes its place. */
  const advance = useCallback(() => {
    const next = ordered[selectedIndex + 1] ?? ordered[selectedIndex - 1]
    setSelectedId(next ? next.id : null)
    if (!next) setDetailOpen(false)
  }, [ordered, selectedIndex, setDetailOpen])

  const archive = useCallback(
    (item: InboxNotification) => {
      const ids = [item.id]
      keep(item, null)
      if (view === 'archived') {
        change(
          { action: 'restore', ids },
          {
            success: (result) =>
              result.updated.length
                ? { tone: 'success', title: 'Moved back to the inbox', onUndo: () => undo({ action: 'archive', ids: result.updated }) }
                : result.refused
                  ? null
                  : { tone: 'info', title: 'Stayed archived', description: 'A newer notification about the same thing is already in your inbox or snoozed.' },
            failed: 'It wasn’t moved back to the inbox',
          },
        )
      } else {
        change(
          { action: 'archive', ids },
          {
            success: (result) =>
              result.updated.length ? { tone: 'success', title: 'Archived', onUndo: () => undo({ action: 'restore', ids: result.updated }) } : null,
            failed: 'It wasn’t archived',
          },
        )
      }
      if (item.id === selectedId) advance()
    },
    [advance, change, keep, selectedId, undo, view],
  )

  /** After rows leave the view, the selection moves to one that stays. */
  const leaving = (ids: string[]) => {
    if (selected && ids.includes(selected.id)) {
      const next = ordered.slice(selectedIndex + 1).find((item) => !ids.includes(item.id)) ?? ordered.find((item) => !ids.includes(item.id))
      setSelectedId(next ? next.id : null)
      if (!next) setDetailOpen(false)
    }
  }

  /** Archives (in Archived, restores) several at once, with Undo: the FYI section, or what's picked. */
  const archiveMany = (items: InboxNotification[]) => {
    const ids = items.map((item) => item.id)
    if (ids.length === 0) return
    const restoring = view === 'archived'
    setKept(new Map())
    setPicked(new Set())
    change(
      { action: restoring ? 'restore' : 'archive', ids },
      {
        // Undo changes back only what changed: never a notification another
        // workspace refused.
        success: (result) => {
          // Skipped without a refusal: a newer one in the group is open.
          const skipped = restoring && !result.refused ? ids.length - result.updated.length : 0
          if (!result.updated.length) {
            return skipped ? { tone: 'info', title: 'Stayed archived', description: stayedArchived(skipped) } : null
          }
          return {
            tone: 'success',
            title: restoring
              ? `Moved ${countLabel(result.updated.length, 'notification')} back to the inbox`
              : `Archived ${countLabel(result.updated.length, 'notification')}`,
            ...(skipped ? { description: stayedArchived(skipped) } : {}),
            onUndo: () => undo({ action: restoring ? 'archive' : 'restore', ids: result.updated }),
          }
        },
        failed: restoring ? 'They weren’t moved back' : 'They weren’t archived',
      },
    )
    leaving(ids)
  }

  /** Marks what's picked read, or unread when it's all read already. */
  const readMany = (items: InboxNotification[]) => {
    const read = items.some((item) => !item.read)
    for (const item of items) keep(item, read)
    change(
      { action: read ? 'read' : 'unread', ids: items.map((item) => item.id) },
      { failed: read ? 'They weren’t marked read' : 'They weren’t marked unread' },
    )
  }

  /** Snoozes one or several until a time, or until something new happens on each. */
  const snoozeMany = (items: InboxNotification[], until: SnoozeTarget) => {
    const ids = items.map((item) => item.id)
    if (ids.length === 0) return
    for (const item of items) keep(item, null)
    setPicked(new Set())
    const when = until === 'activity' ? 'something new happens' : atPhrase(until)
    change(
      until === 'activity' ? { action: 'snooze_until_activity', ids } : { action: 'snooze', ids, snoozeUntil: until.toISOString() },
      {
        success: (result) =>
          result.updated.length
            ? {
                tone: 'success',
                title:
                  result.updated.length === 1
                    ? `Snoozed until ${when}`
                    : `Snoozed ${countLabel(result.updated.length, 'notification')} until ${when}`,
                onUndo: () => undo({ action: 'unsnooze', ids: result.updated }),
              }
            : null,
        failed: ids.length === 1 ? 'It wasn’t snoozed' : 'They weren’t snoozed',
      },
    )
    if (view !== 'snoozed') leaving(ids)
  }

  const snooze = (item: InboxNotification, until: SnoozeTarget) => snoozeMany([item], until)

  const unsnooze = (item: InboxNotification) => {
    change({ action: 'unsnooze', ids: [item.id] }, { success: () => ({ tone: 'success', title: 'Back in the inbox' }), failed: 'It’s still snoozed' })
    if (item.id === selectedId) advance()
  }

  const open = useCallback(
    (item: InboxNotification) => {
      if (!item.read) setRead(item, true)
      if (isExternalHref(item.href)) window.open(item.href, '_blank', 'noopener,noreferrer')
      // A phone preview adds a temporary entry so Back can dismiss it.
      else navigate(item.href, { replace: mobile && showingDetail })
    },
    [mobile, navigate, setRead, showingDetail],
  )

  const markedRead = (result: InboxUpdateResult): ToastInput | null =>
    result.updated.length
      ? {
          tone: 'success',
          title: `Marked ${countLabel(result.updated.length, 'notification')} read`,
          onUndo: () => undo({ action: 'unread', ids: result.updated }),
        }
      : null

  /** Marks what the current filter shows read: everything, or one kind, in the chosen spaces. */
  const markAllRead = async () => {
    setKept(new Map())
    if (category === 'all' && spaces.length === 0) {
      change({ action: 'read', all: true }, { success: markedRead, failed: 'Nothing was marked read' })
      return
    }
    setMarking(true)
    try {
      const ids = await unreadIds(category, spaces)
      if (ids.length) change({ action: 'read', ids }, { success: markedRead, failed: 'Nothing was marked read' })
      else showToast({ title: 'Nothing here is unread' })
    } catch (reason) {
      toastError('Nothing was marked read', reason)
    } finally {
      setMarking(false)
    }
  }

  const lastG = useRef(0)
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.isComposing || event.metaKey || event.ctrlKey || event.altKey || typingTarget(event.target)) return
      if (document.querySelector('[role="dialog"], [role="menu"]')) return
      const key = event.key
      // Enter on a focused action (including Approve or Back) belongs to that
      // control. Keep the inbox shortcut when walking the notification list.
      if (key === 'Enter' && event.target instanceof Element && event.target.closest('button:not(.aw-inbox__row-main), a')) return
      // The second key of a global "G then …" shortcut (G S, G A) is not ours.
      const afterG = Date.now() - lastG.current <= 1_200
      lastG.current = key === 'g' ? Date.now() : 0
      if (afterG) return
      const current = selected ?? undefined
      const many = pickedItems.length > 0
      if ((key === 'J' || key === 'K') && event.shiftKey) {
        // Extends the pick from where you are, one row at a time.
        event.preventDefault()
        const from = current ?? ordered[0]
        if (!from) return
        const next = ordered[selectedIndex + (key === 'J' ? 1 : -1)]
        togglePick(from, true)
        if (next) {
          togglePick(next, true)
          select(next)
        }
      } else if (key === 'x') {
        event.preventDefault()
        const item = current ?? ordered[0]
        if (item) {
          togglePick(item)
          if (!current) select(item)
        }
      } else if ((key === 'e' || key === 'y' || key === '#') && many) {
        event.preventDefault()
        archiveMany(pickedItems)
      } else if (key === 'u' && many) {
        event.preventDefault()
        readMany(pickedItems)
      } else if (key === 's' && (many || current) && view !== 'archived') {
        // The snooze menu: for what's picked, or for the one you're on.
        const trigger = document.querySelector<HTMLElement>(many ? '[data-snooze="many"]' : '[data-snooze="one"]')
        if (trigger) {
          event.preventDefault()
          trigger.click()
        }
      } else if (key === 'r' && current?.replyConversationId && !current.request && view !== 'archived') {
        // Reply in place: the preview opens with its reply box.
        event.preventDefault()
        select(current, true)
        window.requestAnimationFrame(() => document.getElementById('inbox-reply')?.focus())
      } else if (key === 'Escape' && (many || choosing)) {
        setChoosing(false)
        setPicked(new Set())
      } else if (key === 'j' || key === 'ArrowDown') {
        event.preventDefault()
        select(ordered[selectedIndex + 1] ?? ordered[selectedIndex] ?? ordered[0])
      } else if (key === 'k' || key === 'ArrowUp') {
        event.preventDefault()
        select(ordered[Math.max(selectedIndex - 1, 0)])
      } else if (key === 'n' && split) {
        // The next one that needs you, from the top again after the last.
        const after = ordered.slice(selectedIndex + 1).find(needsYou) ?? ordered.find(needsYou)
        if (after) {
          event.preventDefault()
          select(after)
        }
      } else if (key === 'Home' || key === 'End') {
        event.preventDefault()
        select(key === 'Home' ? ordered[0] : ordered[ordered.length - 1])
      } else if ((key === 'Enter' || key === 'o') && current) {
        event.preventDefault()
        open(current)
      } else if ((key === 'e' || key === 'y' || key === '#') && current) {
        event.preventDefault()
        archive(current)
      } else if (key === 'u' && current) {
        event.preventDefault()
        setRead(current, !current.read)
      } else if (key === 'I' && event.shiftKey && canMarkAll && !marking) {
        event.preventDefault()
        void markAllRead()
      } else if (key === 'a' && !event.repeat && current?.request?.status === 'open') {
        event.preventDefault()
        // Only the live request knows whether this reader can approve. Use
        // the same control for a key and a click, including a typed note.
        if (mobile && !showingDetail) select(current, true)
        else pageRef.current?.querySelector<HTMLButtonElement>('.aw-inbox__detail [data-request-approve]:enabled')?.click()
      } else if (key === 'Escape' && selected) {
        closePreview()
      }
    }
    document.addEventListener('keydown', onKey)
    return () => document.removeEventListener('keydown', onKey)
  })

  useShellPage({ home: true, mainClassName: 'aw-main--page' })
  const openRow = (item: InboxNotification) => choosingRows ? togglePick(item) : select(item, true)
  const caughtUp = !inbox.isPending && !inbox.isError && notifications.length === 0
  const kinds = CATEGORIES.filter((option) => !option.module || experience.moduleOn(option.module))
  const kindFilter = (
    <Menu
      items={kinds.map((option) => ({
        label: option.label,
        checked: option.value === category,
        onSelect: () => setFilter('category', option.value),
      }))}
      label="Notification kind"
      trigger={
        <Button aria-label={category === 'all' ? undefined : `Kind: ${filter.label}`} icon={ListFilter} iconEnd="chevron-down" size="sm" variant="ghost">
          {category === 'all' ? 'All kinds' : filter.label}
        </Button>
      }
    />
  )

  return (
    <>
      <div className="aw-page aw-page--full aw-inbox" data-choosing={choosingRows} data-density={density} data-detail-open={showingDetail ? 'true' : 'false'} ref={pageRef}>
        <BackCloses close={() => setDetailOpen(false)} open={mobile && showingDetail} />
        <PageHeader
          actions={
            view === 'inbox' || view === 'unread' ? (
              <Button busy={marking} disabled={!canMarkAll || mutation.isPending} icon="check" onClick={() => void markAllRead()}>
                {filter.markRead}
              </Button>
            ) : null
          }
          icon="inbox"
          title="Inbox" />
        <div className="aw-inbox__filters">
          <SegmentedControl label="Show" onChange={(value) => setFilter('view', value)} options={VIEWS} value={view} />
          {viewTabs ? (
            <InboxViewTabs
              filter={shown}
              kindFilter={kindFilter}
              onApply={applyFilter}
              suggestedName={suggestedName(shown, filter.label, VIEWS.find((option) => option.value === view)?.label ?? 'Inbox')}
            />
          ) : kindFilter}
          {mobile && notifications.length ? (
            <Button aria-pressed={choosingRows} onClick={() => {
              if (choosingRows) setPicked(new Set())
              setChoosing(!choosingRows)
            }} size="sm" variant="ghost">
              {choosingRows ? 'Cancel' : 'Select'}
            </Button>
          ) : null}
          <Button aria-expanded={helpOpen} className="aw-inbox__help-toggle" onClick={() => setHelpOpen((value) => !value)} size="sm" variant="ghost">
            Shortcuts
          </Button>
        </div>
        {helpOpen ? (
          <ul aria-label="Keyboard shortcuts" className="aw-inbox__help">
            <li><Kbd>j</Kbd> <Kbd>k</Kbd> or <Kbd>↓</Kbd> <Kbd>↑</Kbd> next, previous</li>
            {split ? <li><Kbd>n</Kbd> next that needs you</li> : null}
            <li><Kbd>Home</Kbd> <Kbd>End</Kbd> first, last</li>
            <li><Kbd>Enter</Kbd> open</li>
            <li><Kbd>Esc</Kbd> close the preview</li>
            <li><Kbd>e</Kbd> archive (restore in Archived)</li>
            <li><Kbd>u</Kbd> read or unread</li>
            <li><Kbd>s</Kbd> snooze: later today, tomorrow, next week or when something new happens</li>
            <li><Kbd>r</Kbd> reply to a mention or message</li>
            <li><Kbd>x</Kbd> pick, <Kbd>Shift</Kbd>+<Kbd>J</Kbd> <Kbd>Shift</Kbd>+<Kbd>K</Kbd> pick the next or previous too; then <Kbd>e</Kbd>, <Kbd>u</Kbd> or <Kbd>s</Kbd> act on all picked</li>
            <li><Kbd>a</Kbd> approve in the preview</li>
            <li><Kbd>Shift</Kbd>+<Kbd>I</Kbd> {filter.markRead.toLowerCase()}</li>
          </ul>
        ) : null}

        {inbox.isPending ? <ListSkeleton avatars label="Loading your inbox" rows={4} /> : null}
        {inbox.isError ? <ErrorState error={inbox.error} onRetry={() => void inbox.refetch()} title="Your inbox didn’t load" /> : null}
        {caughtUp ? (
          <EmptyState
            action={
              category !== 'all' ? (
                <Button onClick={() => setFilter('category', 'all')}>Show all kinds</Button>
              ) : view !== 'inbox' ? (
                <Button onClick={() => setFilter('view', 'inbox')}>Back to the inbox</Button>
              ) : null
            }
            icon={view === 'archived' ? 'archive' : view === 'snoozed' ? 'clock' : 'circle-check'}
            title={emptyTitle(view)}
          >
            {emptyText(view, category, experience)}
          </EmptyState>
        ) : null}

        {pickedItems.length > 0 ? (
          <div aria-label="Picked notifications" className="aw-inbox__picked" role="toolbar">
            <span className="aw-inbox__picked-count">{countLabel(pickedItems.length, 'picked', 'picked')}</span>
            <Button disabled={mutation.isPending} icon={view === 'archived' ? 'undo' : 'archive'} onClick={() => archiveMany(pickedItems)} size="sm">
              {view === 'archived' ? 'Restore' : 'Archive'}
            </Button>
            <Button disabled={mutation.isPending} onClick={() => readMany(pickedItems)} size="sm">
              {pickedItems.some((item) => !item.read) ? 'Mark read' : 'Mark unread'}
            </Button>
            {view !== 'archived' ? (
              <Menu
                items={snoozeMenu((until) => snoozeMany(pickedItems, until))}
                label="Snooze picked until"
                trigger={
                  <Button data-snooze="many" icon="clock" iconEnd="chevron-down" size="sm">
                    Snooze
                  </Button>
                }
              />
            ) : null}
            <Button onClick={() => setPicked(new Set())} size="sm" variant="ghost">
              Clear
            </Button>
          </div>
        ) : null}

        {notifications.length > 0 ? (
          <div className="aw-inbox__panes">
            <div aria-label="Notifications" className="aw-inbox__list" ref={listRef} role="group">
              {sections.map((section) =>
                section.key === 'all' ? (
                  <SubjectGroups groups={section.groups} heading="h2" key={section.key} onArchive={archive} onPick={togglePick} onRead={(item) => setRead(item, !item.read)} onSelect={openRow} picked={picked} selectedId={selectedId} view={view} />
                ) : section.items.length === 0 && section.key === 'fyi' ? null : (
                  <section aria-labelledby={`inbox-${section.key}`} className="aw-inbox__section" key={section.key}>
                    <div className="aw-inbox__section-head">
                      <h2 className="aw-inbox__section-title" id={`inbox-${section.key}`}>
                        {section.title}
                        <span className="aw-inbox__section-count">{section.items.length}</span>
                      </h2>
                      {section.key === 'fyi' && view === 'inbox' ? (
                        <Button disabled={mutation.isPending} icon="archive" onClick={() => archiveMany(section.items)} size="sm" variant="ghost">
                          Archive these
                        </Button>
                      ) : null}
                    </div>
                    {section.items.length === 0 ? (
                      // Older pages may still hold something that needs you.
                      <p className="aw-inbox__section-empty">
                        {inbox.hasNextPage ? (
                          <>
                            Nothing loaded so far needs you.{' '}
                            <button className="aw-inbox__section-more" disabled={inbox.isFetchingNextPage} onClick={() => void inbox.fetchNextPage()} type="button">
                              Check older ones
                            </button>
                          </>
                        ) : (
                          'Nothing needs you right now.'
                        )}
                      </p>
                    ) : (
                      <SubjectGroups groups={section.groups} heading="h3" onArchive={archive} onPick={togglePick} onRead={(item) => setRead(item, !item.read)} onSelect={openRow} picked={picked} selectedId={selectedId} view={view} />
                    )}
                  </section>
                ),
              )}
              {inbox.hasNextPage ? (
                <div className="aw-inbox__more">
                  <Button busy={inbox.isFetchingNextPage} onClick={() => void inbox.fetchNextPage()}>
                    Show older
                  </Button>
                </div>
              ) : null}
            </div>
            {selected ? (
              <aside aria-label="Preview" className="aw-inbox__detail">
                <NotificationDetail
                  item={selected}
                  replaceOnOpen={mobile && showingDetail}
                  onAnswered={() => {
                    showToast({ tone: 'success', title: selected.actor ? `Sent to ${selected.actor.name}` : 'Answer sent' })
                    invalidateInbox(queryClient)
                  }}
                  onArchive={() => archive(selected)}
                  onBack={closePreview}
                  onOpen={() => open(selected)}
                  onReplied={() => {
                    if (!selected.read) setRead(selected, true)
                  }}
                  onSnooze={(until) => snooze(selected, until)}
                  onToggleRead={() => setRead(selected, !selected.read)}
                  onUnsnooze={() => unsnooze(selected)}
                  view={view}
                />
              </aside>
            ) : null}
          </div>
        ) : null}
      </div>
    </>
  )
}

function emptyTitle(view: InboxView) {
  if (view === 'archived') return 'Nothing archived'
  if (view === 'snoozed') return 'Nothing snoozed'
  if (view === 'unread') return 'Nothing unread'
  return 'You’re all caught up'
}

function emptyText(view: InboxView, category: InboxCategory, experience: Pick<Experience, 'moduleOn'>) {
  if (category !== 'all') return 'Nothing of this kind here.'
  if (view === 'archived') return 'Archive notifications you’re done with and they’ll wait here.'
  if (view === 'snoozed') return 'Snooze a notification to bring it back later.'
  if (view === 'unread') return 'You’ve read everything in your inbox.'
  // Only what this workspace has (W1.39).
  const tasks = experience.moduleOn('tasks')
  const runs = experience.moduleOn('runs')
  if (tasks && runs) return 'When someone mentions you, assigns you a task, needs your approval or a run of yours ends, it shows up here.'
  if (tasks) return 'When someone mentions you, assigns you a task or needs your answer, it shows up here.'
  if (runs) return 'When someone mentions you, needs your approval or a run of yours ends, it shows up here.'
  return 'When someone mentions you or needs your answer, it shows up here.'
}
