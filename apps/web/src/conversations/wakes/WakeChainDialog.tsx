import { useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { Link } from 'react-router-dom'

import { opQuery } from '../../api/ops'
import { useWorkspaceId } from '../../app/workspace'
import { Avatar, Banner, Button, Dialog, ErrorState, Icon, ListSkeleton, actorKind, formatDateTime, formatFullDate } from '../../ui'
import { SteerChain } from './SteerChain'
import { circling, namesOf, pathOf, placeOf, startedWords, stepHref, type WakeStep } from './words'
import './wakes.css'

/**
 * What led to a message, back to whoever started it, or a whole chain of
 * wakes (AWD-394, `wake_chain_get`). When its agents keep waking each other
 * it can be stopped here, and let go on.
 */
export function WakeChainDialog({ authorName, chainId, messageId, onClose }: { authorName?: string; chainId?: string; messageId?: string; onClose: () => void }) {
  const workspaceId = useWorkspaceId() ?? undefined
  const [everything, setEverything] = useState(false)
  const query = useQuery(opQuery('wake_chain_get', messageId ? { messageId } : { chainId }, { workspaceId }))
  const answer = query.data
  const chain = answer?.chain
  const path = answer ? pathOf(answer) : []
  const all = !messageId || everything
  const steps = all ? (answer?.steps ?? []) : path
  const more = (answer?.steps.length ?? 0) - path.length
  const who = authorName ?? 'Whoever wrote it'
  return (
    <Dialog
      footer={
        <>
          {chain && (chain.goingInCircles || chain.stopped) ? <SteerChain chain={chain} /> : null}
          <Button onClick={onClose}>Close</Button>
        </>
      }
      onClose={onClose}
      open
      title={messageId ? 'What led to this' : 'Who woke whom'}
      width={560}
    >
      {query.isPending ? (
        <ListSkeleton avatars label="Loading what led to this" rows={3} />
      ) : query.isError ? (
        <ErrorState error={query.error} onRetry={() => void query.refetch()} title="What led to this didn’t load" />
      ) : (
        <>
          {chain?.stopped ? (
            <Banner title={`${chain.stopped.by.name} stopped this.`} tone="info">
              Nobody in it wakes anyone until someone lets them go on.
            </Banner>
          ) : chain?.goingInCircles ? (
            <Banner title={`${namesOf(circling(chain))} keep waking each other.`} tone="agent">
              {startedWords(chain)}
            </Banner>
          ) : null}
          {!answer?.known ? (
            <p className="aw-quiet">This was written before the workspace kept what led to things.</p>
          ) : messageId && !path.length ? (
            <p className="aw-quiet">Nothing here woke {who}. It wrote this by itself, or the app it runs in didn’t say what for.</p>
          ) : null}
          {answer?.cut && all ? <p className="aw-quiet">The earliest steps aren’t shown.</p> : null}
          {steps.length ? (
            <ol aria-label={messageId && !everything ? 'What led to this message, the first first' : 'Every wake, the first first'} className="aw-wakes">
              {steps.map((step) => (
                <StepRow key={step.eventId} step={step} />
              ))}
              {messageId && !everything ? (
                <li className="aw-wake aw-wake--end">
                  <Icon className="aw-wake__icon" name="message" size={16} />
                  <p className="aw-wake__what">
                    {who} wrote this message.{answer?.guessed ? <span className="aw-quiet"> Worked out from when and where.</span> : null}
                  </p>
                </li>
              ) : null}
            </ol>
          ) : null}
          {messageId && more > 0 ? (
            <p className="aw-wakes__more">
              <Button onClick={() => setEverything(!everything)} size="sm" variant="ghost">
                {everything ? 'Show only what led to this' : `Show what else came of it (${more})`}
              </Button>
            </p>
          ) : null}
        </>
      )}
    </Dialog>
  )
}

/** One wake: who woke, why, where, and the words that did it. */
function StepRow({ step }: { step: WakeStep }) {
  if (step.hidden || !step.account) {
    return (
      <li className="aw-wake">
        <Icon className="aw-wake__icon" name="lock" size={16} />
        <p className="aw-wake__what aw-quiet">A step in a place you can’t see.</p>
      </li>
    )
  }
  const href = stepHref(step)
  const place = placeOf(step)
  return (
    <li className="aw-wake">
      <Avatar kind={actorKind(step.account.kind)} name={step.account.name} seed={step.account.id} size={20} />
      <div className="aw-wake__body">
        <p className="aw-wake__what">
          <strong>{step.account.name}</strong> woke. {step.reason}
        </p>
        {step.excerpt ? <p className="aw-wake__words">{step.excerpt}</p> : null}
        <p className="aw-wake__where">
          {place ? href ? <Link to={href}>{place}</Link> : <span>{place}</span> : null}
          <time dateTime={step.at} title={formatFullDate(step.at)}>
            {formatDateTime(step.at)}
          </time>
          {step.acted ? null : <span>{step.waiting ? 'Hasn’t answered yet' : 'Nothing came of it'}</span>}
          {step.guessed ? <span>Worked out, not said</span> : null}
        </p>
      </div>
    </li>
  )
}
