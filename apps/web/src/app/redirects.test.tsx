import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { cleanup, render, screen } from '@testing-library/react'
import { createMemoryRouter, matchRoutes, RouterProvider, useLocation } from 'react-router-dom'
import { afterEach, describe, expect, it } from 'vitest'

import { AuthenticatedSessionProvider, type AuthenticatedSession } from '../auth/session'
import { isWorkspacePath, legacyPathOf, workspaceHref } from './href'
import { appRoutes, routesWithHandles } from './routes'
import { WorkspaceBoundary, WorkspaceProvider, WorkspaceRedirect } from './WorkspaceBoundary'
import { rememberWorkspace } from './workspace'
import { permissionsOf } from '../test/permissions'

// W1.14a, W1.14d: the old addresses that can still arrive (old hrefs stored in
// messages, the share target) open that page under /w/<slug>, with its query
// and hash.
const OLD_WORKSPACE_ROUTES = [
  '/',
  '/messages',
  '/messages/agents',
  // AWD-338: an agent's page, kept old like every address under /messages.
  '/messages/agents/:accountId',
  // AWD-351: adding an agent, beside its page.
  '/messages/agents/new',
  '/messages/new',
  '/messages/:conversationId',
  '/projects',
  '/projects/new',
  '/share',
]

// Messages pages added since keep the old root shape too (every /messages
// address redirects), though nothing links to them that way.
const NEWER_MESSAGES_ROUTES = ['/messages/agent/:agentId', '/messages/agent/:agentId/:entry']

// W1.14d: the server writes every link as a workspace address since K4.19,
// so these old roots no longer redirect.
const DROPPED = ['/home', '/welcome', '/search', '/inbox', '/later', '/threads', '/my-work', '/initiatives', '/runs', '/runs/:runId', '/pages', '/whiteboards', '/whiteboards/:whiteboardId', '/new-task']

const acme = { id: 'org-acme', name: 'Acme', slug: 'acme', role: 'owner' as const, permissions: permissionsOf('owner') }
const beta = { id: 'org-beta', name: 'Beta', slug: 'beta', role: 'member' as const, permissions: permissionsOf('member') }
const session: AuthenticatedSession = {
  authenticated: true,
  user: {
    id: 'user-1',
    actorId: 'actor-1',
    actorKind: 'human',
    loginName: 'mischa',
    displayName: 'Mischa',
    defaultOrganizationId: acme.id,
    capabilities: { createProject: true },
  },
  organizations: [acme, beta],
}

const concrete = (path: string) => path.replace(/:[A-Za-z]+/g, 'x1')

function Landed() {
  const location = useLocation()
  return <output aria-label="Landed">{`${location.pathname}${location.search}${location.hash}`}</output>
}

function open(path: string) {
  const router = createMemoryRouter(
    [
      {
        element: <WorkspaceProvider />,
        children: [
          ...OLD_WORKSPACE_ROUTES.map((old) => ({ path: old, element: <WorkspaceRedirect /> })),
          { path: '/dm/:conversationId', element: <WorkspaceRedirect /> },
          { path: '/w/:ws', element: <WorkspaceBoundary />, children: [{ path: '*', element: <Landed /> }] },
        ],
      },
    ],
    { initialEntries: [path] },
  )
  const queryClient = new QueryClient({ defaultOptions: { queries: { enabled: false } } })
  render(
    <QueryClientProvider client={queryClient}>
      <AuthenticatedSessionProvider session={session}>
        <RouterProvider router={router} />
      </AuthenticatedSessionProvider>
    </QueryClientProvider>,
  )
}

function openSpaces(path: string) {
  const router = createMemoryRouter(
    [
      {
        element: <WorkspaceProvider />,
        children: [
          { path: '/projects/:projectId/*', element: <WorkspaceRedirect /> },
          { path: '/w/:ws', element: <WorkspaceBoundary />, children: [{ path: '*', element: <Landed /> }] },
        ],
      },
    ],
    { initialEntries: [path] },
  )
  const queryClient = new QueryClient({ defaultOptions: { queries: { enabled: false } } })
  render(
    <QueryClientProvider client={queryClient}>
      <AuthenticatedSessionProvider session={session}>
        <RouterProvider router={router} />
      </AuthenticatedSessionProvider>
    </QueryClientProvider>,
  )
}

afterEach(() => {
  cleanup()
  window.localStorage.clear()
})

describe('old addresses', () => {
  it('lists every workspace-level route the table had before W1.14a', () => {
    const redirects = routesWithHandles()
      .filter((route) => route.handle?.layout === 'redirect' && route.path && (route.path === '/' || isWorkspacePath(route.path)))
      // A space's old addresses and old settings links are W1.14b's, below.
      .filter((route) => !route.path?.startsWith('/projects/:projectId') && !route.path?.startsWith('/settings/'))
      .map((route) => route.path)
    expect(redirects.filter((path) => path !== '/dm/:conversationId').sort()).toEqual([...OLD_WORKSPACE_ROUTES, ...NEWER_MESSAGES_ROUTES].sort())
  })

  it.each(OLD_WORKSPACE_ROUTES)('%s opens the same page in the workspace used last, query and hash kept', async (old) => {
    rememberWorkspace('beta')
    const path = concrete(old)
    open(`${path}?view=all#top`)
    const target = workspaceHref('beta', `${path === '/' ? '/home' : path}?view=all#top`)
    expect(await screen.findByLabelText('Landed')).toHaveTextContent(target)
    // It lands on a page of the route table, not another redirect.
    const matches = matchRoutes(appRoutes, target.split('?')[0]) ?? []
    const landed = matches[matches.length - 1]?.route as { handle?: { layout?: string } } | undefined
    expect(landed?.handle?.layout).not.toBe('redirect')
    expect(legacyPathOf(target.split('?')[0])).toBe(path === '/' ? '/home' : path)
  })

  // W1.14b: a space's old addresses open in the space's place under /w/<slug>/s/<id>, in the address's words.
  it.each([
    ['/projects/p1', '/w/beta/s/p1'],
    ['/projects/p1/work-items/t1?tab=runs', '/w/beta/s/p1/tasks/t1?tab=runs'],
    ['/projects/p1/channels/c1#m1', '/w/beta/s/p1/chat/c1#m1'],
    ['/projects/p1/launches', '/w/beta/s/p1/runs'],
    ['/projects/p1/graph', '/w/beta/s/p1/planning/graph'],
    ['/projects/p1/settings?tab=codex', '/w/beta/settings/spaces/p1?tab=codex'],
  ])('%s opens at %s', async (old, now) => {
    rememberWorkspace('beta')
    openSpaces(old)
    expect(await screen.findByLabelText('Landed')).toHaveTextContent(now)
  })

  it('opens the default workspace when this browser has used none', async () => {
    open('/messages')
    expect(await screen.findByLabelText('Landed')).toHaveTextContent('/w/acme/messages')
  })

  it.each(DROPPED)('%s no longer redirects', (old) => {
    const matches = matchRoutes(appRoutes, concrete(old)) ?? []
    const landed = matches[matches.length - 1]?.route as { handle?: { layout?: string } } | undefined
    expect(landed?.handle?.layout).not.toBe('redirect')
  })

  it('no longer redirects old workspace and space settings links', () => {
    for (const old of ['/settings/workspace/members', '/settings/projects/p1/automations']) {
      const matches = matchRoutes(appRoutes, old) ?? []
      const landed = matches[matches.length - 1]?.route as { handle?: { layout?: string } } | undefined
      expect(landed?.handle?.layout).not.toBe('redirect')
    }
  })

  it('opens a DM’s own address in the workspace used last', async () => {
    rememberWorkspace('beta')
    open('/dm/c1')
    expect(await screen.findByLabelText('Landed')).toHaveTextContent('/w/beta/dm/c1')
  })

  it('opens /w/-/… (the home-screen shortcuts) in the workspace used last', async () => {
    rememberWorkspace('beta')
    open('/w/-/inbox?tab=all')
    expect(await screen.findByLabelText('Landed')).toHaveTextContent('/w/beta/inbox?tab=all')
  })

  it('opens a workspace named by its id (the server’s links where it has no slug) at its slug', async () => {
    open('/w/org-beta/s/p1/work-items/t1?tab=history')
    expect(await screen.findByLabelText('Landed')).toHaveTextContent('/w/beta/s/p1/work-items/t1?tab=history')
  })

  it('remembers the workspace in the address for the next address without one', async () => {
    open('/w/beta/later')
    expect(await screen.findByLabelText('Landed')).toHaveTextContent('/w/beta/later')
    expect(window.localStorage.getItem('agent-workspace:workspace')).toBe('beta')
  })

  it('says so for a workspace the person isn’t in, and lists theirs', async () => {
    open('/w/elsewhere/home')
    expect(await screen.findByRole('heading', { name: 'You’re not in this workspace' })).toBeVisible()
    expect(screen.getByRole('link', { name: 'Acme' })).toHaveAttribute('href', '/w/acme/home')
    expect(screen.getByRole('link', { name: 'Beta' })).toHaveAttribute('href', '/w/beta/home')
  })
})
