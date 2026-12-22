import { callOp, newRequestId, type OpInput, type OpOutput } from '../../api/ops'
import { isApiError } from '../../api/errors'

/** A new agent, right after it was made. */
export type Added = {
  accountId: string
  name: string
  handle: string
  /** For an app: the one-time link in the message to paste, and until when. */
  link: { url: string; app: string; expiresAt: string } | null
  /** Only when it is connected by hand: its token, shown once. */
  token: string | null
  /** It was made, but something after that wasn't done: what, in words. */
  missing: string | null
  /** The hello it was sent, to read what it writes back; null when none was. */
  hello: OpOutput<'agent_hello_ask'> | null
}

export type NewAgent = {
  name: string
  handle: string
  setup: OpInput<'agent_create'>['setup'] | null
  instructions?: string
  /** A ready-made teammate it starts as, by id, with that one's job. */
  teammate?: string
  /** A project it joins, beside the workspace itself. */
  spaceId?: string
}

/**
 * Make an agent, put it where it runs and say hello to it. `requestId`
 * stays the same when the same agent is tried again, so a dropped
 * connection never makes two. Without `hello` nothing is said to it yet.
 */
export async function addAgent(agent: NewAgent, workspaceId: string | undefined, requestId: string, hello = true): Promise<Added> {
  const made = await callOp(
    'agent_create',
    {
      displayName: agent.name.trim(),
      handle: agent.handle.trim(),
      ...(agent.setup ? { setup: agent.setup } : {}),
      ...(agent.spaceId ? { joins: [agent.spaceId] } : {}),
      ...(agent.teammate ? { teammate: agent.teammate } : {}),
      ...(agent.instructions?.trim() ? { instructions: agent.instructions } : {}),
    },
    { workspaceId, requestId },
  )
  const accountId = made.accountId
  let link = made.link ?? null
  if (agent.setup?.app && !link) {
    // The first answer got lost on the way: its link is shown once, so make another.
    link = (await callOp('agent_place_set', { agent: accountId, setup: agent.setup }, { workspaceId })).link ?? null
  }
  let missing: string | null = null
  let asked: Added['hello'] = null
  if (hello) {
    try {
      asked = await callOp('agent_hello_ask', { agent: accountId }, { workspaceId, requestId: newRequestId() })
    } catch (error) {
      missing = isApiError(error) ? `We couldn’t say hello to it. ${error.message}` : 'We couldn’t say hello to it.'
    }
  }
  return { accountId, name: agent.name.trim(), handle: agent.handle.trim(), link, token: made.credential ?? null, missing, hello: asked }
}

/** Whether a refusal is about the handle, so it can be said beside it. */
export function aboutHandle(error: unknown): boolean {
  if (!isApiError(error)) return false
  const details = (error.details ?? {}) as { field?: unknown }
  return details.field === 'handle' || /handle/i.test(error.message)
}
