import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter } from 'react-router-dom'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import { callOp } from '../api/ops'
import { AuthenticatedSessionProvider, type AuthenticatedSession } from '../auth/session'
import { getConversationTimeline, sendConversationMessage } from '../conversations/api'
import { getDirectOverview, openDm } from '../direct/api'
import { createExternalAgentSetupLink, listExternalAgents, listSetupRecipes } from '../external-agents/api'
import { getOnboarding, updateOnboarding, type FirstAgent, type Onboarding, type OnboardingStepId } from './api'
import { OnboardingPage } from './OnboardingPage'

vi.mock('./api', async (actual) => ({ ...(await actual<typeof import('./api')>()), getOnboarding: vi.fn(), updateOnboarding: vi.fn() }))
vi.mock('../api/ops', async (actual) => {
  const real = await actual<typeof import('../api/ops')>()
  const call = vi.fn()
  return { ...real, callOp: call, opQuery: (name: string, input: unknown) => ({ queryKey: ['op', name, input], queryFn: () => call(name, input) }) }
})
vi.mock('../agents/assistant', () => ({ useAssistant: () => ({ data: { ready: false }, isPending: false }) }))
vi.mock('../external-agents/api', async (actual) => ({
  ...(await actual<typeof import('../external-agents/api')>()),
  createExternalAgentSetupLink: vi.fn(),
  listExternalAgents: vi.fn(),
  listSetupRecipes: vi.fn(),
}))
vi.mock('../direct/api', () => ({ directQueryKey: ['direct'], getDirectOverview: vi.fn(), openDm: vi.fn() }))
vi.mock('../conversations/api', () => ({ getConversationTimeline: vi.fn(), sendConversationMessage: vi.fn() }))
vi.mock('../conversations/MessageContent', () => ({ MessageContent: ({ fallbackPlainText }: { fallbackPlainText: string }) => <p>{fallbackPlainText}</p> }))
vi.mock('../experience/layout', () => ({ useWorkspaceExperience: () => ({ moduleOn: () => true }) }))

const organizationId = '019fb600-0000-7000-8000-000000000004'
const session = {
  authenticated: true,
  user: { id: 'u', actorId: 'you', actorKind: 'human', loginName: 'mara', displayName: 'Mara', capabilities: { createProject: true } },
  organizations: [{ id: organizationId, name: 'Acme', slug: 'acme', role: 'owner' }],
} as unknown as AuthenticatedSession

const researcher = {
  id: 'researcher',
  name: 'Researcher',
  handle: 'researcher',
  title: 'Finds things out',
  summary: 'Ask it a question.',
  plansProjects: false,
  starters: ['What changed this week?'],
  instructions: 'Find things out.',
}

const agent = (over: Partial<FirstAgent> = {}): FirstAgent => ({
  accountId: 'agent-1',
  name: 'Researcher',
  handle: 'researcher',
  teammate: 'researcher',
  connected: false,
  conversationId: null,
  ...over,
})

function onboarding(done: OnboardingStepId[], over: Partial<Onboarding> = {}): Onboarding {
  const steps = (['name', 'agent', 'hello'] as const).map((id) => ({ id, done: done.includes(id), skipped: false, optional: id !== 'name' }))
  const nextStep = steps.find((step) => !step.done)?.id ?? null
  return {
    organizationId,
    organizationName: 'Acme',
    steps,
    nextStep,
    complete: !nextStep,
    dismissed: false,
    agent: null,
    canAddAgents: true,
    canManageWorkspace: true,
    ...over,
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

const entry = (sequence: number, author: string, plainText: string) => ({
  id: `e${sequence}`,
  sequence,
  kind: 'message',
  createdAt: '2026-12-21T10:00:00Z',
  workerEvent: null,
  message: {
    id: `m${sequence}`,
    author: { id: author, displayName: author === 'you' ? 'Mara' : 'Researcher' },
    content: { version: 1, nodes: [] },
    plainText,
    mentionedActors: [],
    referencedWorkItems: [],
    createdAt: '2026-12-21T10:00:00Z',
    removed: null,
  },
})

describe('OnboardingPage', () => {
  afterEach(cleanup)
  beforeEach(() => {
    vi.clearAllMocks()
    vi.mocked(listSetupRecipes).mockResolvedValue([{ id: 'other', title: 'Another app' }])
    vi.mocked(getDirectOverview).mockResolvedValue({ workspaceSpaceId: 'home' } as Awaited<ReturnType<typeof getDirectOverview>>)
    vi.mocked(callOp).mockImplementation(((name: string) => {
      if (name === 'teammate_list') return Promise.resolve({ teammates: [researcher] })
      if (name === 'agent_create') return Promise.resolve({ accountId: 'agent-1' })
      if (name === 'agent_connection_get') {
        return Promise.resolve({ state: 'waiting', checks: [{ id: 'setup', state: 'waiting', says: 'Nobody has used the setup message yet.' }] })
      }
      return Promise.reject(new Error(`Unexpected ${name}`))
    }) as typeof callOp)
  })

  it('adds a ready-made agent and shows its one message with what it waits for', async () => {
    vi.mocked(getOnboarding).mockResolvedValueOnce(onboarding(['name'])).mockResolvedValue(onboarding(['name'], { agent: agent() }))
    vi.mocked(listExternalAgents).mockResolvedValue({
      connections: [{ id: 'c1', actorId: 'agent-1', status: 'active', version: 1, handle: 'researcher' }],
    } as Awaited<ReturnType<typeof listExternalAgents>>)
    vi.mocked(createExternalAgentSetupLink).mockResolvedValue({
      setupLink: { url: 'https://example.test/connect/agent/abc', app: 'other', expiresAt: '2026-12-21T10:30:00Z' },
    } as Awaited<ReturnType<typeof createExternalAgentSetupLink>>)
    renderPage()

    const steps = within(await screen.findByRole('navigation', { name: 'Setup steps' }))
    expect(steps.getAllByRole('button')).toHaveLength(3)
    expect(steps.getByRole('button', { name: /Your first agent/ })).toHaveAttribute('aria-current', 'step')
    fireEvent.click(await screen.findByRole('button', { name: 'Add Researcher' }))

    expect(await screen.findByText(/https:\/\/example\.test\/connect\/agent\/abc/)).toBeInTheDocument()
    expect(await screen.findByText('Nobody has used the setup message yet.')).toBeInTheDocument()
    const made = vi.mocked(callOp).mock.calls.find(([name]) => name === 'agent_create')
    expect(made?.[1]).toMatchObject({ displayName: 'Researcher', handle: 'researcher', teammate: 'researcher' })
  })

  it('keeps to the agent just added when another is connected already', async () => {
    const otto = agent({ accountId: 'agent-0', name: 'Otto', handle: 'otto', teammate: null, connected: true })
    vi.mocked(getOnboarding).mockResolvedValue(onboarding(['name', 'agent'], { agent: otto }))
    vi.mocked(listExternalAgents).mockResolvedValue({
      connections: [{ id: 'c1', actorId: 'agent-1', status: 'active', version: 1, handle: 'researcher' }],
    } as Awaited<ReturnType<typeof listExternalAgents>>)
    vi.mocked(createExternalAgentSetupLink).mockResolvedValue({
      setupLink: { url: 'https://example.test/connect/agent/abc', app: 'other', expiresAt: '2026-12-21T10:30:00Z' },
    } as Awaited<ReturnType<typeof createExternalAgentSetupLink>>)
    renderPage()

    fireEvent.click(await screen.findByRole('button', { name: /Your first agent/ }))
    fireEvent.click(await screen.findByRole('button', { name: 'Add a different one' }))
    fireEvent.click(await screen.findByRole('button', { name: 'Add Researcher' }))

    expect(await screen.findByRole('heading', { name: 'Connect Researcher' })).toBeInTheDocument()
    expect(screen.getByText(/https:\/\/example\.test\/connect\/agent\/abc/)).toBeInTheDocument()
  })

  it('sends the first words and shows the answer in place', async () => {
    const connected = agent({ connected: true })
    vi.mocked(getOnboarding).mockResolvedValue(onboarding(['name', 'agent'], { agent: connected }))
    vi.mocked(openDm).mockResolvedValue('dm-1')
    vi.mocked(sendConversationMessage).mockResolvedValue({} as Awaited<ReturnType<typeof sendConversationMessage>>)
    vi.mocked(getConversationTimeline).mockResolvedValue({
      entries: [entry(2, 'agent-1', 'I read things and tell you.'), entry(1, 'you', 'What changed this week?')],
      replyRequests: [],
    } as unknown as Awaited<ReturnType<typeof getConversationTimeline>>)
    renderPage()

    fireEvent.click(await screen.findByRole('button', { name: 'What changed this week?' }))
    fireEvent.click(screen.getByRole('button', { name: 'Send' }))
    expect(await screen.findByRole('heading', { name: 'Researcher answered' })).toBeInTheDocument()
    expect(screen.getByText('I read things and tell you.')).toBeInTheDocument()
    expect(screen.getByRole('link', { name: 'Open the chat' })).toHaveAttribute('href', expect.stringContaining('dm-1'))
    expect(vi.mocked(sendConversationMessage).mock.calls[0][0]).toMatchObject({
      conversationId: 'dm-1',
      content: { nodes: [{ type: 'text', text: 'What changed this week?' }] },
    })
  })

  it('leaves the agent for later and says what else there is', async () => {
    vi.mocked(getOnboarding).mockResolvedValue(onboarding(['name']))
    const steps = onboarding(['name']).steps.map((step) => ({ ...step, skipped: step.id !== 'name' }))
    vi.mocked(updateOnboarding).mockResolvedValue(onboarding(['name'], { steps, nextStep: null, complete: true }))
    renderPage()
    fireEvent.click(await screen.findByRole('button', { name: 'Later' }))
    await waitFor(() => expect(updateOnboarding).toHaveBeenCalledWith(organizationId, { skip: 'agent' }))
    expect(await screen.findByRole('heading', { name: 'What next' })).toBeInTheDocument()
    expect(screen.getByRole('link', { name: 'Start a project' })).toBeInTheDocument()
    // It can be picked back up from here.
    fireEvent.click(screen.getByRole('button', { name: 'Add your first agent' }))
    expect(await screen.findByRole('heading', { name: 'Your first agent' })).toBeInTheDocument()
  })
})
