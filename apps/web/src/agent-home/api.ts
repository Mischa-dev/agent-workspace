import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'

import { callOp } from '../api/ops'
import type { OpOutput } from '../api/ops'
import { useWorkspaceId } from '../app/workspace'
import { useHomeExperience } from '../experience/layout'
import { agentHomeKeys } from './keys'

export type AgentHome = OpOutput<'agent_home_get'>
export type AgentHomeView = AgentHome['views'][number]
export type PinnedAgent = OpOutput<'agent_home_pin_list'>['agents'][number]

/** Whether agent homes show here: the module is on and the layout shows them. */
export function useAgentHomesShown(): boolean {
  const experience = useHomeExperience()
  return experience.moduleOn('agent_home') && experience.shows('talk.agent_homes')
}

/** The agents you keep pinned in this workspace's Messages. */
export function usePinnedAgents(enabled = true) {
  const workspaceId = useWorkspaceId()
  return useQuery({
    queryKey: agentHomeKeys.pins(workspaceId),
    queryFn: ({ signal }) => callOp('agent_home_pin_list', {}, { workspaceId: workspaceId ?? undefined, signal, retries: 0 }),
    enabled: enabled && Boolean(workspaceId),
    staleTime: 30_000,
  })
}

/**
 * The agents with a home in this workspace, by id; undefined while loading
 * or where homes don't show. An agent met through another workspace has
 * none here.
 */
export function useAgentsWithHomes(): ReadonlySet<string> | undefined {
  const workspaceId = useWorkspaceId()
  const shown = useAgentHomesShown()
  const list = useQuery({
    queryKey: agentHomeKeys.list(workspaceId),
    queryFn: ({ signal }) => callOp('agent_home_list', {}, { workspaceId: workspaceId ?? undefined, signal, retries: 0 }),
    enabled: shown && Boolean(workspaceId),
    staleTime: 60_000,
    select: (data) => new Set(data.agents.map((agent) => agent.id)),
  })
  return shown ? list.data : undefined
}

/** An agent's home as you see it. */
export function useAgentHome(agentId: string) {
  const workspaceId = useWorkspaceId()
  return useQuery({
    queryKey: agentHomeKeys.home(agentId, workspaceId),
    queryFn: ({ signal }) => callOp('agent_home_get', { agent: agentId }, { workspaceId: workspaceId ?? undefined, signal, retries: 0 }),
    enabled: Boolean(agentId && workspaceId),
    staleTime: 15_000,
  })
}

/**
 * Whether this agent has a home here that you can open: its own home read,
 * which needs no member directory. False while loading, for an agent of
 * another workspace, or where homes don't show.
 */
export function useHasAgentHome(agentId: string | null): boolean {
  const workspaceId = useWorkspaceId()
  const shown = useAgentHomesShown()
  const home = useQuery({
    queryKey: agentHomeKeys.home(agentId ?? '', workspaceId),
    queryFn: ({ signal }) => callOp('agent_home_get', { agent: agentId ?? '' }, { workspaceId: workspaceId ?? undefined, signal, retries: 0 }),
    enabled: shown && Boolean(agentId && workspaceId),
    staleTime: 60_000,
    retry: false,
  })
  return shown && home.isSuccess
}

/** Pin or unpin an agent; the pins and the home refresh after. */
export function usePinAgent() {
  const queryClient = useQueryClient()
  const workspaceId = useWorkspaceId()
  return useMutation({
    mutationFn: ({ agentId, pinned }: { agentId: string; pinned: boolean }) =>
      callOp('agent_home_pin_set', { agent: agentId, pinned }, { workspaceId: workspaceId ?? undefined }),
    onSuccess: (pins, { agentId }) => {
      queryClient.setQueryData(agentHomeKeys.pins(workspaceId), pins)
      void queryClient.invalidateQueries({ queryKey: agentHomeKeys.home(agentId, workspaceId) })
    },
  })
}
