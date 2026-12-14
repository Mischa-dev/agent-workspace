// Changes someone whose role only suggests made to a record or a task
// (T1.41), shown on the thing itself: each field as it reads now and as
// proposed, for someone who edits it to accept or reject, and for the
// author to withdraw. The request card in the inbox opens here.
import { useLayoutEffect, useRef, useState } from 'react'
import { useQueryClient } from '@tanstack/react-query'

import { isApiError } from '../api/errors'
import type { ProposalListOutput } from '../api/generated/operations'
import { callOp, newRequestId } from '../api/ops'
import { queryKeys } from '../api/queryKeys'
import { Banner, Button, Decision, describeError, describeLoadError, formatFullDate, formatRelative } from '../ui'
import { proposalsKey, useFieldProposals, type FieldProposal, type ProposableKind } from './proposedChanges'
import './proposed.css'

/**
 * The waiting proposals on a record or task. Shows nothing while none wait.
 * `canDecide`: the viewer edits the thing. `onDecided` refreshes the thing
 * once an accepted proposal has changed it.
 */
export function ProposedChanges({
  canDecide,
  enabled = true,
  kind,
  onDecided,
  thingId,
  viewerId,
}: {
  canDecide: boolean
  enabled?: boolean
  kind: ProposableKind
  onDecided: () => void
  thingId: string
  viewerId: string
}) {
  const client = useQueryClient()
  const { proposals, query } = useFieldProposals(kind, thingId, enabled)
  const [busy, setBusy] = useState<string | null>(null)
  const [result, setResult] = useState<{ message: string; tone: 'success' | 'danger' } | null>(null)
  const pending = useRef<{ key: string; id: string } | null>(null)
  const control = useRef<Element | null>(null)
  const notice = useRef<HTMLDivElement>(null)
  useLayoutEffect(() => {
    // The action goes away on success. Continue from its result unless the
    // reader has already moved on to another field.
    if (!result || !control.current) return
    if (document.activeElement === control.current || document.activeElement === document.body) notice.current?.focus()
    control.current = null
  }, [result])
  if (!enabled) return null
  const failure = query.isError ? (
    <Banner onRetry={() => void query.refetch()} title="Suggested changes didn’t load." tone="warning">
      {describeLoadError(query.error)}
    </Banner>
  ) : null
  const feedback = result ? <Banner ref={notice} tabIndex={-1} tone={result.tone}>{result.message}</Banner> : null

  const decide = async (proposal: FieldProposal, decision: 'accept' | 'reject' | 'withdraw') => {
    if (busy) return
    const key = `${proposal.id}:${decision}`
    const queryKey = proposalsKey(kind, thingId)
    if (pending.current?.key !== key) pending.current = { key, id: newRequestId() }
    control.current = document.activeElement?.closest('.aw-proposed__actions button') ?? null
    setBusy(key)
    setResult(null)
    try {
      const settled = await callOp('proposal_decide', { proposalId: proposal.id, decision }, { requestId: pending.current.id })
      pending.current = null
      // Remove just this decision immediately, even if a refetch is slow.
      client.setQueryData<ProposalListOutput>(queryKey, (current) => current && ({
        ...current, proposals: current.proposals.filter((entry) => entry.id !== settled.id),
      }))
      void client.invalidateQueries({ queryKey })
      void client.invalidateQueries({ queryKey: queryKeys.inbox })
      if (settled.status === 'accepted') {
        void client.invalidateQueries({ queryKey: queryKeys.thing(kind, thingId), exact: true })
        onDecided()
      }
      const message = settled.status === 'accepted' ? 'Suggestion accepted.'
        : settled.status === 'withdrawn' ? 'Suggestion withdrawn.'
        : settled.status === 'rejected' ? 'Suggestion rejected.'
        : 'Suggestion updated.'
      setResult({ tone: 'success', message })
    } catch (error) {
      if (isApiError(error) && ['conflict', 'not_found', 'permission_denied'].includes(error.code)) {
        void client.invalidateQueries({ queryKey })
      }
      setResult({ tone: 'danger', message: describeError(error).message })
    } finally {
      setBusy(null)
    }
  }

  const changes = !query.isError && proposals.length ? (
    <Decision
      aria-busy={busy !== null}
      attention={canDecide}
      className="aw-proposed"
      title={proposals.length === 1 ? 'Suggested change' : `${proposals.length} suggested changes`}
    >
      {proposals.map((proposal) => {
        const mine = proposal.authorId === viewerId
        return (
          <article aria-label={`Suggestion from ${proposal.author ?? 'someone'}`} className="aw-proposed__item" key={proposal.id}>
            <p className="aw-proposed__by">
              <strong>{mine ? 'You' : (proposal.author ?? 'Someone')}</strong> ·{' '}
              <time dateTime={proposal.createdAt} title={formatFullDate(proposal.createdAt)}>
                {formatRelative(proposal.createdAt)}
              </time>
            </p>
            <ul className="aw-proposed__fields">
              {proposal.fields.map((field) => (
                <li key={field.field || field.name}>
                  <span className="aw-proposed__name">{field.name}</span>{' '}
                  <span className="visually-hidden">From </span><del>{field.before}</del>{' '}
                  <span aria-hidden="true">→</span>
                  <span className="visually-hidden"> to </span> <ins>{field.after}</ins>
                </li>
              ))}
            </ul>
            {proposal.note ? <p className="aw-proposed__note">{proposal.note}</p> : null}
            {canDecide || mine ? (
              <div className="aw-proposed__actions">
                {canDecide ? (
                  <>
                    <Button busy={busy === `${proposal.id}:accept`} disabled={busy !== null} onClick={() => void decide(proposal, 'accept')} size="sm" variant="primary">
                      Accept
                    </Button>
                    <Button busy={busy === `${proposal.id}:reject`} disabled={busy !== null} onClick={() => void decide(proposal, 'reject')} size="sm">
                      Reject
                    </Button>
                  </>
                ) : null}
                {mine ? (
                  <Button busy={busy === `${proposal.id}:withdraw`} disabled={busy !== null} onClick={() => void decide(proposal, 'withdraw')} size="sm" variant="ghost">
                    Withdraw
                  </Button>
                ) : null}
              </div>
            ) : null}
          </article>
        )
      })}
    </Decision>
  ) : null
  return <>{feedback}{failure}{changes}</>
}
