import type { OpOutput } from '../../api/ops'

// What an agent's settings look like, as its computer says them
// (packages/computer-link: `agents.py` and `programs/hermes.py`).

export type Plugin = { state: 'missing' | 'current' | 'old' | 'elsewhere'; version?: string | null; latest?: string | null; managedBy?: string | null }
export type Gateway = { running?: boolean | null; connected?: boolean | null; problem?: string | null }
export type PermissionChoice = { id: string; title: string; summary: string }

export type Overview = {
  /** sessions: the link runs it; hermes: it runs itself. */
  kind: 'sessions' | 'hermes'
  parts: string[]
  problem?: string | null
  model?: { model: string; provider?: string | null }
  folder?: string
  permission?: string
  permissions?: PermissionChoice[]
  /** Who keeps its configuration, when it can't be changed from here. */
  managedBy?: string | null
  plugin?: Plugin
  gateway?: Gateway
}

export type ModelChoice = { id: string; title: string }
export type ModelPart = {
  model: string
  provider?: string | null
  /** A program's own list. */
  choices?: (string | { id: string; title?: string })[]
  /** The providers it is signed in to, each with its models. */
  providers?: { id: string; name: string; models: string[] }[]
}

export type Kept = { text: string; hash: string; limit?: number }
export type Personality = { text?: string; hash?: string; tooLong?: boolean }
export type Memory = { notes: Kept; people: Kept }
export type Skill = { id: string; about: string; group?: string | null; on: boolean }
export type Skills = { skills: Skill[]; more?: boolean }
export type Job = {
  id: string
  name: string
  prompt: string
  schedule: string
  paused: boolean
  nextRunAt: string | null
  lastRunAt: string | null
  lastFailed: boolean
  lastProblem: string | null
  delivers: string
}
export type Jobs = { jobs: Job[]; more?: boolean }

export type Controls = {
  overview: Overview
  model: ModelPart
  personality: Personality
  memory: Memory
  skills: Skills
  jobs: Jobs
}

export type ModelGroup = { id: string; name: string; models: ModelChoice[] }

/** The models to choose from, by who offers them; the one in use is always there. */
export function modelGroups(part: ModelPart): ModelGroup[] {
  if (part.providers) {
    const groups = part.providers.map((provider) => ({ id: provider.id, name: provider.name, models: provider.models.map((id) => ({ id, title: id })) }))
    const own = groups.find((group) => group.id === part.provider)
    if (part.model && own && !own.models.some((model) => model.id === part.model)) own.models.unshift({ id: part.model, title: part.model })
    if (part.model && !own) groups.unshift({ id: part.provider ?? '', name: part.provider ?? 'In use', models: [{ id: part.model, title: part.model }] })
    return groups.filter((group) => group.models.length)
  }
  const models = (part.choices ?? []).map((choice) => (typeof choice === 'string' ? { id: choice, title: choice } : { id: choice.id, title: choice.title ?? choice.id }))
  if (part.model && !models.some((model) => model.id === part.model)) models.unshift({ id: part.model, title: part.model })
  return models.length ? [{ id: '', name: '', models }] : []
}

/** Skills by their group, in the order they came, with the ungrouped last. */
export function skillGroups(skills: Skill[], query: string): { name: string; skills: Skill[] }[] {
  const wanted = query.trim().toLowerCase()
  const groups = new Map<string, Skill[]>()
  for (const skill of skills) {
    if (wanted && !`${skill.id} ${skill.about} ${skill.group ?? ''}`.toLowerCase().includes(wanted)) continue
    const name = skill.group ?? ''
    groups.set(name, [...(groups.get(name) ?? []), skill])
  }
  return [...groups.entries()].map(([name, held]) => ({ name, skills: held })).sort((left, right) => (left.name === '' ? 1 : right.name === '' ? -1 : left.name.localeCompare(right.name)))
}

/** The one thing its page says about the program being out of order, and what fixes it. */
export function gatewayTrouble(name: string, overview: Overview): { words: string; fix: 'plugin' | 'start' | 'restart' | null } | null {
  const { gateway, plugin } = overview
  const managed = overview.managedBy
  if (plugin?.state === 'missing') {
    return managed
      ? { words: `${name} can’t hear this workspace: its plugin isn’t installed. ${managed} manages it, so add the plugin there.`, fix: null }
      : { words: `${name} can’t hear this workspace: its plugin isn’t installed.`, fix: 'plugin' }
  }
  if (gateway && gateway.running === false) return { words: `${name} isn’t running, so it can’t hear anyone.`, fix: 'start' }
  if (gateway?.problem) return { words: `${name} is running but can’t reach this workspace: ${gateway.problem}`, fix: 'restart' }
  if (gateway && gateway.running && gateway.connected === false) return { words: `${name} is running but isn’t connected to this workspace.`, fix: 'restart' }
  return null
}

export type WhoMayAsk = 'anyone' | 'people' | 'chosen' | 'owner'
export type Asker = NonNullable<OpOutput<'agent_settings_get'>['askers']>[number]

export const WHO_CAN_ASK: { value: WhoMayAsk; label: string; description: string }[] = [
  { value: 'anyone', label: 'People and agents', description: 'Anyone who can see the conversation, including other agents.' },
  { value: 'people', label: 'Only people', description: 'Other agents can’t ask it for anything; people can.' },
  { value: 'owner', label: 'Only who manages it', description: 'Only you and anyone else who manages it.' },
  { value: 'chosen', label: 'People and agents you choose', description: 'Only the ones you pick, and whoever manages it.' },
]

const CHANGE_WORDS: Record<string, string> = {
  'external_agent.created': 'Added',
  'external_agent.credential_rotated': 'Given a new token',
  'external_agent.disabled': 'Turned off',
  'external_agent.removed': 'Removed',
  'external_agent.updated': 'Sign-in changed',
  'external_agent.webhook_updated': 'Wakeup address changed',
  agent_create: 'Added',
  agent_pause: 'Paused',
  agent_place_set: 'Set up where it runs',
  agent_resume: 'Resumed',
  agent_settings_set: 'Settings changed',
  profile_update: 'Name or face changed',
}

/** One line of an agent's history; null for what isn't a change to it, such as a hello. */
export function changeWords({ action, renamed }: Pick<OpOutput<'agent_history_list'>['changes'][number], 'action' | 'renamed'>): string | null {
  if (!renamed) return CHANGE_WORDS[action] ?? null
  const names = renamed.fromName === renamed.toName ? null : `from ${renamed.fromName} to ${renamed.toName}`
  const handles = renamed.fromHandle === renamed.toHandle ? null : `from @${renamed.fromHandle} to @${renamed.toHandle}`
  return names ? `Renamed ${[names, handles].filter(Boolean).join(', and ')}` : `Handle changed ${handles}`
}
