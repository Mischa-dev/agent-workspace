// Agent homes' query keys, apart from their API so the live connection and
// the Messages sidebar can name them without loading it.

import type { QueryKey } from '@tanstack/react-query'

import { opKey } from '../api/ops'

export const agentHomeKeys = {
  pins: (workspaceId?: string | null) => opKey('agent_home_pin_list', {}, workspaceId ?? undefined),
  list: (workspaceId?: string | null) => opKey('agent_home_list', {}, workspaceId ?? undefined),
  home: (agentId: string, workspaceId?: string | null) => opKey('agent_home_get', { agent: agentId }, workspaceId ?? undefined),
  /** Every cached pin list, in whichever workspace (the key names it). */
  isPins: (query: { queryKey: QueryKey }) => {
    const [root, , name] = query.queryKey as [unknown, unknown, unknown]
    return root === 'op' && name === 'agent_home_pin_list'
  },
  /** Every cached home read of one agent, in whichever workspace. */
  isHomeOf: (agentId: string) => (query: { queryKey: QueryKey }) => {
    const [root, , name, input] = query.queryKey as [unknown, unknown, unknown, { agent?: string } | undefined]
    return root === 'op' && name === 'agent_home_get' && input?.agent === agentId
  },
  activity: (agentId: string, workspaceId?: string | null) => opKey('agent_activity_list', { agent: agentId }, workspaceId ?? undefined),
  /** The poll of Activity's newest page, beside (and refreshed with) the pages themselves. */
  newestActivity: (agentId: string, workspaceId?: string | null) => [...agentHomeKeys.activity(agentId, workspaceId), 'newest'] as const,
}
