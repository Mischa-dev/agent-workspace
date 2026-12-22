import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter } from 'react-router-dom'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import { AuthenticatedSessionProvider, type AuthenticatedSession } from '../auth/session'
import { useProjects } from '../projects/hooks'
import type { Project } from '../projects/types'
import { createWorkItem } from '../work-items/api'
import { getOnboarding, updateOnboarding, type Onboarding, type OnboardingStepId } from './api'
import { OnboardingPage } from './OnboardingPage'

vi.mock('../projects/hooks', () => ({ useProjects: vi.fn(), useCreateProject: vi.fn(() => ({ isPending: false })) }))
vi.mock('../work-items/api', () => ({ createWorkItem: vi.fn() }))
vi.mock('./api', async (actual) => ({ ...(await actual<typeof import('./api')>()), getOnboarding: vi.fn(), updateOnboarding: vi.fn() }))
// The agent step lists the project's connected agents below its message; this test is about the message.
vi.mock('../external-agents/ExternalAgentSettings', () => ({ ExternalAgentSettings: () => null }))

const organizationId = '019fb600-0000-7000-8000-000000000004'
const project = {
  id: '019fb600-0000-7000-8000-000000000003',
  organizationId,
  key: 'TRI',
  name: 'Trident',
  archivedAt: null,
  role: 'owner',
  capabilities: { view: true, manage: true, archive: true, navigationWrite: true },
} as unknown as Project

const session = {
  authenticated: true,
  user: { id: 'u', actorId: 'a', actorKind: 'human', loginName: 'mara', displayName: 'Mara', capabilities: { createProject: true } },
  organizations: [{ id: organizationId, name: 'Acme', slug: 'acme', role: 'owner' }],
} as unknown as AuthenticatedSession

const ORDER: OnboardingStepId[] = ['project', 'agent', 'tasks', 'roles']

function onboarding(done: OnboardingStepId[]): Onboarding {
  const steps = ORDER.map((id) => ({ id, done: done.includes(id), skipped: false, optional: id === 'agent' }))
  return {
    organizationId,
    organizationName: 'Acme',
    projectId: project.id,
    projectName: project.name,
    steps,
    nextStep: steps.find((step) => !step.done)?.id ?? null,
    complete: false,
    dismissed: false,
    canManageWorkspace: true,
    runsOnThisServer: false,
  }
}

function renderPage() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  return render(
    <QueryClientProvider client={client}>
      <AuthenticatedSessionProvider session={session}>
        <MemoryRouter>
          <OnboardingPage />
        </MemoryRouter>
      </AuthenticatedSessionProvider>
    </QueryClientProvider>,
  )
}

describe('OnboardingPage', () => {
  beforeEach(() => {
    vi.mocked(useProjects).mockReturnValue({ data: { projects: [project] }, isPending: false, isError: false } as ReturnType<typeof useProjects>)
    vi.mocked(createWorkItem).mockReset()
  })
  // Each test looks for its own page: one left mounted would answer for the next.
  afterEach(cleanup)

  it('opens on the next step and adds a task with its criteria from there', async () => {
    vi.mocked(getOnboarding).mockResolvedValue(onboarding(['project', 'agent']))
    vi.mocked(createWorkItem).mockResolvedValue({ id: 'w1', key: 'TRI-1', title: 'Add a dark theme' } as Awaited<ReturnType<typeof createWorkItem>>)
    renderPage()

    expect(await screen.findByRole('heading', { name: 'Give it something to do' })).toBeInTheDocument()
    expect(screen.getByRole('button', { name: /Give it something to do/ })).toHaveAttribute('aria-current', 'step')
    // The count names the project it's for, which follows the project opened last.
    expect(screen.getByText(new RegExp(`2 of 4 done in ${project.name}`))).toBeInTheDocument()

    fireEvent.change(screen.getByLabelText('Title'), { target: { value: 'Add a dark theme' } })
    fireEvent.change(screen.getByLabelText('Acceptance criteria'), { target: { value: '- Follows the system\n\nRemembers the choice' } })
    fireEvent.click(screen.getByRole('button', { name: 'Add task' }))

    await waitFor(() => expect(createWorkItem).toHaveBeenCalledTimes(1))
    expect(vi.mocked(createWorkItem).mock.calls[0][0]).toMatchObject({
      projectId: project.id,
      title: 'Add a dark theme',
      acceptanceCriteria: ['Follows the system', 'Remembers the choice'],
    })
    expect(await screen.findByRole('link', { name: 'TRI-1 Add a dark theme' })).toBeInTheDocument()
  })

  it('lets a done step be reopened from the stepper', async () => {
    vi.mocked(getOnboarding).mockResolvedValue(onboarding(['project', 'agent']))
    renderPage()
    fireEvent.click(await screen.findByRole('button', { name: /Create a project/ }))
    expect(screen.getByRole('heading', { name: 'Create a project' })).toBeInTheDocument()
    expect(screen.getByText(/^Done\./)).toBeInTheDocument()
  })

  it('adds the three starter tasks once, each with its own request id', async () => {
    vi.mocked(getOnboarding).mockResolvedValue(onboarding(['project', 'agent']))
    vi.mocked(createWorkItem).mockImplementation(
      async (input) => ({ id: input.title, key: 'TRI-1', title: input.title }) as Awaited<ReturnType<typeof createWorkItem>>,
    )
    renderPage()
    fireEvent.click(await screen.findByRole('button', { name: 'Add three starter tasks' }))
    await waitFor(() => expect(createWorkItem).toHaveBeenCalledTimes(3))
    const calls = vi.mocked(createWorkItem).mock.calls.map(([input]) => input)
    expect(new Set(calls.map((input) => input.idempotencyKey)).size).toBe(3)
    for (const input of calls) expect(input.acceptanceCriteria?.length).toBeGreaterThan(0)
    // Once they are on the board, the offer goes.
    await waitFor(() => expect(screen.queryByRole('button', { name: 'Add three starter tasks' })).not.toBeInTheDocument())
  })

  it('ends by handing over to the agent where this server starts no runs', async () => {
    const all = onboarding(ORDER)
    vi.mocked(getOnboarding).mockResolvedValue({ ...all, complete: true })
    renderPage()
    expect(await screen.findByRole('heading', { name: 'Over to your agent' })).toBeInTheDocument()
    expect(await screen.findByText(`Check my Agent Workspace: call briefing_get, then pick up a task in ${project.name}.`)).toBeInTheDocument()
    expect(screen.getByRole('link', { name: `Open ${project.name}` })).toBeInTheDocument()
    // Nothing here offers to start a run.
    expect(screen.queryByText(/Start agents from any task/)).not.toBeInTheDocument()
  })

  it('gives one message to paste to an agent, pointing at this server’s guide', async () => {
    vi.mocked(getOnboarding).mockResolvedValue(onboarding(['project']))
    renderPage()
    expect(await screen.findByRole('heading', { name: 'Connect an agent' })).toBeInTheDocument()
    expect(await screen.findByText(/Connect to my Agent Workspace: fetch .*\/connect\.md and follow part A/)).toBeInTheDocument()
    vi.mocked(updateOnboarding).mockResolvedValue(onboarding(['project']))
    fireEvent.click(screen.getByRole('button', { name: 'Skip for now' }))
    await waitFor(() => expect(updateOnboarding).toHaveBeenCalledWith(organizationId, { skip: 'agent' }))
  })
})
