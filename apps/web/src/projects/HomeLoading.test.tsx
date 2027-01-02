import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act, cleanup, render, screen, waitFor } from '@testing-library/react'
import { MemoryRouter } from 'react-router-dom'
import { afterEach, expect, it, vi } from 'vitest'

import { opKey } from '../api/ops'
import { queryKeys } from '../api/queryKeys'
import { createQueryClient } from '../app/queryClient'
import { AuthenticatedSessionProvider, type AuthenticatedSession } from '../auth/session'
import { layoutKeys, normalizeEffective } from '../experience/layout'
import { normalizePage } from '../inbox/api'
import ChatHome from './ChatHome'
import { HomePage } from './HomePage'
import { homeQueries } from './homeQueries'

const session: AuthenticatedSession = {
  authenticated: true,
  user: {
    id: 'u1', actorId: 'a1', actorKind: 'human', loginName: 'reader', displayName: 'Book Reader',
    capabilities: { createProject: false },
  },
  organizations: [{ id: 'w1', name: 'Library', slug: 'library', role: 'member', permissions: [] }],
}

function show(client: QueryClient, node: React.ReactNode) {
  client.setQueryData(queryKeys.session, session)
  client.setQueryData(layoutKeys.workspace('w1'), { effective: normalizeEffective({}) })
  render(
    <QueryClientProvider client={client}>
      <AuthenticatedSessionProvider session={session}>
        <MemoryRouter initialEntries={['/home']}>{node}</MemoryRouter>
      </AuthenticatedSessionProvider>
    </QueryClientProvider>,
  )
}

afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

it('shows known Home rows through a slow refresh and a transient failure, but hides them on refusal', async () => {
  const client = createQueryClient()
  client.setDefaultOptions({
    queries: { ...client.getDefaultOptions().queries, staleTime: 0, retryDelay: 0 },
  })
  const at = '2026-01-01T12:00:00Z'
  const inbox = normalizePage({
    notifications: [{ id: 'n1', kind: 'mention', projectId: 'p1', title: 'Review the map', attention: 'needs_you', at }],
    unreadCount: 1,
  })
  client.setQueryData(homeQueries.needsYou.queryKey, { pages: [inbox], pageParams: [null] })
  const projects = queryKeys.projectsIn('w1')
  client.setQueryData(projects, {
    projects: [
      { id: 'p1', organizationId: 'w1', name: 'Atlas project', key: 'A', navigation: { lastOpenedAt: null, href: '/projects/p1' } },
      { id: 'other', organizationId: 'w2', name: 'Other workspace', navigation: { lastOpenedAt: at } },
    ],
  })
  client.setQueryData(queryKeys.myWork, {
    assigned: { items: [{ id: 't1', key: 'A-1', title: 'Update the index', projectId: 'p1', statusName: 'Open' }], total: 1 },
    claimed: { items: [], total: 0 },
  })
  client.setQueryData(homeQueries.capacity.queryKey, {
    accounts: [{
      accountId: 'a1', name: 'Lab usage', connected: false, windows: [], organizationId: 'w1',
      harness: 'sample', harnessName: 'Sample', plan: null, polledAt: null, pollFailedAt: null,
      pollFailure: null, resetCredits: null, schedules: [], rules: [],
    }],
  })
  client.setQueryData(homeQueries.working.queryKey, {
    working: [{
      id: 'r1', threadName: 'Scan the library', href: '/runs/r1', createdAt: at, state: 'running',
      projectId: 'p1', projectName: 'Atlas', threadId: 'th1', task: null, harness: null, harnessName: null,
      model: null, startedBy: 'a1', mine: true, approvalsWaiting: 0, startedAt: at,
    }],
    workingTotal: 1, queuedLaunches: 0,
  })
  let finish!: () => void
  const refresh = new Promise<void>((resolve) => { finish = resolve })
  let status = 503
  let refusedTasks = 0
  vi.stubGlobal('fetch', async (url: string) => {
    await refresh
    // A second request for the refused tasks would report an outage.
    if (status === 403 && String(url).endsWith('/my-work') && ++refusedTasks > 1) return Response.json({}, { status: 503 })
    return Response.json({}, { status })
  })
  show(client, <HomePage />)
  const titles = ['Review the map', 'Update the index', 'Lab usage', 'Scan the library', 'Atlas project']
  const rows = titles.map((title) => screen.getByText(title))
  expect(screen.queryByText('Other workspace')).toBeNull()
  expect(client.getQueryCache().find({ queryKey: projects })?.getObserversCount()).toBe(1)
  expect(client.isFetching()).toBeGreaterThan(0)
  finish()
  await waitFor(() => expect(client.isFetching()).toBe(0))
  await screen.findByText(/tasks may be out of date/i)
  for (const row of rows) expect(row).toBeVisible()

  status = 403
  await act(async () => { await client.refetchQueries() })
  await waitFor(() => {
    for (const title of titles) expect(screen.queryByText(title)).toBeNull()
  })
  expect(screen.getByText('Your tasks didn’t load')).toBeVisible()
  expect(refusedTasks).toBe(1)
  expect(client.getQueryData(queryKeys.myWork)).toBeUndefined()

  // A network failure on retry must not bring the refused copy back.
  status = 503
  await act(async () => { await client.refetchQueries() })
  await screen.findAllByText('The server had a problem. Try again in a moment.')
  for (const title of titles) expect(screen.queryByText(title)).toBeNull()
})

it('keeps known chats in place while the channel list loads', () => {
  const client = new QueryClient()
  client.setQueryData(queryKeys.directIn('w1'), {
    conversations: [{ id: 'c1', kind: 'group', name: 'Reading group', members: [], lastActivityAt: '2026-01-01T12:00:00Z' }],
  })
  vi.stubGlobal('fetch', () => new Promise(() => undefined))
  show(client, <ChatHome />)
  expect(client.isFetching({ queryKey: opKey('sidebar_list', {}, 'w1') })).toBe(1)
  expect(screen.getByRole('link', { name: 'Reading group' })).toBeVisible()
  expect(screen.queryByLabelText('Loading your conversations')).toBeNull()
})
