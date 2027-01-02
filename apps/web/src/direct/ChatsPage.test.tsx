import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act, fireEvent, render, screen } from '@testing-library/react'
import { MemoryRouter } from 'react-router-dom'
import { expect, it, vi } from 'vitest'

import { queryKeys } from '../api/queryKeys'
import { WorkspaceContext } from '../app/workspace'
import { AuthenticatedSessionProvider, type OrganizationSummary } from '../auth/session'
import { layoutKeys, normalizeEffective } from '../experience/layout'
import * as time from '../ui/time'
import { ChatsPage } from './ChatsPage'

it('filters chats without redrawing unchanged rows, then shows a new message', async () => {
  const workspace: OrganizationSummary = { id: 'north', name: 'North', slug: 'north', role: 'member', permissions: [] }
  const user = { id: 'me', actorId: 'reader', actorKind: 'human', loginName: 'reader', displayName: 'Reader', capabilities: { createProject: false } }
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  client.setQueryData(layoutKeys.workspace(workspace.id), { effective: normalizeEffective({}) })
  const list = (text: string) => client.setQueryData(queryKeys.directIn(workspace.id), {
    capabilities: { startConversation: false },
    conversations: ['Robin', 'Sasha'].map((name) => ({
      id: name, kind: 'dm', working: [], lastActivityAt: '2026-12-09T01:00:00Z',
      members: [{ id: name, handle: name, displayName: name, kind: 'human' }],
      last: { authorId: name, text: name === 'Robin' ? text : 'See you soon' },
    })),
  })
  list('Ready to go')
  const dates = vi.spyOn(time, 'formatFullDate')
  const page = render(
    <QueryClientProvider client={client}>
      <WorkspaceContext.Provider value={workspace}>
        <AuthenticatedSessionProvider session={{ authenticated: true, user, organizations: [workspace] }}>
          <MemoryRouter><ChatsPage /></MemoryRouter>
        </AuthenticatedSessionProvider>
      </WorkspaceContext.Provider>
    </QueryClientProvider>,
  )
  try {
    expect(dates).toHaveBeenCalledTimes(2)
    dates.mockClear()
    fireEvent.change(screen.getByLabelText('Find a chat'), { target: { value: 'Robin' } })
    expect(screen.queryByText('Sasha')).toBeNull()
    expect(screen.getByText('Ready to go')).toBeVisible()
    expect(dates).not.toHaveBeenCalled()
    act(() => { list('Boarding now') })
    expect(await screen.findByText('Boarding now')).toBeVisible()
  } finally {
    page.unmount()
    dates.mockRestore()
    client.clear()
  }
})
