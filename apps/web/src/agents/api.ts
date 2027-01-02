import { requestJson } from '../api/client'
import { callOp } from '../api/ops'

export type RunDefaults = { model?: string | null; reasoning?: string | null; speed?: string | null }

export type ProfileTemplate = {
  id: string
  name: string
  handle: string
  avatar: string
  color: string
  description: string
  instructions: string
  runDefaults: RunDefaults
}

export type ProfileHarness = {
  kind: string
  displayName: string
  /** The harness takes instructions as instructions; otherwise they're added to the prompt. */
  takesInstructions: boolean
  takesAllowedTools: boolean
}

export type AgentProfile = {
  id: string
  projectId: string
  actorId: string
  name: string
  handle: string
  template: string | null
  avatar: string | null
  color: string | null
  description: string | null
  harness: string | null
  harnessName: string | null
  runDefaults: RunDefaults
  instructions: string
  allowedTools: string[]
  environmentId: string | null
  environmentName: string | null
  enabled: boolean
  version: number
  createdAt: string
  updatedAt: string
}

export type ProfileList = {
  profiles: AgentProfile[]
  templates: ProfileTemplate[]
  harnesses: ProfileHarness[]
  canManage: boolean
  /** False until the project has a default agent to copy run access from. */
  ready: boolean
  /** The project's own agent, which runs what nobody picked an agent for. */
  builtIn: { actorId: string; name: string; handle: string; enabled: boolean; version: number } | null
}

export type ProfileInput = {
  template?: string
  name?: string
  handle?: string
  avatar?: string
  color?: string
  description?: string
  /** Null goes back to the project's default harness. */
  harness?: string | null
  runDefaults?: RunDefaults
  instructions?: string
  allowedTools?: string[]
  environmentId?: string | null
  enabled?: boolean
  version?: number
}

export type PresenceState = 'idle' | 'working' | 'waiting'

export type AgentPresence = {
  actorId: string
  name: string
  handle: string
  kind: 'worker' | 'agent'
  profileId: string | null
  avatar: string | null
  color: string | null
  description: string | null
  harness: string | null
  state: PresenceState
  active: number
  since: string | null
  conversationId: string | null
  threadName: string | null
  runId: string | null
  taskId: string | null
  taskKey: string | null
  taskTitle: string | null
}

export { agentKeys } from './keys'

/** Presence changes without an event of its own, so it's polled. */
export const PRESENCE_REFRESH_MS = 15_000

const projectPath = (projectId: string, rest: string) => `/api/v1/projects/${encodeURIComponent(projectId)}/${rest}`

export function listProfiles(projectId: string) {
  return requestJson<ProfileList>(projectPath(projectId, 'agent-profiles'))
}

/** Null goes back to the default: the operation clears with an empty string. */
function profileFields(input: ProfileInput) {
  const fields = { ...input }
  delete fields.version
  return {
    ...fields,
    harness: input.harness === null ? '' : input.harness,
    environmentId: input.environmentId === null ? '' : input.environmentId,
  }
}

export async function createProfile(projectId: string, input: ProfileInput) {
  const done = await callOp('agent_profile_set', { ...profileFields(input), projectId })
  return done.profile as unknown as AgentProfile
}

export async function updateProfile(projectId: string, profileId: string, input: ProfileInput & { version: number }) {
  const done = await callOp('agent_profile_set', {
    ...profileFields(input),
    projectId,
    profile: profileId,
    expectedVersion: input.version,
  })
  return done.profile as unknown as AgentProfile
}

/** The project's own agent is only ever on or off. */
export function switchBuiltIn(projectId: string, actorId: string, enabled: boolean) {
  return callOp('agent_profile_set', { projectId, profile: actorId, enabled })
}

/** Deleted outright when it never did anything; hidden when runs or messages still point at it. */
export type ProfileRemoval = { outcome: 'deleted' | 'hidden' }

export async function deleteProfile(projectId: string, profileId: string): Promise<ProfileRemoval> {
  const done = await callOp('agent_profile_set', { projectId, profile: profileId, remove: true })
  return { outcome: done.done === 'deleted' ? 'deleted' : 'hidden' }
}

export function listPresence(projectId: string) {
  return requestJson<{ agents: AgentPresence[] }>(projectPath(projectId, 'agents'))
}
