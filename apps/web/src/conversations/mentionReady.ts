import type { QueryClient } from '@tanstack/react-query'

import { opQuery, type OpOutput } from '../api/ops'
import { actorKind, formatRelative } from '../ui'
import type { ConversationActor } from './types'

/** What an agent is for and whether it can answer the reader now (AWD-363). */
export type ReadyAgent = OpOutput<'agent_ready_list'>['agents'][number]

/** The list opens without this rather than wait longer for it. */
const WAIT_MS = 800

/**
 * The agents among `actors` as the reader could ask them now, by account,
 * in the space where they are writing: what they may do differs by space.
 * Empty when that didn't load in time: it only adds to the @ list.
 */
export async function readyAgents(
  queryClient: QueryClient,
  { workspaceId, spaceId }: { workspaceId?: string; spaceId?: string },
  actors: readonly ConversationActor[],
): Promise<Map<string, ReadyAgent>> {
  const accounts = actors.filter((actor) => actorKind(actor.kind) !== 'person').map((actor) => actor.id).sort().slice(0, 50)
  if (!accounts.length) return new Map()
  let timer = 0
  const late = new Promise<ReadyAgent[]>((resolve) => {
    timer = window.setTimeout(() => resolve([]), WAIT_MS)
  })
  const read = queryClient
    .fetchQuery({ ...opQuery('agent_ready_list', spaceId ? { accounts, spaceId } : { accounts }, { workspaceId }), staleTime: 30_000 })
    .then((answer) => answer.agents)
    .catch((): ReadyAgent[] => [])
  const agents = await Promise.race([read, late])
  window.clearTimeout(timer)
  return new Map(agents.map((agent) => [agent.accountId, agent]))
}

/** The line under an agent's name: what it is for, or why it can't answer. */
export function readyLine(agent: ReadyAgent | undefined): string | null {
  if (!agent) return null
  if (agent.canAnswer) return agent.about ?? null
  const seen = agent.why === 'not_running' && agent.lastSeenAt ? `last seen ${formatRelative(agent.lastSeenAt)}` : null
  return [agent.reason, seen].filter(Boolean).join(', ') || null
}
