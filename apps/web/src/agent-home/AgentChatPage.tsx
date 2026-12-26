import { useMutation, useQueryClient } from '@tanstack/react-query'
import { useEffect } from 'react'
import { useParams } from 'react-router-dom'

import { useWorkspaceId } from '../app/workspace'
import { DirectConversationPage } from '../direct/DirectConversationPage'
import { directQueryKey, openDm } from '../direct/api'
import { useAgentHome } from './api'
import { AgentHomeState } from './AgentHomeState'
import { agentHomeKeys } from './keys'

/**
 * An agent's main chat: the DM between you, drawn as any DM is. Side chats
 * open beside it (`?thread=`). Opening the home of an agent you haven't
 * talked to yet starts the DM, as New message would.
 */
export function AgentChatPage() {
  const { agentId = '' } = useParams()
  const workspaceId = useWorkspaceId()
  // One page per agent and workspace, so a chat started for one agent
  // never stands in for the next one's.
  return <AgentChat agentId={agentId} key={`${workspaceId ?? ''}:${agentId}`} workspaceId={workspaceId} />
}

function AgentChat({ agentId, workspaceId }: { agentId: string; workspaceId: string | null | undefined }) {
  const queryClient = useQueryClient()
  const home = useAgentHome(agentId)
  const chatId = home.data?.chatId ?? null
  const start = useMutation({
    mutationFn: () => openDm(agentId, workspaceId),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: agentHomeKeys.home(agentId, workspaceId) })
      void queryClient.invalidateQueries({ queryKey: directQueryKey })
    },
  })
  const needsStart = Boolean(home.data && !chatId)
  const { mutate, isIdle } = start
  useEffect(() => {
    if (needsStart && isIdle) mutate()
  }, [needsStart, isIdle, mutate])

  if (chatId) return <DirectConversationPage conversationId={chatId} />
  if (home.isError) return <AgentHomeState error={home.error} onRetry={() => void home.refetch()} title="This agent’s home didn’t load" />
  if (start.isError) return <AgentHomeState error={start.error} onRetry={() => start.reset()} title="The chat didn’t start" />
  return <AgentHomeState loading title="Opening the chat" />
}
