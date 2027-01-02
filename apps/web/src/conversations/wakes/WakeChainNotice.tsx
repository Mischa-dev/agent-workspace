import { useState } from 'react'
import { useQuery } from '@tanstack/react-query'

import { opQuery } from '../../api/ops'
import { useWorkspaceId } from '../../app/workspace'
import type { Experience } from '../../experience/layout'
import { Banner, Button, actorKind } from '../../ui'
import type { ConversationTimelineEntry } from '../types'
import { WakeChain } from './WakeChain'
import { SteerChain } from './SteerChain'
import { circling, namesOf, startedWords } from './words'
import './wakes.css'

/**
 * Above the message box while agents here keep waking each other (AWD-394),
 * and after someone stopped them. Nothing stops by itself: it says so, shows
 * how it came about, and has the button.
 */
export function WakeChainNotice({ conversationId, entries, experience }: { conversationId: string; entries: readonly ConversationTimelineEntry[]; experience: Experience }) {
  const workspaceId = useWorkspaceId() ?? undefined
  const [open, setOpen] = useState<string | null>(null)
  // Only where an agent has written is there anything to ask about.
  const agents = entries.some((entry) => entry.message && actorKind(entry.message.author.kind) === 'agent')
  const shown = experience.shows('talk.wake_chain') && agents
  const chains = useQuery({ ...opQuery('wake_chain_list', { conversationId }, { workspaceId }), enabled: shown })
  const chain = shown ? chains.data?.chains[0] : undefined
  return (
    <>
      {chain ? (
        <Banner
          action={
            <span className="aw-wakes__actions">
              <Button onClick={() => setOpen(chain.chainId)} size="sm" variant="ghost">
                See why
              </Button>
              <SteerChain chain={chain} size="sm" />
            </span>
          }
          className="aw-conv__banner"
          title={chain.stopped ? `${chain.stopped.by.name} stopped ${namesOf(circling(chain)) || 'these agents'}.` : `${namesOf(circling(chain))} keep waking each other.`}
          tone="agent"
        >
          {chain.stopped
            ? 'They don’t wake each other until someone lets them go on. What you write still reaches them.'
            : startedWords(chain)}
        </Banner>
      ) : null}
      {open ? (
        <WakeChain chainId={open} onClose={() => setOpen(null)} />
      ) : null}
    </>
  )
}
