// Agent homes' query keys, apart from their API so the live connection and
// the Messages sidebar can name them without loading it.

import { opKey, opPrefix } from '../api/ops'

export const agentHomeKeys = {
  pins: (workspaceId?: string | null) => opKey('agent_home_pin_list', {}, workspaceId ?? undefined),
  pinsAll: () => opPrefix('agent_home_pin_list'),
  home: (agentId: string, workspaceId?: string | null) => opKey('agent_home_get', { agent: agentId }, workspaceId ?? undefined),
  homesAll: () => opPrefix('agent_home_get'),
  activity: (agentId: string, workspaceId?: string | null) => opKey('agent_activity_list', { agent: agentId }, workspaceId ?? undefined),
}
