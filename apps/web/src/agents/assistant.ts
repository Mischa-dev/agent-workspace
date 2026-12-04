// The workspace's own assistant (AWD-57): an agent like any other, that
// thinks with the workspace's model and needs no setup beyond it. These are
// the web's ways in: whether there is one, turning it on, and asking it
// something in your DM with it.
import { useQuery } from '@tanstack/react-query'

import { callOp, ranOrThrow, type OpOutput } from '../api/ops'
import { useWorkspaceId } from '../app/workspace'
import { sendConversationMessage } from '../conversations/api'
import { buildMessageContent } from '../conversations/composerModel'
import { openDm } from '../direct/api'

export type AssistantStatus = OpOutput<'assistant_get'>

export const assistantKey = (workspaceId: string | null | undefined) => ['assistant', workspaceId ?? ''] as const

/** The workspace's assistant: ready or not, and its account once it's on. */
export function useAssistant(enabled = true) {
  const workspaceId = useWorkspaceId()
  return useQuery({
    queryKey: assistantKey(workspaceId),
    queryFn: () => callOp('assistant_get', {}, { workspaceId: workspaceId ?? undefined }),
    enabled: enabled && Boolean(workspaceId),
    staleTime: 60_000,
  })
}

/** Whether you can talk to it now, or turn it on and then talk to it. */
export function assistantReachable(status: AssistantStatus | undefined, canAddAgents: boolean): boolean {
  if (!status) return false
  if (status.assistant) return status.ready
  return status.ready && canAddAgents && Boolean(status.hostId)
}

/** The assistant's account once it's on, and the projects it couldn't be added to. */
export type TurnedOn = { accountId: string; missed: string[] }

/**
 * Turns the assistant on, working in `spaceIds` too, and answers its
 * account with any project that refused it. One already on is answered as
 * it is.
 */
export async function turnOnAssistant(
  status: AssistantStatus,
  workspaceId: string | null | undefined,
  spaceIds: readonly string[] = [],
  requestId?: string,
): Promise<TurnedOn> {
  if (status.assistant) return { accountId: status.assistant.accountId, missed: [] }
  if (!status.ready) throw new Error(status.problem ?? 'Set up the workspace model first.')
  if (!status.hostId) throw new Error('This server can’t run the assistant.')
  const started = await callOp('agent_offer_start', { host: status.hostId, offerId: status.offerId }, { workspaceId: workspaceId ?? undefined, requestId })
  const accountId = started.accountId
  if (!accountId) throw new Error('The assistant didn’t start. Try again.')
  // Each project on its own: one that refuses leaves the rest, and is named.
  const added = await Promise.allSettled(
    spaceIds.map((spaceId) =>
      callOp('space_member_add', { spaceId, account: accountId }, { workspaceId: workspaceId ?? undefined }).then((added) => ranOrThrow(added, 'Adding it')),
    ),
  )
  return { accountId, missed: spaceIds.filter((_, at) => added[at]?.status === 'rejected') }
}

/**
 * Opens your DM with the assistant and, given words, sends them there.
 * Answers the DM's id. `requestId` names this question: a retry with the
 * same one is answered with the first send, never sent twice.
 */
export async function askAssistant(
  accountId: string,
  words: string,
  workspaceId: string | null | undefined,
  requestId: string = crypto.randomUUID(),
): Promise<string> {
  const conversationId = await openDm(accountId, workspaceId)
  const content = buildMessageContent(words.trim(), [])
  if (words.trim() && content) {
    await sendConversationMessage({
      conversationId,
      kind: 'dm',
      content,
      idempotencyKey: requestId,
      attachments: [],
    })
  }
  return conversationId
}
