import { formatRelative, type IconName } from '../ui'
import type { ConversationMessage, HeardAgent, ReplyRequest } from './types'

/** An agent seen this recently is online; its wait needs no time stamp. */
const RECENTLY_SEEN_MS = 5 * 60 * 1000

export const REPLY_ICONS: Partial<Record<ReplyRequest['status'], IconName>> = {
  pending: 'clock',
  passed: 'circle-minus',
  released: 'undo',
  expired: 'clock',
  cancelled: 'stop',
  not_started: 'circle-alert',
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
      const seen = request.agentLastSeenAt ? Date.parse(request.agentLastSeenAt) : NaN
      const lastSeen = Number.isNaN(seen) ? '' : `last seen ${formatRelative(request.agentLastSeenAt!)}`
      if (request.agentReach === 'off') return `${name} is turned off`
      if (request.agentReach === 'never_connected') return `${name} has never connected`
      if (request.agentReach === 'offline') return `${name} isn’t running${lastSeen ? ` · ${lastSeen}` : ''}`
      if (request.unresponsiveAt) return request.agentReach === 'asleep' ? `${name} was called but didn’t pick this up` : `${name} hasn’t picked this up`
      if (request.agentReach === 'asleep') return `Waiting for ${name} to start`
      if (!lastSeen || request.agentReach === 'online' || now - seen < RECENTLY_SEEN_MS) return `Waiting for ${name} to reply`
      return `Waiting for ${name} · ${lastSeen}`
    }
    case 'passed':
      return `${name} passed`
    case 'released':
      return `${name} handed this back`
    case 'expired':
      return `${name} didn’t answer in time`
    case 'cancelled':
      return `${name} was stopped`
    case 'not_started':
      return `${name} didn’t start`
    default:
      return `${name} replied`
  }
}

const SETTLED = new Set<ReplyRequest['status']>(['passed', 'released', 'expired', 'cancelled', 'not_started'])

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

/** Whether everyone heard what this request is about: it names nobody. */
const namesNobody = (request: ReplyRequest) => request.because === 'joins_in'
const belongsHere = (request: ReplyRequest, conversationId: string) => (request.answersIn ?? request.threadId ?? conversationId) === conversationId

/**
 * An answer being written in `conversationId`. One to a channel message shows
 * in the channel until its thread is in use. What names nobody keeps to the
 * line under the message until there are words to show: several agents look at
 * it at once, and most of them go again.
 */
export function answeringHere(request: ReplyRequest, conversationId: string) {
  if (request.status !== 'claimed' || !belongsHere(request, conversationId)) return false
  return !namesNobody(request) || request.threadId === conversationId || Boolean(request.draft)
}

/** An interim message has no request id. Look at the author's claims here,
 * newest first. A retry mustn't turn a previous attempt's notes live again. */
export function interimWork(
  message: ConversationMessage | null | undefined,
  requests: ReplyRequest[],
  conversationId: string,
  showsAnswers: boolean,
): 'past' | 'updates' | undefined {
  if (!message?.interim || message.removed) return
  const at = Date.parse(message.createdAt)
  for (const request of requests) {
    if (!request.claimedAt || request.agent.id !== message.author.id || !belongsHere(request, conversationId)) continue
    if (request.status === 'claimed') {
      if (Date.parse(request.claimedAt) > at) return 'past'
      return showsAnswers && answeringHere(request, conversationId) ? 'updates' : undefined
    }
    if (Date.parse(request.updatedAt) >= at) return 'past'
  }
}

/** Settle old statuses before omitting answers with their own row.
 * Otherwise claiming the next ask brings the last "Ask again" back. */
export function groupReplyRequests(requests: ReplyRequest[], hasOwnRow: (request: ReplyRequest) => boolean) {
  const byMessage = new Map<string, ReplyRequest[]>()
  for (const request of currentReplyRequests(requests)) {
    if (hasOwnRow(request)) continue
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

/** Asked, but nothing will come of it until someone does something about the agent. */
function stuck(request: ReplyRequest) {
  return request.status === 'pending' && (Boolean(request.unresponsiveAt) || ['off', 'never_connected', 'offline'].includes(request.agentReach ?? ''))
}

/** One line for several agents: who is working, then how many wait, can't answer or stopped. */
export function summarizeReplyRequests(requests: ReplyRequest[]) {
  const names = (list: ReplyRequest[]) => {
    const shown = list.map((request) => request.agent.displayName)
    return shown.length <= 2 ? shown.join(' and ') : `${shown[0]}, ${shown[1]} and ${shown.length - 2} more`
  }
  const working = requests.filter((request) => request.status === 'claimed')
  const waiting = requests.filter((request) => request.status === 'pending' && !stuck(request))
  const silent = requests.filter((request) => stuck(request) || request.status === 'not_started')
  const stopped = requests.filter((request) => !['claimed', 'pending', 'not_started'].includes(request.status))
  const parts: string[] = []
  if (working.length) parts.push(`${names(working)} ${working.length === 1 ? 'is' : 'are'} working`)
  if (waiting.length) parts.push(working.length ? `${waiting.length} waiting` : `Waiting for ${names(waiting)}`)
  if (silent.length) parts.push(`${silent.length} can’t answer now`)
  if (stopped.length) parts.push(`${stopped.length} didn’t answer`)
  return parts.join(' · ')
}

const list = (names: string[]) =>
  names.length <= 3 ? names.join(', ').replace(/, ([^,]*)$/, ' and $1') : `${names[0]}, ${names[1]} and ${names.length - 2} more`

/**
 * One line for everyone who heard a message that names nobody, by what each
 * is doing, so nobody takes another's place in it: "Cosmo is working · Rook
 * is reading · Comet had nothing to add".
 */
export function summarizeHeard(working: string[], heard: HeardAgent[]) {
  const reading = heard.filter((agent) => agent.state === 'reading').map((agent) => agent.name)
  const quiet = heard.filter((agent) => agent.state === 'quiet').map((agent) => agent.name)
  const parts: string[] = []
  if (working.length) parts.push(`${list(working)} ${working.length === 1 ? 'is' : 'are'} working`)
  if (reading.length) parts.push(`${list(reading)} ${reading.length === 1 ? 'is' : 'are'} reading`)
  if (quiet.length) parts.push(parts.length ? `${list(quiet)} had nothing to add` : `Read by ${list(quiet)}, nothing to add`)
  return parts.join(' · ')
}
