import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act, renderHook, waitFor } from '@testing-library/react'
import type { ReactNode } from 'react'
import { expect, it } from 'vitest'

import { queryKeys } from '../api/queryKeys'
import { WorkspaceContext } from '../app/workspace'
import type { OrganizationSummary } from '../auth/session'
import { layoutKeys, normalizeEffective } from '../experience/layout'
import { useDirectOverview, type DirectOverview } from './api'

it('stops offering cached DMs to shared navigation when Messages switches off', async () => {
  const workspace: OrganizationSummary = { id: 'north', name: 'North', slug: 'north', role: 'member', permissions: [] }
  const client = new QueryClient()
  const setModules = (modulesOff: string[]) =>
    client.setQueryData(layoutKeys.workspace(workspace.id), { effective: normalizeEffective({ modulesOff }) })
  const direct: DirectOverview = {
    projectId: 'direct', organizationId: workspace.id, workspaceSpaceId: 'home', conversations: [], people: [], agents: {},
    capabilities: { startConversation: true, manageAgents: false },
  }
  client.setQueryData(queryKeys.directIn(workspace.id), direct)
  setModules([])
  const wrapper = ({ children }: { children: ReactNode }) => (
    <QueryClientProvider client={client}>
      <WorkspaceContext.Provider value={workspace}>{children}</WorkspaceContext.Provider>
    </QueryClientProvider>
  )
  const { result, unmount } = renderHook(useDirectOverview, { wrapper })
  expect(result.current.data).toEqual(direct)
  act(() => { setModules(['messages']) })
  await waitFor(() => expect(result.current.data).toBeUndefined())
  expect(client.getQueryData(queryKeys.directIn(workspace.id))).toEqual(direct)
  act(() => { setModules([]) })
  await waitFor(() => expect(result.current.data).toEqual(direct))
  unmount()
  client.clear()
})
