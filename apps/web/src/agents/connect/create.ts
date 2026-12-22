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
  /** A project it joins, beside the workspace itself. */
  spaceId?: string
}

/**
 * Make an agent, put it where it runs and say hello to it. `requestId`
 * stays the same when the same agent is tried again, so a dropped
 * connection never makes two.
 */
export async function addAgent(agent: NewAgent, workspaceId: string | undefined, requestId: string): Promise<Added> {
  const made = await callOp(
    'agent_create',
    {
      displayName: agent.name.trim(),
      handle: agent.handle.trim(),
      ...(agent.setup ? { setup: agent.setup } : {}),
      ...(agent.spaceId ? { joins: [agent.spaceId] } : {}),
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
  const after = async (what: string, step: () => Promise<unknown>) => {
    try {
      await step()
    } catch (error) {
      missing ??= isApiError(error) ? `${what} ${error.message}` : what
    }
  }
  const { instructions } = agent
  if (instructions?.trim()) {
    await after('Its instructions weren’t saved.', async () => {
      const settings = await callOp('agent_settings_get', { agent: accountId }, { workspaceId })
      await callOp('agent_settings_set', { agent: accountId, expectedVersion: settings.version, instructions }, { workspaceId })
    })
  }
  let hello: Added['hello'] = null
  await after('We couldn’t say hello to it.', async () => {
    hello = await callOp('agent_hello_ask', { agent: accountId }, { workspaceId, requestId: newRequestId() })
  })
  return { accountId, name: agent.name.trim(), handle: agent.handle.trim(), link, token: made.credential ?? null, missing, hello }
}

/** Whether a refusal is about the handle, so it can be said beside it. */
export function aboutHandle(error: unknown): boolean {
  if (!isApiError(error)) return false
  const details = (error.details ?? {}) as { field?: unknown }
  return details.field === 'handle' || /handle/i.test(error.message)
}
