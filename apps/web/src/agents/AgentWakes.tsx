import { useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { Link } from 'react-router-dom'

import { opQuery } from '../api/ops'
import { useWorkspaceId } from '../app/workspace'
import { WakeChain } from '../conversations/wakes/WakeChain'
import { placeOf, stepHref } from '../conversations/wakes/words'
import { Button, ErrorState, Row, RowList, Section, formatFullDate, formatRelative } from '../ui'

/** What woke an agent lately, where the reader can see it, each with what led to it (AWD-394, `wake_list`). */
export function AgentWakes({ accountId, name }: { accountId: string; name: string }) {
  const workspaceId = useWorkspaceId() ?? undefined
  const [open, setOpen] = useState<string | null>(null)
  const wakes = useQuery(opQuery('wake_list', { agent: accountId, limit: 8 }, { workspaceId }))
  if (wakes.isPending) return null
  return (
    <Section description="Each time something set it going, and who was behind it." id="what-woke-it" title="What woke it">
      {wakes.isError ? (
        <ErrorState error={wakes.error} onRetry={() => void wakes.refetch()} title="What woke it didn’t load" />
      ) : wakes.data.wakes.length ? (
        <RowList label="What woke it">
          {wakes.data.wakes.map((wake) => {
            const href = stepHref(wake)
            const place = placeOf(wake)
            return (
              <Row
                actions={
                  <Button aria-label={`What led to this: ${wake.reason ?? place ?? ''}`} onClick={() => setOpen(wake.chainId)} size="sm" variant="ghost">
                    See why
                  </Button>
                }
                key={wake.eventId}
                meta={
                  <span title={formatFullDate(wake.at)}>
                    {[place, formatRelative(wake.at), wake.acted ? null : wake.waiting ? 'hasn’t answered yet' : 'nothing came of it'].filter(Boolean).join(' · ')}
                  </span>
                }
                title={
                  href ? (
                    <Link className="aw-row__link" to={href}>
                      {wake.reason}
                    </Link>
                  ) : (
                    wake.reason
                  )
                }
              />
            )
          })}
        </RowList>
      ) : (
        <p className="aw-quiet">Nothing you can see has woken {name} yet.</p>
      )}
      {open ? (
        <WakeChain chainId={open} onClose={() => setOpen(null)} />
      ) : null}
    </Section>
  )
}
