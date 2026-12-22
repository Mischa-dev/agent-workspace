import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { cleanup, fireEvent, render, screen } from '@testing-library/react'
import { MemoryRouter, useLocation } from 'react-router-dom'
import { afterEach, describe, expect, it, vi } from 'vitest'

import { WorkspaceContext } from '../app/workspace'
import type { OrganizationSummary } from '../auth/session'
import { PlanThis } from './PlanThis'

const asked = vi.hoisted(() => ({ askToPlan: vi.fn() }))
vi.mock('./planWith', () => ({
  askToPlan: asked.askToPlan,
  usePlanners: () => ({ loaded: true, planners: [{ id: 'pam', name: 'Project manager' }], suggestedId: 'pam' }),
}))

afterEach(cleanup)

function Place() {
  return <output>{useLocation().pathname}</output>
}

describe('PlanThis', () => {
  it('opens the channel the agent was asked in, which may not be this one', async () => {
    asked.askToPlan.mockResolvedValue('general')
    render(
      <QueryClientProvider client={new QueryClient()}>
        <MemoryRouter initialEntries={['/w/-/s/launch/chat/random']}>
          <WorkspaceContext.Provider value={{ id: 'org-a', name: 'Alpha', slug: 'alpha', role: 'owner' } as OrganizationSummary}>
            <PlanThis projectId="launch" />
            <Place />
          </WorkspaceContext.Provider>
        </MemoryRouter>
      </QueryClientProvider>,
    )
    fireEvent.click(screen.getByRole('button', { name: 'Plan this with Project manager' }))
    expect(await screen.findByText(/\/s\/launch\/chat\/general$/)).toBeInTheDocument()
    expect(asked.askToPlan.mock.calls[0][0]).toMatchObject({ workspaceId: 'org-a', projectId: 'launch', account: 'pam' })
  })
})
