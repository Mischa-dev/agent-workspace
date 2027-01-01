import { useQuery } from '@tanstack/react-query'
import { useState } from 'react'
import homeClaims from 'virtual:modules/slots/home'

import { toastError } from '../app/mutations'
import { answersWhere, useWorking, type WorkingAnswer } from '../conversations/working'
import { useHomeExperience } from '../experience/layout'
import { needsYou, useInbox, useUpdateInbox, type InboxNotification, type InboxUpdate, type SnoozeTarget } from '../inbox/api'
import { FAILURE_KINDS, notificationTitle, saysNothingNew } from '../inbox/kinds'
import { atPhrase } from '../later/when'
import { ownerOf } from '../modules/ownership'
import { plainPreview, showToast, type ActorKind } from '../ui'
import { actorKind } from '../ui/identityModel'
import { homeQueries, useHomeData } from './homeQueries'

/** Somebody at work right now: answering, on a task, or on a run. */
export type AtWork = {
  key: string
  who: { id: string; name: string; kind: ActorKind }
  /** What it is on: a task, a thread or the chat it is answering in. */
  on: string
  /** A state worth saying, such as "Needs approval"; none while it simply works. */
  state: string | null
  since: string | null
  href: string
  /** An answer being written: it opens into its live view. */
  answer?: WorkingAnswer
}

const RUN_STATES: Record<string, string> = {
  queued: 'Waiting for a slot',
  starting: 'Starting',
  blocked: 'Waiting on you',
  recovering: 'Recovering',
}

/** Everyone at work now, where you can see it: agents answering, then tasks they took up, then runs. */
export function useAtWork(enabled = true) {
  const home = useQuery({ ...homeQueries.working, enabled })
  const summary = useHomeData(home)
  const activity = useWorking({}, enabled)
  const working = useHomeData(activity)
  const answers = working?.answers ?? []
  const answering: AtWork[] = answers.map((answer) => ({
    key: answer.requestId,
    who: { id: answer.agent.id, name: answer.agent.name, kind: actorKind(answer.agent.kind) },
    on: answer.asked.text ? plainPreview(answer.asked.text, 80) : `Answering ${answersWhere(answer)}`,
    state: answer.waiting ? 'Waiting for an answer' : null,
    since: answer.startedAt,
    href: answer.href,
    answer,
  }))
  const runs = summary?.working ?? []
  // A task someone took up, unless their answer or run on it is already here.
  const claimed: AtWork[] = (working?.tasks ?? [])
    .filter(
      ({ task, worker }) =>
        actorKind(worker.kind) !== 'person' &&
        !answers.some((answer) => answer.agent.id === worker.id && answer.task?.id === task.id) &&
        !runs.some((run) => run.task?.id === task.id),
    )
    .map(({ href, note, startedAt, task, worker }) => ({
      key: `task:${task.id}`,
      who: { id: worker.id, name: worker.name, kind: actorKind(worker.kind) },
      on: task.title,
      state: note ?? null,
      since: startedAt,
      href,
    }))
  const running: AtWork[] = runs.map((run) => ({
    key: run.id,
    who: { id: run.agent?.id ?? run.harness ?? run.id, name: run.agent?.name ?? run.harnessName ?? 'Agent', kind: 'agent' },
    on: run.task?.title ?? run.threadName,
    state: run.approvalsWaiting > 0 ? 'Needs approval' : (RUN_STATES[run.state] ?? null),
    since: run.startedAt ?? run.createdAt,
    href: run.href,
  }))
  return {
    items: [...answering, ...claimed, ...running],
    more: Math.max(0, (summary?.workingTotal ?? 0) - (summary?.working.length ?? 0)),
    queued: summary?.queuedLaunches ?? 0,
    pending: home.isPending,
    error: home.error ?? activity.error,
    retry: () => {
      if (home.isError) void home.refetch()
      if (activity.isError) void activity.refetch()
    },
  }
}

/** The module Home's own claims say its "Needs you" belongs to. */
const INBOX = ownerOf(homeClaims, 'needsYou') ?? ''

/** Somebody is stuck until you answer, then what broke, then who wrote to you, then the rest. */
function urgency(item: InboxNotification) {
  if (item.request || item.kind === 'run_waiting') return 0
  if (FAILURE_KINDS.has(item.kind)) return 1
  return item.replyConversationId ? 2 : 3
}

/**
 * What Home shows of the inbox: what needs you, then the rest of what's new,
 * and acting on one of them in place. The one that is open stays where it is
 * after it is read, until you open another.
 */
export function useHomeQueue() {
  const experience = useHomeExperience()
  // With Inbox off (AWD-75) nothing here needs you; who is working still shows.
  const inboxOn = experience.moduleOn(INBOX)
  const inbox = useInbox('unread', 'all', [], inboxOn)
  const update = useUpdateInbox('unread', 'all')
  const triage = experience.shows('workspace.inbox_triage')
  // undefined: nothing picked yet, so the first that needs you is open; null: Today was picked.
  const [selection, setPicked] = useState<InboxNotification | null | undefined>(undefined)
  // An agent's work, open instead of an item.
  const [watching, setWatching] = useState<WorkingAnswer | null>(null)
  const data = useHomeData(inbox)
  const page = inboxOn ? data?.pages[0] : undefined
  // The manually opened copy must not outlive a refused or reset inbox.
  if (!page && selection) setPicked(undefined)
  const picked = page ? selection : undefined
  const loaded = page?.notifications ?? []
  const items = picked && !loaded.some((item) => item.id === picked.id) ? [picked, ...loaded] : loaded
  const needs = (triage ? items.filter(needsYou) : [...items]).sort((left, right) => urgency(left) - urgency(right))
  const news = triage ? items.filter((item) => !needsYou(item)) : []
  const open = picked === undefined || watching ? null : picked && (items.find((item) => item.id === picked.id) ?? picked)

  const change = (body: InboxUpdate, failed: string, done?: { title: string; undo: InboxUpdate['action'] }) =>
    update.mutate(body, {
      onSuccess: (result) => {
        // The open one stays in the queue from this copy once it has left the unread list.
        if (body.action === 'read' || body.action === 'unread') {
          const read = body.action === 'read'
          setPicked((now) => (now && result.updated.includes(now.id) ? { ...now, read } : now))
        }
        if (done && result.updated.length)
          showToast({ tone: 'success', title: done.title, onUndo: () => update.mutateAsync({ action: done.undo, ids: result.updated } as InboxUpdate).then(() => undefined) })
        if (result.refused) toastError(failed, result.refused)
      },
      onError: (reason) => toastError(failed, reason),
    })
  /** The one after this in the list, so clearing one leads to the next. */
  const next = (item: InboxNotification) => {
    const order = [...needs, ...news]
    const at = order.findIndex((candidate) => candidate.id === item.id)
    return order[at + 1] ?? order[at - 1] ?? null
  }

  return {
    inbox,
    inboxOn,
    page,
    needs,
    news,
    open,
    untouched: picked === undefined && !watching,
    unread: page?.unreadCount ?? 0,
    watching,
    watch: setWatching,
    pick: (item: InboxNotification | null) => {
      setWatching(null)
      setPicked(item)
      if (item && !item.read) change({ action: 'read', ids: [item.id] }, 'It wasn’t marked read')
    },
    close: () => {
      setWatching(null)
      setPicked(null)
    },
    toggleRead: (item: InboxNotification) => {
      setPicked(item)
      change({ action: item.read ? 'unread' : 'read', ids: [item.id] }, item.read ? 'It wasn’t marked unread' : 'It wasn’t marked read')
    },
    archive: (item: InboxNotification) => {
      setPicked(next(item))
      change({ action: 'archive', ids: [item.id] }, 'It wasn’t archived', { title: 'Archived', undo: 'restore' })
    },
    snooze: (item: InboxNotification, until: SnoozeTarget) => {
      setPicked(next(item))
      const ids = [item.id]
      change(
        until === 'activity' ? { action: 'snooze_until_activity', ids } : { action: 'snooze', ids, snoozeUntil: until.toISOString() },
        'It wasn’t snoozed',
        { title: `Snoozed until ${until === 'activity' ? 'something new happens' : atPhrase(until)}`, undo: 'unsnooze' },
      )
    },
    /** After an answer or a reply from here: it is read, and stays open to show what became of it. */
    settled: (item: InboxNotification) => {
      setPicked(item)
      // Mark-read already refreshes the inbox on settlement. An earlier read would be cancelled.
      if (!item.read) change({ action: 'read', ids: [item.id] }, 'It wasn’t marked read')
      else void inbox.refetch()
    },
  }
}

export type HomeQueue = ReturnType<typeof useHomeQueue>

/** What it is about first, then who and where, on one line each. `here` leaves the project out, on its own page. */
export function queueWords(item: InboxNotification, here = false) {
  const preview = plainPreview(item.preview, 140)
  // "Dana assigned you AW-12": the task's own name says more, and the face says who.
  if (item.kind === 'assigned' && preview) return { title: preview, detail: item.title }
  const title = item.request?.title ?? notificationTitle(item)
  const said = preview && !saysNothingNew(preview, item) && preview !== title ? preview : null
  const who = item.actor && !title.includes(item.actor.name) ? item.actor.name : null
  return { title, detail: said ?? [who, here ? null : item.projectName].filter(Boolean).join(' · ') }
}
