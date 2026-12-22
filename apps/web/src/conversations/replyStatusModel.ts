import { formatRelative, type IconName } from '../ui'
import type { ReplyRequest } from './types'

/** An agent seen this recently is online; its wait needs no time stamp. */
const RECENTLY_SEEN_MS = 5 * 60 * 1000

export const REPLY_ICONS: Partial<Record<ReplyRequest['status'], IconName>> = {
  pending: 'clock',
  passed: 'circle-minus',
  released: 'undo',
  expired: 'clock',
  cancelled: 'stop',
}

/** What a status line says about one agent and one request. */
export function describeReplyRequest(request: ReplyRequest, now = Date.now()) {
  const name = request.agent.displayName
  switch (request.status) {
    case 'claimed': {
      if (!request.progress) return `${name} is writing a reply…`
      const updated = request.progressAt ? formatRelative(request.progressAt) : ''
      return `${name} is working · ${request.progress}${updated ? ` · updated ${updated}` : ''}`
    }
    case 'pending': {
      if (request.queued) return `${name} will do this next`
      if (request.followsRequestId) return `Passed on to ${name} while it works`
      if (request.unresponsiveAt) return `${name} hasn’t picked this up`
      if (!request.agentLastSeenAt) return `Waiting for ${name} to connect`
      const seen = Date.parse(request.agentLastSeenAt)
      if (Number.isNaN(seen) || now - seen < RECENTLY_SEEN_MS) return `Waiting for ${name} to reply`
      return `Waiting for ${name} · last seen ${formatRelative(request.agentLastSeenAt)}`
    }
    case 'passed':
      return `${name} passed`
    case 'released':
      return `${name} handed this back`
    case 'expired':
      return `${name} didn’t answer in time`
    case 'cancelled':
      return `${name} was stopped`
    default:
      return `${name} replied`
  }
}

const SETTLED = new Set<ReplyRequest['status']>(['passed', 'released', 'expired', 'cancelled'])

/**
 * What still says something about each agent. One that ended without an
 * answer is news only until the agent is asked again (request ids are in
 * the order they were made), so an agent has one status, not one under
 * every message it was ever asked about.
 */
export function currentReplyRequests(requests: ReplyRequest[]) {
  const newest = new Map<string, string>()
  for (const request of requests) {
    if ((newest.get(request.agent.id) ?? '') < request.id) newest.set(request.agent.id, request.id)
  }
  return requests.filter((request) => !SETTLED.has(request.status) || newest.get(request.agent.id) === request.id)
}

/** An answer being written in `conversationId`: a tag in a channel is answered in its thread. */
export function answeringHere(request: ReplyRequest, conversationId: string) {
  return request.status === 'claimed' && (request.threadId ?? conversationId) === conversationId
}

/** Current requests keyed by the message they're about. */
export function groupReplyRequests(requests: ReplyRequest[]) {
  const byMessage = new Map<string, ReplyRequest[]>()
  for (const request of currentReplyRequests(requests)) {
    byMessage.set(request.messageId, [...(byMessage.get(request.messageId) ?? []), request])
  }
  return byMessage
}

/**
 * An ask that needs nobody's attention: an optional one the agent passed
 * on or let lapse. These say nothing under a message.
 */
export function quietReplyRequest(request: ReplyRequest) {
  return !request.required && (request.status === 'passed' || request.status === 'expired')
}

/** One line for several agents: who is working, then how many wait or stopped. */
export function summarizeReplyRequests(requests: ReplyRequest[]) {
  const names = (list: ReplyRequest[]) => {
    const shown = list.map((request) => request.agent.displayName)
    return shown.length <= 2 ? shown.join(' and ') : `${shown[0]}, ${shown[1]} and ${shown.length - 2} more`
  }
  const working = requests.filter((request) => request.status === 'claimed')
  const waiting = requests.filter((request) => request.status === 'pending')
  const stopped = requests.filter((request) => request.status !== 'claimed' && request.status !== 'pending')
  const parts: string[] = []
  if (working.length) parts.push(`${names(working)} ${working.length === 1 ? 'is' : 'are'} working`)
  if (waiting.length) parts.push(working.length ? `${waiting.length} waiting` : `Waiting for ${names(waiting)}`)
  if (stopped.length) parts.push(`${stopped.length} didn’t answer`)
  return parts.join(' · ')
}
