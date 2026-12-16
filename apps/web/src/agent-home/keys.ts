// Agent homes' query keys, apart from their API so the live connection and
// the Messages sidebar can name them without loading it.

import type { QueryKey } from '@tanstack/react-query'

import { opKey, opPrefix } from '../api/ops'

export const agentHomeKeys = {
  pins: (workspaceId?: string | null) => opKey('agent_home_pin_list', {}, workspaceId ?? undefined),
  pinsAll: () => opPrefix('agent_home_pin_list'),
  home: (agentId: string, workspaceId?: string | null) => opKey('agent_home_get', { agent: agentId }, workspaceId ?? undefined),
  /** Every cached home read of one agent, in whichever workspace. */
  isHomeOf: (agentId: string) => (query: { queryKey: QueryKey }) => {
    const [root, , name, input] = query.queryKey as [unknown, unknown, unknown, { agent?: string } | undefined]
    return root === 'op' && name === 'agent_home_get' && input?.agent === agentId
  },
  activity: (agentId: string, workspaceId?: string | null) => opKey('agent_activity_list', { agent: agentId }, workspaceId ?? undefined),
}
