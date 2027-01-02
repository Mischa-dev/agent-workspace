import type { OpOutput } from '../../api/ops'

// What the add-an-agent steps know of a linked computer (AWD-351), read from
// `host_list`: what a computer says of itself arrives as plain JSON.

export type HostRow = OpOutput<'host_list'>['hosts'][number]

/** Something on a linked computer that can be an agent here. */
export type Place = {
  hostId: string
  hostAgentRef: string
  /** The computer's own name for it, such as a profile's. */
  name: string
  /** The program it runs in, as the computer calls it. */
  program: string
  version: string | null
  problem: string | null
}

export type Computer = {
  id: string
  name: string
  inTouch: boolean
  lastSeenAt: string | null
  ownerName: string
  canManage: boolean
  /** Programs and profiles nobody was given yet. */
  free: Place[]
  agents: HostRow['agents']
}

const text = (value: unknown) => (typeof value === 'string' && value.trim() ? value.trim() : null)

function placeOf(host: HostRow, described: Record<string, unknown>): Place | null {
  const hostAgentRef = text(described.hostAgentRef)
  if (!hostAgentRef) return null
  const program = (described.program ?? {}) as Record<string, unknown>
  const name = text(described.name) ?? hostAgentRef
  return {
    hostId: host.id,
    hostAgentRef,
    name,
    program: text(program.title) ?? name,
    version: text(program.version),
    problem: text(described.problem),
  }
}

/** The computers people linked, out of every host; other hosts start runs and are set up in settings. */
export function computersOf(hosts: HostRow[]): Computer[] {
  return hosts
    .filter((host) => (host.capabilities as Record<string, unknown>).linkedComputer === true && host.status !== 'revoked')
    .map((host) => {
      const given = new Set(host.agents.filter((agent) => agent.status !== 'gone').map((agent) => agent.hostAgentRef))
      return {
        id: host.id,
        name: host.name,
        inTouch: host.status === 'active',
        lastSeenAt: host.lastSeenAt ?? null,
        ownerName: host.owner.name,
        canManage: host.canManage,
        free: (host.describedAgents as Record<string, unknown>[])
          .map((described) => placeOf(host, described))
          .filter((place): place is Place => place !== null && !given.has(place.hostAgentRef)),
        agents: host.agents.filter((agent) => agent.status !== 'gone'),
      }
    })
}

export const placeKey = (place: Place) => `${place.hostId}:${place.hostAgentRef}`

const MAX_HANDLE = 32

/** A handle made from a name: lowercase letters, digits and single hyphens. */
export function handleFrom(name: string): string {
  const plain = name
    .normalize('NFKD')
    .replace(/[\u0300-\u036f]/g, '')
    .toLowerCase()
    .replace(/[^a-z0-9_]+/g, '-')
    .replace(/^[-_]+/, '')
    .slice(0, MAX_HANDLE)
    .replace(/-+$/, '')
  return plain.length >= 2 ? plain : plain ? `${plain}-agent` : ''
}

/** `handle`, or the first free one after it: `coder`, `coder-2`, `coder-3`. */
export function freeHandle(handle: string, taken: ReadonlySet<string>): string {
  if (!handle || !taken.has(handle)) return handle
  for (let number = 2; ; number += 1) {
    const end = `-${number}`
    const next = `${handle.slice(0, MAX_HANDLE - end.length)}${end}`
    if (!taken.has(next)) return next
  }
}

export type HelloStage = 'signing_in' | 'calling' | 'starting' | 'answering' | 'done'

/**
 * How far a new agent has come: it signs in, then it answers. A linked
 * computer signs it in and starts it, so there the two are one step. An app
 * that only runs when it's called needs its start call in between, and is
 * done when a call has started it: before that, its answer only says that
 * someone was talking to it there.
 */
export function helloStage(settings: Pick<OpOutput<'agent_settings_get'>, 'reach' | 'runsOn'> | undefined): HelloStage {
  const call = settings?.runsOn?.startCall
  if (call) {
    // One moved here can have a start call from before it has signed in.
    if (settings.runsOn?.kind !== 'app') return 'signing_in'
    if (!call.set) return 'calling'
    return call.proven ? 'done' : 'starting'
  }
  if (settings?.runsOn?.helloAnsweredAt) return 'done'
  if (settings?.runsOn?.kind === 'computer') return 'starting'
  return settings?.reach === 'online' ? 'answering' : 'signing_in'
}

export type HoldUp = {
  /** What is in the way, as far as anyone can tell. */
  words: string
  fix: 'new_message' | 'ask_again' | 'start_call' | null
}

/** How long signing in and answering may take before anything is said about it. */
export const PATIENCE_MS = 60_000
/** How long before what it wrote instead of an answer is shown: programs greet first. */
export const LISTEN_MS = 15_000

/** The last thing an agent wrote since it was asked to say hello, cut to a sentence or two. */
export function wroteInstead(messages: readonly Pick<OpOutput<'conversation_get'>['messages'][number], 'authorId' | 'id' | 'text'>[], accountId: string, askedId: string): string | null {
  const asked = messages.findIndex((message) => message.id === askedId)
  const text = messages
    .slice(asked + 1)
    .filter((message) => message.authorId === accountId)
    .at(-1)
    ?.text.replace(/\s+/g, ' ')
    .trim()
  if (!text) return null
  return text.length > 200 ? `${text.slice(0, 199).trimEnd()}…` : text
}

/**
 * Why a new agent hasn't said hello, once there is something to say: the
 * computer's own words at once, a message that ran out as soon as it has,
 * and the rest only after a minute, because most take seconds.
 */
export function whatHoldsItUp(
  settings: Pick<OpOutput<'agent_settings_get'>, 'displayName' | 'reach' | 'runsOn'>,
  { linkEndsAt, now, waitedMs, wrote = null }: { linkEndsAt: string | null; now: number; waitedMs: number; wrote?: string | null },
): HoldUp | null {
  const stage = helloStage(settings)
  const on = settings.runsOn
  if (stage === 'done') return null
  if (on?.problem) return { words: `${on.name ?? 'The computer'} says: ${on.problem}`, fix: null }
  if (on?.kind === 'computer' && !on.inTouch) {
    return { words: `${on.name} isn’t in touch. Check that it’s on and online; ${settings.displayName} starts as soon as it is.`, fix: null }
  }
  if (stage === 'calling') return null
  if (stage === 'starting' && on?.startCall?.problem) {
    return { words: `Calling it failed: ${on.startCall.problem.replace(/\.$/, '')}. Check that it isn’t paused there, and that the address and secret are right.`, fix: 'start_call' }
  }
  if (stage === 'signing_in' && linkEndsAt && Date.parse(linkEndsAt) <= now) {
    return { words: 'The message ran out before anything used it.', fix: 'new_message' }
  }
  if (wrote && waitedMs >= LISTEN_MS) {
    return { words: `${settings.displayName} hears you, but this is what it wrote back: “${wrote}”`, fix: 'ask_again' }
  }
  if (waitedMs < PATIENCE_MS) return null
  if (stage === 'answering') {
    return {
      words: `${settings.displayName} signed in but hasn’t answered. It may only listen while it’s open; on a linked computer it’s kept awake.`,
      fix: 'ask_again',
    }
  }
  if (stage === 'starting' && on?.startCall) {
    return {
      words: `${settings.displayName} hasn’t answered its call yet. Look at what it did there: it may have stopped at a question. If nothing started, check the address.`,
      fix: 'start_call',
    }
  }
  if (stage === 'starting') {
    return { words: `${settings.displayName} hasn’t answered yet. A program being used for the first time can take a few minutes.`, fix: 'ask_again' }
  }
  return { words: `Nothing has signed in as ${settings.displayName} yet. Paste what’s above where it runs, and let it finish.`, fix: null }
}

/** What an agent connected by hand reads to sign in (docs/agent-runner.md). */
export function tokenSettings(handle: string, token: string, origin: string = window.location.origin): string {
  return [`AGENT_WORKSPACE_MCP_URL=${origin}/api/v1/mcp`, `AGENT_WORKSPACE_TOKEN=${token}`, `AGENT_WORKSPACE_HANDLE=${handle}`].join('\n')
}
