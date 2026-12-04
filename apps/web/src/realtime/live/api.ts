// What the live connection asks `api` for (docs/contracts/live.md): a ticket
// to open the connection with, what it missed, and the two signals the live
// side can't take because it reads no database (typing, and that the page
// closed). These are the contract's own calls, not operations: a ticket is
// asked for every few minutes by every open page.

import { requestJson } from '../../api/client'
import type { AccessSets } from './protocol'

export type LiveTicket = {
  ticket: string
  /** Durable events after this position come over the connection. */
  position: string
  /** Seconds the ticket works for; ask for the next well before. */
  expiresIn: number
  /** What this page's connection is called when it asks again. */
  connection: string | null
  /** The accounts online now in the caller's workspaces. */
  online: string[]
  /** What the ticket lets the connection hear. */
  hears: AccessSets
}

export type LiveResume = LiveTicket & {
  /** Protocol 2 `event` frames missed, in order. */
  events: unknown[]
  /** More was missed than one answer holds: ask again from `position`. */
  more: boolean
  /** Too far back to replay: refetch, then follow from `position`. */
  resync: boolean
}

export type LiveQuery = { documents: string[]; connection: string | null }

const strings = (value: unknown) => (Array.isArray(value) ? value.filter((each): each is string => typeof each === 'string') : [])

function ticket(answer: unknown): LiveTicket {
  const fields = (answer && typeof answer === 'object' ? answer : {}) as Record<string, unknown>
  const hears = (fields.hears && typeof fields.hears === 'object' ? fields.hears : {}) as Record<string, unknown>
  if (typeof fields.ticket !== 'string' || typeof fields.position !== 'string') throw new Error('The server returned no live ticket.')
  return {
    ticket: fields.ticket,
    position: fields.position,
    expiresIn: typeof fields.expiresIn === 'number' && fields.expiresIn > 0 ? fields.expiresIn : 300,
    connection: typeof fields.connection === 'string' ? fields.connection : null,
    online: strings(fields.online),
    hears: { workspaces: strings(hears.workspaces), spaces: strings(hears.spaces), conversations: strings(hears.conversations) },
  }
}

function search(query: LiveQuery, after?: string) {
  const params = new URLSearchParams()
  if (after !== undefined) params.set('after', after)
  if (query.documents.length) params.set('documents', query.documents.join(','))
  if (query.connection) params.set('connection', query.connection)
  const text = params.toString()
  return text ? `?${text}` : ''
}

/** A ticket for a connection that starts at the log's head now. */
export async function askTicket(query: LiveQuery, signal?: AbortSignal): Promise<LiveTicket> {
  return ticket(await requestJson<unknown>(`/api/v2/live/ticket${search(query)}`, { signal }))
}

/** What was missed after `after`, and a ticket that starts where that ends. */
export async function askResume(after: string, query: LiveQuery, signal?: AbortSignal): Promise<LiveResume> {
  const answer = await requestJson<Record<string, unknown>>(`/api/v2/live/resume${search(query, after)}`, { signal })
  return { ...ticket(answer), events: Array.isArray(answer.events) ? answer.events : [], more: answer.more === true, resync: answer.resync === true }
}

/** The signed-in person is typing in a conversation. */
export function sayTyping(conversationId: string) {
  return requestJson<void>('/api/v2/live/typing', { method: 'POST', json: { conversationId } })
}

/** This page's connection is gone; sent as the page closes, so it outlives it. */
export function sayLeft(connection: string) {
  return requestJson<void>('/api/v2/live/leave', { method: 'POST', json: { connection }, keepalive: true })
}
