import { useQueryClient } from '@tanstack/react-query'

import { toastError } from '../app/mutations'
import { useWorkspaceId } from '../app/workspace'
import { useOp } from '../api/ops'
import { queryKeys } from '../api/queryKeys'
import { Avatar, Button, Row, RowList, showToast } from '../ui'
import { useJoinableAccounts } from './addPaths'

/**
 * A2.18: "Add one you already have": agents and apps you manage in other
 * workspaces, added here with the workspace's role for new agents. A
 * workspace that asks an admin first says so, and the agent arrives once
 * they approve.
 */
export function JoinAgentList({ projectId }: { projectId: string }) {
  const queryClient = useQueryClient()
  const workspaceId = useWorkspaceId() ?? undefined
  const accounts = useJoinableAccounts()
  const add = useOp('account_workspace_add', {
    workspaceId,
    invalidates: ['account_joinable_list'],
    onSuccess: (result) => {
      void queryClient.invalidateQueries({ queryKey: queryKeys.externalAgents(projectId) })
      showToast(
        result.status === 'asked'
          ? { title: 'Asked an admin', description: 'It joins once an admin here approves.' }
          : { title: 'Added', description: 'It keeps its identity and connections, and starts in this workspace’s own space.' },
      )
    },
  })
  if (accounts.length === 0) return null
  return (
    <RowList label="Your agents in other workspaces">
      {accounts.map((account) => (
        <Row
          key={account.accountId}
          leading={<Avatar kind="agent" name={account.displayName} seed={account.accountId} size={28} />}
          meta={account.handleTaken ? `Someone here is already @${account.handle}.` : `@${account.handle}`}
          title={account.displayName}
          actions={
            <Button
              busy={add.isPending && add.variables?.account === account.accountId}
              disabled={add.isPending || account.handleTaken}
              onClick={() =>
                add.mutate(
                  { account: account.accountId },
                  { onError: (error) => toastError(`${account.displayName} wasn’t added`, error) },
                )
              }
            >
              Add
            </Button>
          }
        />
      ))}
    </RowList>
  )
}
