import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import type { ReactNode } from 'react'
import { MemoryRouter } from 'react-router-dom'
import { afterEach, describe, expect, it, vi } from 'vitest'

import { opKey } from '../api/ops'
import { WorkspaceContext } from '../app/workspace'
import type { OrganizationSummary } from '../auth/session'
import { CreateProjectPage } from './CreateProjectPage'

const workspaces = vi.hoisted(() => [
  { id: 'org-a', name: 'Alpha', slug: 'alpha', role: 'owner' },
  { id: 'org-b', name: 'Beta', slug: 'beta', role: 'admin' },
])

vi.mock('../auth/session', () => ({
  useAuthenticatedSession: () => ({ organizations: workspaces, user: { capabilities: { createProject: true } } }),
}))
const created = vi.hoisted(() => ({ mutateAsync: vi.fn() }))
vi.mock('./hooks', () => ({
  useCreateProject: () => ({ mutateAsync: created.mutateAsync, isPending: false }),
  useProject: () => ({ data: undefined, isPending: false }),
  useProjects: () => ({
    data: {
      projects: [
        { id: 'site', organizationId: 'org-a', name: 'Client site', kind: 'project', archivedAt: null, capabilities: { manage: true } },
        { id: 'read', organizationId: 'org-a', name: 'Read only', kind: 'project', archivedAt: null, capabilities: { manage: false } },
      ],
    },
  }),
  useSwitchProject: () => ({ mutateAsync: vi.fn() }),
}))
vi.mock('../views/api', () => ({
  listProjectTemplates: vi.fn().mockResolvedValue({ templates: [] }),
  viewKeys: { projectTemplates: (id: string) => ['templates', id] },
}))
const asked = vi.hoisted(() => ({ askToPlan: vi.fn(), planners: [] as { id: string; name: string }[] }))
vi.mock('./planWith', () => ({
  askToPlan: asked.askToPlan,
  usePlanners: (_workspace: string, enabled = true) => ({ loaded: true, planners: enabled ? asked.planners : [], suggestedId: asked.planners[0]?.id ?? '' }),
}))
const layout = vi.hoisted(() => ({ hides: [] as string[] }))
vi.mock('../experience/layout', async (original) => ({
  ...(await original<typeof import('../experience/layout')>()),
  useWorkspaceExperience: () => ({ shows: (part: string) => !layout.hides.includes(part) }),
}))
vi.mock('../experience/PresetPicker', () => ({ default: () => null }))
vi.mock('../shell/shellStore', () => ({ useShellPage: vi.fn() }))

afterEach(cleanup)

function page(workspace: OrganizationSummary, client: QueryClient, at = '/projects/new'): ReactNode {
  return (
    <QueryClientProvider client={client}>
      <MemoryRouter initialEntries={[at]}>
        <WorkspaceContext.Provider value={workspace}>
          <CreateProjectPage />
        </WorkspaceContext.Provider>
      </MemoryRouter>
    </QueryClientProvider>
  )
}

describe('CreateProjectPage', () => {
  it('creates in the workspace in the address, and follows a switch', () => {
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
    const view = render(page(workspaces[1] as OrganizationSummary, client))
    expect(screen.getByLabelText('Workspace')).toHaveValue('org-b')
    view.rerender(page(workspaces[0] as OrganizationSummary, client))
    expect(screen.getByLabelText('Workspace')).toHaveValue('org-a')
  })

  it('makes a project inside the one in the address, with its people unless told otherwise', async () => {
    created.mutateAsync.mockRejectedValue(new Error('stop here'))
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
    render(page(workspaces[0] as OrganizationSummary, client, '/projects/new?inside=site'))
    expect(screen.getByLabelText('Inside')).toHaveValue('site')
    // Only projects you manage can hold a new one.
    expect(screen.queryByRole('option', { name: 'Read only' })).toBeNull()
    expect(screen.getByLabelText('People')).toHaveValue('parent')
    fireEvent.change(screen.getByLabelText('People'), { target: { value: 'own' } })
    fireEvent.change(screen.getByLabelText('Project name'), { target: { value: 'Launch' } })
    fireEvent.click(screen.getByRole('button', { name: 'Create project' }))
    await waitFor(() => expect(created.mutateAsync).toHaveBeenCalled())
    expect(created.mutateAsync.mock.calls[0][0]).toMatchObject({ organizationId: 'org-a', name: 'Launch', parentId: 'site', people: 'own' })
  })
  it('asks the suggested agent to plan it with what it’s about, unless told nobody', async () => {
    asked.planners = [{ id: 'pam', name: 'Project manager' }]
    asked.askToPlan.mockResolvedValue('chat')
    created.mutateAsync.mockReset()
    created.mutateAsync.mockResolvedValue({ id: 'new', navigation: { version: 1 } })
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
    const view = render(page(workspaces[0] as OrganizationSummary, client))
    fireEvent.change(screen.getByLabelText('Project name'), { target: { value: 'Launch' } })
    fireEvent.change(screen.getByLabelText('What it’s about (optional)'), { target: { value: ' A launch in May.\n\nFor two people. ' } })
    expect(screen.getByLabelText('Plan it with')).toHaveValue('pam')
    fireEvent.click(screen.getByRole('button', { name: 'Create project' }))
    await waitFor(() => expect(asked.askToPlan).toHaveBeenCalledTimes(1))
    expect(created.mutateAsync.mock.calls[0][0]).toMatchObject({ name: 'Launch', description: 'A launch in May. For two people.' })
    expect(asked.askToPlan.mock.calls[0][0]).toMatchObject({ workspaceId: 'org-a', projectId: 'new', account: 'pam' })
    view.unmount()

    render(page(workspaces[0] as OrganizationSummary, client))
    fireEvent.change(screen.getByLabelText('Project name'), { target: { value: 'Quiet' } })
    fireEvent.change(screen.getByLabelText('Plan it with'), { target: { value: '' } })
    fireEvent.click(screen.getByRole('button', { name: 'Create project' }))
    await waitFor(() => expect(created.mutateAsync).toHaveBeenCalledTimes(2))
    expect(asked.askToPlan).toHaveBeenCalledTimes(1)
  })
  it('shows who new projects start with, and leaves out who is unticked (AWD-272)', async () => {
    asked.planners = []
    created.mutateAsync.mockReset()
    created.mutateAsync.mockRejectedValue(new Error('stop here'))
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
    client.setQueryData(opKey('usual_member_list', {}, 'org-a'), {
      members: [
        { accountId: 'rook', name: 'Rook', handle: 'rook', kind: 'external_agent', role: 'member' },
        { accountId: 'cy', name: 'Cy', handle: 'cy', kind: 'human', role: 'viewer' },
      ],
    })
    client.setQueryDefaults(['op'], { staleTime: Infinity })
    render(page(workspaces[0] as OrganizationSummary, client, '/projects/new?inside=site'))
    // One inside another has that one's people, so nobody else is offered.
    expect(screen.queryByLabelText('Rook')).toBeNull()
    fireEvent.change(screen.getByLabelText('People'), { target: { value: 'own' } })
    expect(screen.getByLabelText('Rook')).toBeChecked()
    fireEvent.click(screen.getByLabelText('Cy'))
    fireEvent.change(screen.getByLabelText('Project name'), { target: { value: 'Launch' } })
    fireEvent.click(screen.getByRole('button', { name: 'Create project' }))
    await waitFor(() => expect(created.mutateAsync).toHaveBeenCalled())
    expect(created.mutateAsync.mock.calls[0][0]).toMatchObject({ people: 'own', usualMembers: ['rook'] })
  })
  it('asks nobody to plan it where the layout hides that', async () => {
    asked.planners = [{ id: 'pam', name: 'Project manager' }]
    asked.askToPlan.mockReset()
    created.mutateAsync.mockReset()
    created.mutateAsync.mockResolvedValue({ id: 'new', navigation: { version: 1 } })
    layout.hides = ['talk.plan_with']
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
    render(page(workspaces[0] as OrganizationSummary, client))
    expect(screen.queryByLabelText('Plan it with')).toBeNull()
    fireEvent.change(screen.getByLabelText('Project name'), { target: { value: 'Quiet' } })
    fireEvent.click(screen.getByRole('button', { name: 'Create project' }))
    await waitFor(() => expect(created.mutateAsync).toHaveBeenCalledTimes(1))
    expect(asked.askToPlan).not.toHaveBeenCalled()
    layout.hides = []
  })
})
