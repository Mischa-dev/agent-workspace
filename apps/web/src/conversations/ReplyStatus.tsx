import { useState } from 'react'
import { useQuery } from '@tanstack/react-query'

import { useWorkspaceId } from '../app/workspace'
import { opQuery } from '../api/ops'
import { Avatar, Button, Dots, Icon, describeError, formatRelative } from '../ui'
import { describeReplyRequest, quietReplyRequest, REPLY_ICONS, summarizeReplyRequests } from './replyStatusModel'
import type { QuietAgent, ReplyRequest } from './types'
import '../styles/conversation.css'
import './seenBy.css'

const SHOWS_REASON = new Set<ReplyRequest['status']>(['passed', 'released', 'cancelled', 'not_started'])
/** The reason is the agent's own words. */
const SAID_BY_IT = new Set<ReplyRequest['status']>(['passed', 'released'])
const CAN_RETRY = new Set<ReplyRequest['status']>(['expired', 'released', 'cancelled'])
const CAN_STOP = new Set<ReplyRequest['status']>(['pending', 'claimed'])

/**
 * One quiet row under a message for the agents asked about it (AWD-338).
 * One agent gets one line; several fold into one summary that opens to a
 * line each. An optional ask an agent passed on or let lapse says nothing.
 * A working or waiting agent can be stopped; one that stopped, gave up, or
 * timed out can be asked again; "Why?" says why it was asked and what
 * happened to the call.
 */
export function ReplyStatusList({
  conversationId,
  onRetry,
  onStop,
  requests,
}: {
  /** Where the message is, for "Why?". Without it, no "Why?". */
  conversationId?: string
  onRetry: (requestId: string) => unknown
  /** Without it, no Stop button (people who can't post here can't stop agents). */
  onStop?: (requestId: string) => Promise<unknown>
  requests: ReplyRequest[]
}) {
  const [busy, setBusy] = useState<{ requestId: string; action: 'stop' | 'retry' } | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [open, setOpen] = useState(false)
  const visible = requests.filter((request) => request.status !== 'replied' && !quietReplyRequest(request))
  if (!visible.length) return null
  const run = (requestId: string, action: 'stop' | 'retry', request: () => unknown, failure: string) => {
    setBusy({ requestId, action })
    setError(null)
    let started: unknown
    try {
      started = request()
    } catch (reason) {
      started = Promise.reject(reason)
    }
    Promise.resolve(started)
      .catch((reason: unknown) => setError(`${failure} ${describeError(reason).message}`))
      .finally(() => setBusy(null))
  }
  const folded = visible.length > 1 && !open
  const working = visible.some((request) => request.status === 'claimed')
  return (
    <ul aria-label="Replies" className="aw-replies">
      {visible.length > 1 ? (
        <li className={`aw-reply aw-reply--summary${working ? ' aw-reply--claimed' : ''}`}>
          <button aria-expanded={open} className="aw-reply__toggle" onClick={() => setOpen(!open)} type="button">
            {working ? <Dots /> : <Icon className="aw-reply__icon" name="clock" size={14} />}
            <span className="aw-reply__text" role="status">
              {summarizeReplyRequests(visible)}
            </span>
            <Icon className="aw-reply__chevron" name={open ? 'chevron-down' : 'chevron-right'} size={14} />
          </button>
        </li>
      ) : null}
      {folded
        ? null
        : visible.map((request) => (
            <ReplyLine
              busy={busy}
              conversationId={conversationId}
              key={request.id}
              nested={visible.length > 1}
              onRetry={() => run(request.id, 'retry', () => onRetry(request.id), `${request.agent.displayName} wasn’t asked again.`)}
              onStop={onStop ? () => run(request.id, 'stop', () => onStop(request.id), `${request.agent.displayName} wasn’t stopped.`) : undefined}
              request={request}
            />
          ))}
      {error ? (
        <li className="aw-reply aw-reply--error" role="alert">
          <Icon className="aw-reply__icon" name="circle-alert" size={14} />
          <span className="aw-reply__text">{error}</span>
        </li>
      ) : null}
    </ul>
  )
}

/**
 * Under the latest message when nobody answered it: which agents read it.
 * Opens to why each stayed quiet, in its own words, so silence is never a
 * mystery and never a message.
 */
export function SeenBy({ agents }: { agents: QuietAgent[] }) {
  const [open, setOpen] = useState(false)
  if (!agents.length) return null
  const names = agents.map((agent) => agent.name)
  const who = names.length <= 3 ? names.join(', ').replace(/, ([^,]*)$/, ' and $1') : `${names[0]}, ${names[1]} and ${names.length - 2} more`
  return (
    <div className="aw-seenby" data-part="seen-by">
      <button aria-expanded={open} className="aw-seenby__toggle" onClick={() => setOpen(!open)} type="button">
        <span aria-hidden="true" className="aw-seenby__faces">
          {agents.slice(0, 3).map((agent) => (
            <Avatar key={agent.agentId} kind="agent" name={agent.name} seed={agent.agentId} size={16} />
          ))}
        </span>
        Seen by {who}
      </button>
      {open ? (
        <ul className="aw-seenby__why">
          {agents.map((agent) => (
            <li key={agent.agentId}>
              <strong>{agent.name}</strong> {agent.reason ?? 'had nothing to add'}
            </li>
          ))}
        </ul>
      ) : null}
    </div>
  )
}

function ReplyLine({
  busy,
  conversationId,
  nested,
  onRetry,
  onStop,
  request,
}: {
  busy: { requestId: string; action: 'stop' | 'retry' } | null
  conversationId?: string
  nested: boolean
  onRetry: () => void
  onStop?: () => void
  request: ReplyRequest
}) {
  const [why, setWhy] = useState(false)
  // Sent while the agent works: the line says all there is to say, and the
  // answer it is writing has the Stop. One waiting its turn can be taken back.
  const queued = request.status === 'pending' && Boolean(request.queued)
  const passedOn = request.status === 'pending' && !queued && Boolean(request.followsRequestId)
  return (
    <li className={`aw-reply aw-reply--${request.status}${nested ? ' aw-reply--nested' : ''}`}>
      {request.status === 'claimed' ? <Dots /> : <Icon className="aw-reply__icon" name={REPLY_ICONS[request.status] ?? 'check'} size={14} />}
      <span className="aw-reply__text" role={nested ? undefined : 'status'}>
        {describeReplyRequest(request)}
      </span>
      {request.reason && SHOWS_REASON.has(request.status) ? (
        <span className="aw-reply__reason">{SAID_BY_IT.has(request.status) ? `“${request.reason}”` : request.reason}</span>
      ) : null}
      {onStop && CAN_STOP.has(request.status) && !passedOn ? (
        <Button
          aria-label={queued ? `Don’t ask ${request.agent.displayName} this next` : `Stop ${request.agent.displayName}`}
          busy={busy?.requestId === request.id && busy.action === 'stop'}
          disabled={busy !== null}
          icon={queued ? 'x' : 'stop'}
          onClick={onStop}
          size="sm"
          variant="ghost"
        >
          {queued ? 'Cancel' : 'Stop'}
        </Button>
      ) : null}
      {CAN_RETRY.has(request.status) || (request.status === 'pending' && request.unresponsiveAt) ? (
        <Button
          busy={busy?.requestId === request.id && busy.action === 'retry'}
          disabled={busy !== null}
          icon="retry"
          onClick={onRetry}
          size="sm"
          variant="ghost"
        >
          Ask again
        </Button>
      ) : null}
      {/* A run that didn’t start has its whole reason on the line already. */}
      {conversationId && !queued && !passedOn && request.status !== 'not_started' ? (
        <button aria-expanded={why} className="aw-reply__why" onClick={() => setWhy(!why)} type="button">
          Why?
        </button>
      ) : null}
      {why && conversationId ? <ReplyReason agent={request.agent.id} conversationId={conversationId} messageId={request.messageId} /> : null}
    </li>
  )
}

const DELIVERY_WORDS: Record<string, string> = {
  pending: 'waiting to be sent',
  delivered: 'delivered',
  failed: 'failed',
  skipped: 'not sent',
}

/**
 * Why an agent was or wasn't asked about a message, and what happened to
 * each call to it, in words (`reply_reason_get`).
 */
export function ReplyReason({ agent, conversationId, messageId }: { agent: string; conversationId: string; messageId: string }) {
  const workspaceId = useWorkspaceId() ?? undefined
  const reason = useQuery(opQuery('reply_reason_get', { agent, conversationId, messageId }, { workspaceId }))
  if (reason.isPending) return <div className="aw-replyreason aw-quiet">Looking…</div>
  if (reason.isError) return <div className="aw-replyreason aw-quiet">{`That didn’t load. ${describeError(reason.error).message}`}</div>
  const answer = reason.data
  return (
    <div className="aw-replyreason">
      <p>{answer.summary}</p>
      {answer.deliveries.length ? (
        <ul>
          {answer.deliveries.map((delivery, index) => (
            <li key={`${delivery.connectionName}-${index}`}>
              {delivery.connectionName}:{' '}
              {delivery.state ? (DELIVERY_WORDS[delivery.state] ?? delivery.state) : 'nothing sent yet'}
              {delivery.deliveredAt ? ` ${formatRelative(delivery.deliveredAt)}` : ''}
              {delivery.attempts && delivery.attempts > 1 ? ` after ${delivery.attempts} tries` : ''}
              {delivery.lastError ? ` (${delivery.lastError})` : ''}
              {delivery.connectionState !== 'active' ? ' · this connection is off' : ''}
            </li>
          ))}
        </ul>
      ) : null}
      {answer.lastSeenAt ? <p className="aw-quiet">{`${answer.displayName} last showed up ${formatRelative(answer.lastSeenAt)}.`}</p> : null}
    </div>
  )
}
