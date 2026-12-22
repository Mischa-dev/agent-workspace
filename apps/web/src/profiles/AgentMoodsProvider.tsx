import { useCallback, type ReactNode } from 'react'

import { useDirectOverview, type AgentPresence } from '../direct/api'
import { AgentMoods } from '../ui'
import type { FaceMood } from '../ui/faceModel'

const MOODS: Record<AgentPresence['reach'], FaceMood> = {
  online: 'awake',
  asleep: 'asleep',
  offline: 'off',
  never_connected: 'off',
  off: 'off',
}

/** Tells every agent's mark how the agent is doing now: working, awake, asleep or off. */
export function AgentMoodsProvider({ children }: { children: ReactNode }) {
  const overview = useDirectOverview().data
  const mood = useCallback(
    (accountId: string | undefined) => {
      const agent = accountId ? overview?.agents[accountId] : undefined
      if (!agent || !accountId) return undefined
      return overview?.conversations.some((conversation) => conversation.working.includes(accountId)) ? 'working' : MOODS[agent.reach]
    },
    [overview],
  )
  return <AgentMoods.Provider value={mood}>{children}</AgentMoods.Provider>
}
