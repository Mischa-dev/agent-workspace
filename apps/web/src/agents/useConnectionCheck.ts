import { useQuery } from '@tanstack/react-query'

import { opQuery } from '../api/ops'
import { useWorkspaceId } from '../app/workspace'

/** How an agent's connection stands, watched live until it works. */
export function useConnectionCheck(accountId: string) {
  const workspaceId = useWorkspaceId() ?? undefined
  return useQuery({
    ...opQuery('agent_connection_get', { agent: accountId }, { workspaceId }),
    refetchInterval: (query) => (query.state.status === 'error' ? false : query.state.data?.state === 'ok' ? 30_000 : 4_000),
    retry: false,
  })
}
