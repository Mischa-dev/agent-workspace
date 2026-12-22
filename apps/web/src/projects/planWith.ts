// Planning a new project with someone who does that for a living: the
// agents here who can be asked, and asking one (space_plan_ask). It posts an
// ordinary message from you in the project's chat, and they answer there.
import { useQuery } from '@tanstack/react-query'

import { callOp, opQuery } from '../api/ops'

export type Planner = { id: string; name: string }

/**
 * The agents you can plan with, and the one to suggest: the ready-made
 * teammate that plans projects when it's here, else the first that has been
 * in touch.
 */
export function usePlanners(workspaceId: string, enabled = true) {
  const agents = useQuery({ ...opQuery('agent_list', { limit: 100 }, { workspaceId }), enabled: enabled && Boolean(workspaceId) })
  const teammates = useQuery({
    ...opQuery('teammate_list', {}, { workspaceId }),
    enabled: enabled && Boolean(workspaceId),
    staleTime: 60_000,
  })
  // Turned off, it offers nobody, whatever another page has already loaded.
  const active = (enabled ? (agents.data?.agents ?? []) : []).filter((agent) => agent.status === 'active')
  // The list offers the next free handle, so "project-manager-2" means the first is taken: by the one here.
  const base = teammates.data?.teammates.find((teammate) => teammate.plansProjects)?.handle.replace(/-\d+$/, '')
  const suggested = active.find((agent) => base && agent.handle.replace(/-\d+$/, '') === base) ?? active.find((agent) => agent.lastCheckIn) ?? active[0]
  return {
    loaded: agents.isSuccess && !teammates.isPending,
    planners: active.map((agent): Planner => ({ id: agent.actorId, name: agent.name })),
    suggestedId: suggested?.actorId ?? '',
  }
}

/** Asks them to plan the project with you, and answers the channel they'll reply in. */
export async function askToPlan(input: { workspaceId: string; projectId: string; account: string; about?: string; requestId: string }) {
  const { conversationId } = await callOp(
    'space_plan_ask',
    { spaceId: input.projectId, account: input.account, ...(input.about?.trim() ? { about: input.about.trim() } : {}) },
    { workspaceId: input.workspaceId, requestId: input.requestId },
  )
  return conversationId
}
