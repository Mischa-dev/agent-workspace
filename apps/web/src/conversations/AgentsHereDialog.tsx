import { useState } from 'react'
import { useQuery, useQueryClient } from '@tanstack/react-query'

import { callOp } from '../api/ops'
import { toastError } from '../app/mutations'
import { Button, Dialog, EmptyState, ErrorState, Switch } from '../ui'

/**
 * What each agent hears in this channel or thread: everything, or only what
 * names it and the threads it is part of. This counts over the agent's own
 * setting, here only, unless the agent acts only when it is called.
 */
export function AgentsHereDialog({
  conversationId,
  onClose,
  open,
}: {
  conversationId: string
  onClose: () => void
  open: boolean
}) {
  const queryClient = useQueryClient()
  const key = ['conversation-agent-settings', conversationId]
  const listed = useQuery({
    queryKey: key,
    queryFn: () => callOp('conversation_agent_settings_list', { conversation: conversationId }, { retries: 0 }),
    enabled: open,
  })
  const [busy, setBusy] = useState<string | null>(null)

  const set = (accountId: string, displayName: string, hearsEverything: boolean) => {
    setBusy(accountId)
    void callOp('conversation_agent_settings_set', { conversation: conversationId, account: accountId, hearsEverything })
      .then(() => queryClient.invalidateQueries({ queryKey: key }))
      .catch((reason: unknown) => toastError(`${displayName} wasn’t changed`, reason))
      .finally(() => setBusy(null))
  }

  const accounts = listed.data?.accounts ?? []
  return (
    <Dialog footer={<Button onClick={onClose}>Done</Button>} onClose={onClose} open={open} title="What agents hear here">
      {listed.isError ? <ErrorState error={listed.error} onRetry={() => void listed.refetch()} title="This didn’t load" /> : null}
      {listed.isSuccess && accounts.length === 0 ? (
        <EmptyState title="No agents here">Add an agent to this space to have it take part.</EmptyState>
      ) : null}
      {accounts.map((account) => (
        <Switch
          checked={account.hearsEverything}
          description={account.hearsEverything ? 'Hears everything here and decides for itself whether to speak.' : 'Hears only what names it, and threads it is part of.'}
          disabled={busy !== null}
          key={account.accountId}
          label={account.displayName}
          onChange={(hears) => set(account.accountId, account.displayName, hears)}
        />
      ))}
    </Dialog>
  )
}
