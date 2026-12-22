import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { MemoryRouter, useLocation } from 'react-router-dom'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import { WorkspaceContext } from '../app/workspace'
import type { SessionUser } from '../auth/session'
import { useProjects, useSwitchProject } from '../projects/hooks'
import type { Project } from '../projects/types'
import { permissionsOf } from '../test/permissions'
import { resetCommandState } from './commandStore'
import { Sidebar } from './Sidebar'

const session = vi.hoisted(() => ({
  organizations: [] as { id: string; name: string; slug: string; role: string; permissions: string[] }[],
}))

vi.mock('../auth/session', () => ({
  clearAuthenticatedQueryCache: vi.fn(),
  logout: vi.fn(),
  useAuthenticatedSession: () => session,
}))

vi.mock('../projects/hooks', async (original) => ({
  ...(await original<typeof import('../projects/hooks')>()),
  useProject: () => ({ data: undefined }),
  useProjects: vi.fn(),
  useSetRailOrder: () => ({ mutate: vi.fn() }),
  useSwitchProject: vi.fn(),
}))

const channelId = '019fb600-0000-7000-8000-0000000000c1'
const acme = { id: '019fb600-0000-7000-8000-000000000002', name: 'Acme Labs', slug: 'acme', role: 'owner' as const, permissions: permissionsOf('owner') }
const beta = { id: 'org-beta', name: 'Beta', slug: 'beta', role: 'member' as const, permissions: permissionsOf('member') }

const viewed: Project = {
  id: '019fb600-0000-7000-8000-000000000001',
  organizationId: acme.id,
  key: 'VIEW',
  name: 'Viewer Project',
  archivedAt: null,
  role: 'viewer',
  version: 1,
  attentionCount: 0,
  capabilities: { view: true, manage: false, archive: false, navigationWrite: false },
  navigation: {
    location: { kind: 'project_overview' },
    href: '/projects/019fb600-0000-7000-8000-000000000001',
    pinned: false,
    lastOpenedAt: '2026-07-31T06:00:00Z',
    version: 1,
  },
}

const user: SessionUser = {
  id: '019fb600-0000-7000-8000-000000000003',
  actorId: '019fb600-0000-7000-8000-000000000004',
  actorKind: 'human',
  loginName: 'viewer',
  displayName: 'Project Viewer',
  capabilities: { createProject: false },
}

const states = [
  ['response_required', 'Needs your response'],
  ['active', 'Run active'],
  ['failed', 'Run failed'],
  ['completed', 'Run completed'],
  ['unread', 'Unread Messages'],
  ['settled', 'Seen'],
] as const

const channels = {
  projectId: viewed.id,
  channels: [
    {
      id: channelId,
      name: 'General',
      archivedAt: null,
      highestSequence: 4,
      highestSeenSequence: 4,
      unread: false,
      threads: states.map(([attention, label], index) => ({
        id: `019fb600-0000-7000-8000-${String(index + 10).padStart(12, '0')}`,
        parentChannelId: channelId,
        originMessageId: null,
        name: `Thread ${index + 1}`,
        archivedAt: null,
        parentArchivedAt: null,
        highestSequence: 1,
        highestSeenSequence: attention === 'unread' ? 0 : 1,
        attention: { kind: attention, label },
      })),
      hasMoreThreads: false,
    },
  ],
  capabilities: { createChannel: false },
}

const switchProject = vi.fn()

function showing(projects: Project[]) {
  vi.mocked(useProjects).mockReturnValue({ data: { projects }, isError: false, isPending: false } as ReturnType<typeof useProjects>)
}

function LocationProbe() {
  return <output aria-label="Current route">{useLocation().pathname}</output>
}

function draw({ at = '/w/acme/home', onKeepOpen = vi.fn(), onNavigate = vi.fn(), project = null }: { at?: string; onKeepOpen?: () => void; onNavigate?: () => void; project?: Project | null } = {}) {
  return render(
    <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
      <MemoryRouter initialEntries={[at]}>
        <WorkspaceContext.Provider value={acme}>
          <Sidebar
            desk={false}
            mobileOpen={false}
            onKeepOpen={onKeepOpen}
            onNavigate={onNavigate}
            onToggleSlim={vi.fn()}
            project={project}
            slim={false}
            user={user}
          />
        </WorkspaceContext.Provider>
        <LocationProbe />
      </MemoryRouter>
    </QueryClientProvider>,
  )
}

describe('the sidebar', () => {
  beforeEach(() => {
    session.organizations = [acme]
    switchProject.mockReset()
    showing([viewed])
    vi.mocked(useSwitchProject).mockReturnValue({ mutateAsync: switchProject } as unknown as ReturnType<typeof useSwitchProject>)
    vi.stubGlobal(
      'fetch',
      vi.fn((input: RequestInfo | URL) =>
        Promise.resolve(
          new Response(JSON.stringify(String(input).includes('/conversation-sidebar') ? channels : {}), { headers: { 'content-type': 'application/json' } }),
        ),
      ),
    )
  })

  afterEach(() => {
    cleanup()
    vi.unstubAllGlobals()
  })

  it('opens a project for someone who can’t write there, without trying to', async () => {
    const onNavigate = vi.fn()
    draw({ onNavigate })
    fireEvent.click(screen.getByRole('link', { name: 'Viewer Project' }))
    await waitFor(() => expect(screen.getByLabelText('Current route')).toHaveTextContent(`/s/${viewed.id}`))
    expect(switchProject).not.toHaveBeenCalled()
    expect(onNavigate).toHaveBeenCalledOnce()
  })

  it('folds and unfolds a project without leaving the page', async () => {
    draw()
    // A short list starts open, so its channels are one click away.
    expect(await screen.findByRole('link', { name: 'General' })).toBeVisible()
    fireEvent.click(screen.getByRole('button', { name: 'Fold Viewer Project' }))
    expect(screen.queryByRole('link', { name: 'General' })).toBeNull()
    expect(screen.getByLabelText('Current route')).toHaveTextContent('/w/acme/home')
  })

  it('unfolds only the project in the address while its page is still loading', async () => {
    const other = (id: string, name: string, lastOpenedAt: string | null) =>
      ({ ...viewed, id, name, navigation: { ...viewed.navigation, lastOpenedAt } }) as Project
    showing([viewed, other('p-last', 'Opened last', '2026-12-01T10:00:00Z'), other('p-third', 'Third', null)])
    draw({ at: `/w/acme/s/${viewed.id}` })
    expect(await screen.findByRole('button', { name: 'Fold Viewer Project' })).toBeVisible()
    expect(screen.getByRole('button', { name: 'Unfold Opened last' })).toBeVisible()
    cleanup()
    // On a page in no project, the one opened last.
    draw()
    expect(await screen.findByRole('button', { name: 'Fold Opened last' })).toBeVisible()
  })

  it('marks every state a thread can be in, and says it in the row’s name', async () => {
    const { container } = draw({ project: viewed })
    await screen.findByText('Thread 1')
    for (const [attention, label] of states) {
      const row = container.querySelector<HTMLElement>(`[data-attention="${attention}"]`)
      expect(row).not.toBeNull()
      expect(within(row as HTMLElement).getByRole('link')).toHaveAccessibleName(expect.stringContaining(label))
    }
    expect(within(container.querySelector('[data-attention="unread"]') as HTMLElement).getByRole('link')).toHaveClass('is-unread')
    expect(container.querySelector('[data-attention="active"] .aw-dots')).not.toBeNull()
  })

  it('opens the command menu from its search button', () => {
    resetCommandState()
    const onNavigate = vi.fn()
    draw({ onNavigate })
    const search = screen.getByRole('button', { name: 'Search and commands' })
    expect(search).toHaveAttribute('aria-expanded', 'false')
    fireEvent.click(search)
    expect(search).toHaveAttribute('aria-expanded', 'true')
    // The drawer closes so the menu isn't stacked on top of it on phones.
    expect(onNavigate).toHaveBeenCalledOnce()
    act(() => resetCommandState())
  })

  it('shows one workspace’s projects, and what needs you in the others', async () => {
    session.organizations = [acme, beta]
    showing([viewed, { ...viewed, id: 'project-beta', organizationId: beta.id, key: 'BETA', name: 'Beta Project', attentionCount: 3 }])
    draw()
    expect(screen.getByRole('link', { name: 'Viewer Project' })).toBeVisible()
    expect(screen.queryByRole('link', { name: /Beta Project/ })).toBeNull()
    expect(screen.getByRole('link', { name: 'Home' })).toHaveAttribute('href', expect.stringMatching(/^\/w\/.+\/home$/))
    fireEvent.click(screen.getByRole('button', { name: /Acme Labs/ }))
    fireEvent.click(await screen.findByRole('menuitemcheckbox', { name: 'Beta, 3 unread' }))
    await waitFor(() => expect(screen.getByLabelText('Current route')).toHaveTextContent('/w/beta/home'))
  })
})
