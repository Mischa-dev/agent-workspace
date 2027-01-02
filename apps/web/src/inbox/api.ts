import { infiniteQueryOptions, queryOptions, useInfiniteQuery, useMutation, useQueryClient, type InfiniteData, type QueryClient } from '@tanstack/react-query'
import { useState } from 'react'

import { requestJson } from '../api/client'
import { callOp } from '../api/ops'
import { queryKeys } from '../api/queryKeys'
import { useSignedInWorkspaceIds } from '../auth/session'
import { whenChoices } from '../later/when'
import { actorKind, type ActorKind } from '../ui/identityModel'
import type { MenuEntry } from '../ui/overlays'
import { formatDateTime, formatTime } from '../ui/time'
import { spaceHref } from '../app/href'
import type { ProjectListResponse } from '../projects/types'

export const inboxKeys = {
  root: queryKeys.inbox,
  list: (view: InboxView, category: InboxCategory, spaces: readonly string[] = []) => ['inbox', 'list', view, category, spaces.join(',')] as const,
  /** One notification by its id. */
  item: (id: string) => ['inbox', 'item', id] as const,
  /** One project's unread notifications (its overview). */
  project: (projectId: string) => ['inbox', 'project', projectId] as const,
}

export function invalidateInbox(queryClient: QueryClient) {
  void queryClient.invalidateQueries({ queryKey: inboxKeys.root })
}

export type InboxView = 'inbox' | 'unread' | 'snoozed' | 'archived'
export type InboxCategory = 'all' | 'mentions' | 'threads' | 'tasks' | 'runs' | 'pull_requests' | 'usage'
export type InboxAction = 'read' | 'unread' | 'archive' | 'restore' | 'snooze' | 'snooze_until_activity' | 'unsnooze'

/** A request someone raised (a question, approval or proposal), and its answer once given. */
export type InboxRequest = {
  id: string
  kind: string
  /** open, answered, expired, cancelled or superseded */
  status: string
  title: string
  options: Array<{ id: string; label: string; style: string | null }>
  allowText: boolean
  answer: { optionId: string | null; label: string | null; text: string | null } | null
}

export type InboxNotification = {
  id: string
  kind: string
  projectId: string
  projectName: string
  subject: { kind: string; id: string; title: string }
  title: string
  preview: string | null
  /** Who caused it; agents keep their square mark and Agent tag. */
  actor: { id: string; name: string; kind: ActorKind } | null
  count: number
  read: boolean
  archived: boolean
  snoozedUntil: string | null
  /** Snoozed until something new happens on it (C2.10). */
  untilActivity: boolean
  /** Mentions, DMs and thread replies: the conversation a reply in place goes to. */
  replyConversationId: string | null
  at: string
  href: string
  /** Capacity alerts: the ready tasks that could use the capacity. */
  launchHref: string | null
  /** Capacity alerts: the suggested batch, which Launch starts in one tap. */
  batch: { accountId: string; workspaceId: string | null; size: number; windowKey: string | null } | null
  request: InboxRequest | null
  /** Whether it asks something of you or is for your information (from the server). */
  attention: 'needs_you' | 'fyi'
}

export type InboxPage = {
  notifications: InboxNotification[]
  nextCursor: string | null
  unreadCount: number
}

type WireRecord = Record<string, unknown>

function asRecord(value: unknown): WireRecord {
  return value && typeof value === 'object' && !Array.isArray(value) ? (value as WireRecord) : {}
}

function text(value: unknown): string | null {
  return typeof value === 'string' ? value : null
}

/** A safe in-app path, or an https link (pull requests). Anything else opens the project. */
export function safeHref(href: string, projectId: string): string {
  if (href.startsWith('/') && !href.startsWith('//')) return href
  if (/^https:\/\/[^/\s]+\//.test(href)) return href
  return spaceHref(projectId)
}

function inAppPath(href: string | null) {
  return href && href.startsWith('/') && !href.startsWith('//') ? href : null
}

export function isExternalHref(href: string) {
  return href.startsWith('https://')
}

function normalizeRequest(value: unknown): InboxRequest | null {
  const record = asRecord(value)
  const id = text(record.id)
  const title = text(record.title)
  const status = text(record.status)
  if (!id || !title || !status) return null
  const options = Array.isArray(record.options)
    ? record.options
        .map(asRecord)
        .filter((option) => typeof option.id === 'string' && typeof option.label === 'string')
        .map((option) => ({ id: option.id as string, label: option.label as string, style: text(option.style) }))
    : []
  const answer = record.answer ? asRecord(record.answer) : null
  return {
    id,
    kind: text(record.kind) ?? 'question',
    status,
    title,
    options,
    allowText: record.allowText === true,
    answer: answer ? { optionId: text(answer.optionId), label: text(answer.label), text: text(answer.text) } : null,
  }
}

/** Agents read as agents here, whichever way they run. */
function inboxActorKind(kind: string | null): ActorKind {
  const mapped = actorKind(kind ?? 'human')
  return mapped === 'worker' ? 'agent' : mapped
}

export function normalizeNotification(value: unknown): InboxNotification | null {
  const record = asRecord(value)
  const subject = asRecord(record.subject)
  const actor = asRecord(record.actor)
  const id = text(record.id)
  const kind = text(record.kind)
  const projectId = text(record.projectId)
  const title = text(record.title)
  const at = text(record.at)
  if (!id || !kind || !projectId || !title || !at) return null
  return {
    id,
    kind,
    projectId,
    projectName: text(record.projectName) ?? '',
    subject: {
      kind: text(subject.kind) ?? 'project',
      id: text(subject.id) ?? projectId,
      title: text(subject.title) ?? '',
    },
    title,
    preview: text(record.preview),
    actor:
      text(actor.id) && text(actor.name)
        ? { id: actor.id as string, name: actor.name as string, kind: inboxActorKind(text(actor.kind)) }
        : null,
    count: typeof record.count === 'number' && record.count > 0 ? record.count : 1,
    read: record.read === true,
    archived: record.archived === true,
    snoozedUntil: text(record.snoozedUntil),
    untilActivity: record.untilActivity === true,
    replyConversationId: text(record.replyConversationId),
    at,
    href: safeHref(text(record.href) ?? '', projectId),
    launchHref: inAppPath(text(record.launchHref)),
    batch: normalizeBatch(record.batch),
    request: normalizeRequest(record.request),
    attention: record.attention === 'needs_you' ? 'needs_you' : 'fyi',
  }
}

function normalizeBatch(value: unknown): InboxNotification['batch'] {
  const record = asRecord(value)
  const accountId = text(record.accountId)
  const size = typeof record.size === 'number' && record.size > 0 ? record.size : 0
  return accountId && size ? { accountId, workspaceId: text(record.workspaceId), size, windowKey: text(record.windowKey) } : null
}

export function normalizePage(value: unknown): InboxPage {
  const record = asRecord(value)
  return {
    notifications: Array.isArray(record.notifications)
      ? record.notifications
          .map(normalizeNotification)
          .filter((item): item is InboxNotification => item !== null)
      : [],
    nextCursor: text(record.nextCursor),
    unreadCount: typeof record.unreadCount === 'number' ? record.unreadCount : 0,
  }
}

const readInbox = async (search: URLSearchParams) => normalizePage(await requestJson<unknown>(`/api/v1/inbox?${search}`))

/** One notification, read or not: for opening one the lists on screen don't hold. Empty when it is gone. */
export const notificationQuery = (id: string) =>
  queryOptions({ queryKey: inboxKeys.item(id), queryFn: () => readInbox(new URLSearchParams({ id })) })

export const inboxQuery = (view: InboxView, category: InboxCategory, spaces: readonly string[] = []) =>
  infiniteQueryOptions({
    queryKey: inboxKeys.list(view, category, spaces),
    initialPageParam: null as string | null,
    queryFn: async ({ pageParam }) => {
      const search = new URLSearchParams({ view, category, limit: '50' })
      if (spaces.length > 0) search.set('spaces', spaces.join(','))
      if (pageParam) search.set('cursor', pageParam)
      return readInbox(search)
    },
    getNextPageParam: (page) => page.nextCursor,
  })

export function useInbox(view: InboxView, category: InboxCategory, spaces: readonly string[] = [], enabled = true) {
  return useInfiniteQuery({ ...inboxQuery(view, category, spaces), enabled })
}

export type InboxUpdate =
  | { action: InboxAction; ids: string[]; snoozeUntil?: string }
  | { action: 'read' | 'archive'; all: true }

/**
 * What the server changed: the notifications that moved, for Undo. When the
 * change went to several workspaces and some refused it, `refused` is the
 * first refusal; the rest stays done and undoable.
 */
export type InboxUpdateResult = { updated: string[]; unreadCount: number; refused?: unknown }

/**
 * Notes which workspace each notification this tab has loaded lives in (its
 * space's workspace in the project list), so a change by id goes only where
 * those notifications are. DMs and spaces not loaded stay unknown.
 */
export function noteWorkspaces(queryClient: QueryClient, into: Map<string, string> = new Map()): Map<string, string> {
  const spaces = new Map<string, string>()
  for (const project of queryClient.getQueryData<ProjectListResponse>(queryKeys.projects)?.projects ?? []) {
    if (project.organizationId) spaces.set(project.id, project.organizationId)
  }
  for (const [, data] of queryClient.getQueriesData<InboxCache>({ queryKey: inboxKeys.root })) {
    // The inbox's pages, or a single page (a space's unread on its overview).
    const single = data as unknown as InboxPage | undefined
    const pages = data && Array.isArray(data.pages) ? data.pages : single && Array.isArray(single.notifications) ? [single] : []
    for (const page of pages) {
      for (const notification of Array.isArray(page?.notifications) ? page.notifications : []) {
        const workspace = spaces.get(notification.projectId)
        if (workspace) into.set(notification.id, workspace)
      }
    }
  }
  return into
}

/**
 * What the update does to a cached row: changed, or gone from this view. In
 * Unread, a row you just read stays (marked read) so you can act on it; only
 * "mark all read" empties the view at once.
 */
export function applyUpdate(
  notification: InboxNotification,
  view: InboxView,
  update: InboxUpdate,
): InboxNotification | null {
  if ('ids' in update && !update.ids.includes(notification.id)) return notification
  if ('all' in update && view !== 'inbox' && view !== 'unread') return notification
  switch (update.action) {
    case 'read':
      return view === 'unread' && 'all' in update ? null : { ...notification, read: true }
    case 'unread':
      return { ...notification, read: false }
    case 'archive':
      return view === 'archived' ? { ...notification, archived: true, read: true } : null
    case 'restore':
      return view === 'archived' ? null : { ...notification, archived: false }
    case 'snooze':
    case 'snooze_until_activity':
      return view === 'snoozed' ? notification : null
    case 'unsnooze':
      return view === 'snoozed' ? null : notification
  }
}

type InboxCache = InfiniteData<InboxPage, string | null>

export function useUpdateInbox(
  view: InboxView,
  category: InboxCategory,
  spaces: readonly string[] = [],
  shared?: Map<string, string>,
) {
  const queryClient = useQueryClient()
  const workspaceIds = useSignedInWorkspaceIds()
  // Noted before a change takes its rows out of the cache; only ever added
  // to, so changes running side by side don't lose each other's. A page
  // passes its own to route Undo the same way.
  const [own] = useState(() => new Map<string, string>())
  const known = shared ?? own
  const key = inboxKeys.list(view, category, spaces)
  return useMutation({
    mutationFn: (update: InboxUpdate) => postUpdate(update, workspaceIds, known),
    onMutate: async (update) => {
      noteWorkspaces(queryClient, known)
      await queryClient.cancelQueries({ queryKey: key })
      const previous = queryClient.getQueryData<InboxCache>(key)
      if (previous) {
        queryClient.setQueryData<InboxCache>(key, {
          ...previous,
          pages: previous.pages.map((page) => ({
            ...page,
            notifications: page.notifications
              .map((item) => applyUpdate(item, view, update))
              .filter((item): item is InboxNotification => item !== null),
          })),
        })
      }
      return { previous }
    },
    onError: (_error, _update, context) => {
      if (context?.previous) queryClient.setQueryData(key, context.previous)
    },
    onSettled: () => {
      invalidateInbox(queryClient)
      void queryClient.invalidateQueries({ queryKey: queryKeys.projects })
    },
  })
}

function readResult(value: unknown): InboxUpdateResult {
  const record = asRecord(value)
  return {
    updated: Array.isArray(record.updated) ? record.updated.filter((id): id is string => typeof id === 'string') : [],
    unreadCount: typeof record.unreadCount === 'number' ? record.unreadCount : 0,
  }
}

/** The server takes at most this many ids in one change. */
const MAX_UPDATE_IDS = 200

/**
 * One change, sent where it applies (the inbox spans workspaces, and a
 * change is made in one workspace at a time: ids from another are skipped
 * there): ids whose workspace `known` names go to that workspace only; the
 * rest, and changes to everything, go to each workspace you're in. Each
 * request is split into ones the server accepts when it names many ids.
 * With no workspaces known, one request lets the server pick yours. A
 * change a review guard holds throws, so nothing reports it done; when some
 * workspaces take it and others don't, the result says so in `refused`.
 */
export async function postUpdate(
  update: InboxUpdate,
  workspaceIds: readonly string[] = [],
  known: ReadonlyMap<string, string> = new Map(),
): Promise<InboxUpdateResult> {
  const workspaces = [...new Set(workspaceIds)]
  if (workspaces.length <= 1) return postUpdateIn(update, workspaces[0])
  const sends: Array<[string, InboxUpdate]> = []
  if ('ids' in update) {
    const byWorkspace = new Map<string, string[]>()
    const anywhere: string[] = []
    for (const id of update.ids) {
      const workspace = known.get(id)
      if (workspace && workspaces.includes(workspace)) byWorkspace.set(workspace, [...(byWorkspace.get(workspace) ?? []), id])
      else anywhere.push(id)
    }
    for (const [workspace, ids] of byWorkspace) sends.push([workspace, { ...update, ids }])
    if (anywhere.length > 0) for (const workspace of workspaces) sends.push([workspace, { ...update, ids: anywhere }])
  } else {
    for (const workspace of workspaces) sends.push([workspace, update])
  }
  const result: InboxUpdateResult = { updated: [], unreadCount: 0 }
  let landed = false
  let refused: unknown = undefined
  for (const [workspace, part] of sends) {
    try {
      const answer = await postUpdateIn(part, workspace)
      landed = true
      result.updated.push(...answer.updated)
      // Each answer counts its workspace and your DMs: the largest is a floor.
      result.unreadCount = Math.max(result.unreadCount, answer.unreadCount)
      if (answer.refused !== undefined) refused ??= answer.refused
    } catch (error) {
      refused ??= error
    }
  }
  // A DM is changed through every workspace you're in: count each id once.
  result.updated = [...new Set(result.updated)]
  if (refused === undefined) return result
  if (!landed) throw refused
  return { ...result, refused }
}

async function postUpdateIn(update: InboxUpdate, workspaceId: string | undefined): Promise<InboxUpdateResult> {
  if (!('ids' in update) || update.ids.length <= MAX_UPDATE_IDS) {
    return readResult(await callOp('notification_update', update, workspaceId ? { workspaceId } : {}))
  }
  const result: InboxUpdateResult = { updated: [], unreadCount: 0 }
  for (let start = 0; start < update.ids.length; start += MAX_UPDATE_IDS) {
    let part: InboxUpdateResult
    try {
      part = await postUpdateIn({ ...update, ids: update.ids.slice(start, start + MAX_UPDATE_IDS) }, workspaceId)
    } catch (error) {
      // Earlier parts landed: they stay done and undoable.
      if (start === 0) throw error
      return { ...result, refused: error }
    }
    result.updated.push(...part.updated)
    result.unreadCount = part.unreadCount
  }
  return result
}

/** The most unread notifications one "mark read" gathers in a category. */
const MAX_CATEGORY_READ = 1_000

/**
 * The unread notifications of one kind, every page of them, so "mark all
 * read" under a filter marks exactly what the filter shows.
 */
export async function unreadIds(category: InboxCategory, spaces: readonly string[] = []): Promise<string[]> {
  const ids: string[] = []
  let cursor: string | null = null
  do {
    const search = new URLSearchParams({ view: 'unread', category, limit: '100' })
    if (spaces.length > 0) search.set('spaces', spaces.join(','))
    if (cursor) search.set('cursor', cursor)
    const page = normalizePage(await requestJson<unknown>(`/api/v1/inbox?${search}`))
    ids.push(...page.notifications.map((item) => item.id))
    cursor = page.nextCursor
  } while (cursor && ids.length < MAX_CATEGORY_READ)
  return ids
}

/**
 * Snooze choices, in the viewer's own time zone and by the same rules as
 * Later's reminders: "Later today" only while the day has some left, and the
 * morning after the night's sleep.
 */
export function snoozeChoices(now = new Date()): Array<{ id: string; label: string; until: Date }> {
  const quick = whenChoices(now)
  const pick = (id: string) => quick.find((choice) => choice.id === id)!
  const hour = now.getHours()
  return [
    ...(hour >= 5 && hour < 18 ? [{ id: 'later', label: 'Later today', until: new Date(now.getTime() + 3 * 60 * 60 * 1000) }] : []),
    { id: 'tomorrow', label: pick('tomorrow').label, until: pick('tomorrow').at },
    { id: 'next-week', label: pick('next-week').label, until: pick('next-week').at },
  ]
}

/** Notifications grouped by what they're about, keeping their order. */
export function groupBySubject(notifications: InboxNotification[]) {
  const groups: Array<{ key: string; title: string; projectName: string; items: InboxNotification[] }> = []
  const byKey = new Map<string, (typeof groups)[number]>()
  for (const notification of notifications) {
    const key = `${notification.subject.kind}:${notification.subject.id}`
    let group = byKey.get(key)
    if (!group) {
      group = { key, title: notification.subject.title, projectName: notification.projectName, items: [] }
      byKey.set(key, group)
      groups.push(group)
    }
    group.items.push(notification)
  }
  return groups
}

/**
 * Whether a notification asks something of you; the server decides by its
 * kind (C2.4), and a request someone already answered no longer does.
 */
export function needsYou(notification: InboxNotification) {
  if (notification.request && notification.request.status !== 'open') return false
  return notification.attention === 'needs_you'
}

export type InboxSection = {
  key: 'needs' | 'fyi'
  title: string
  groups: ReturnType<typeof groupBySubject>
  items: InboxNotification[]
}

/** The inbox in two parts, each grouped by subject: what needs you first, then the rest. */
export function sectionsByNeed(notifications: InboxNotification[]): InboxSection[] {
  const needs = notifications.filter(needsYou)
  const fyi = notifications.filter((notification) => !needsYou(notification))
  return [
    { key: 'needs', title: 'Needs you', groups: groupBySubject(needs), items: needs },
    { key: 'fyi', title: 'FYI', groups: groupBySubject(fyi), items: fyi },
  ]
}

/** A time on the snooze menu: the clock for today or tomorrow, the date after that. */
function snoozeHint(until: Date, now = new Date()) {
  const days = Math.round((new Date(until).setHours(0, 0, 0, 0) - new Date(now).setHours(0, 0, 0, 0)) / 86_400_000)
  return days <= 1 ? formatTime(until.toISOString()) : formatDateTime(until.toISOString(), now)
}

/** When a snooze ends: a time, or the next time something happens on it (C2.10). */
export type SnoozeTarget = Date | 'activity'

/** The snooze menu's choices, for one notification or a selection. */
export function snoozeMenu(onSnooze: (until: SnoozeTarget) => void): MenuEntry[] {
  return [
    { heading: 'Snooze until' },
    ...snoozeChoices().map((choice) => ({
      // The quick choices already say their time; "Later today" gets it added.
      label: choice.id === 'later' ? `${choice.label} · ${snoozeHint(choice.until)}` : choice.label,
      icon: 'clock' as const,
      // The time is read again when it's picked, so a menu left open stays right.
      onSelect: () => onSnooze(snoozeChoices().find((fresh) => fresh.id === choice.id)?.until ?? choice.until),
    })),
    { label: 'Something new happens', icon: 'activity' as const, onSelect: () => onSnooze('activity') },
  ]
}
