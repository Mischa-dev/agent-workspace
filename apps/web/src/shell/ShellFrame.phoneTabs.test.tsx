import type { ReactElement } from 'react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { cleanup, render, screen } from '@testing-library/react'
import { MemoryRouter } from 'react-router-dom'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import { queryKeys } from '../api/queryKeys'
import type { SessionUser } from '../auth/session'
import { ShellFrame } from './ShellFrame'

// The bar itself reads projects and layouts; here only whether the frame draws it matters.
vi.mock('./loadShellLazy', () => {
  const parts = {
    BackCloses: () => null,
    DirectSidebar: () => null,
    HomeSidebar: () => null,
    PausedMark: () => null,
    PhoneTabs: () => <nav aria-label="Main" />,
    PullToRefresh: () => null,
    ResizeEdge: () => null,
    moveInSidebar: () => undefined,
    isRememberedPlace: () => false,
    rememberPlace: () => undefined,
  }
  return { loadShellLazy: () => Promise.resolve(parts) }
})

vi.mock('./ProjectRail', () => ({ ProjectRail: () => <nav id="project-rail" /> }))
vi.mock('./ProjectSidebar', () => ({ ProjectSidebar: () => <aside id="project-sidebar" /> }))

const user: SessionUser = {
  id: 'user-a',
  actorId: 'actor-a',
  actorKind: 'human',
  loginName: 'mischa',
  displayName: 'Mischa Nelson',
  capabilities: { createProject: true },
}

function renderInApp(ui: ReactElement) {
  const client = new QueryClient()
  client.setQueryData(queryKeys.projects, { projects: [] })
  return render(
    <QueryClientProvider client={client}>
      <MemoryRouter initialEntries={['/messages']}>{ui}</MemoryRouter>
    </QueryClientProvider>,
  )
}

// AWD-271: tapping a tab must never land on a screen without the tabs.
describe('the phone tab bar', () => {
  beforeEach(() => {
    vi.stubGlobal('matchMedia', (query: string) => ({
      matches: query.includes('max-width'),
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
    }))
  })

  afterEach(() => {
    cleanup()
    vi.unstubAllGlobals()
  })

  it('stays on a conversation screen a tab opens, such as a channel or the Messages list', async () => {
    renderInApp(
      <ShellFrame direct mainClassName="aw-main--conversation" user={user}>
        <h1>Messages</h1>
      </ShellFrame>,
    )
    expect(await screen.findByRole('navigation', { name: 'Main' })).toBeInTheDocument()
  })

  it('steps aside only on a screen opened from a list, which has its own way back', async () => {
    renderInApp(
      <ShellFrame direct mainClassName="aw-main--conversation" nested user={user}>
        <h1>Cosmo</h1>
      </ShellFrame>,
    )
    await screen.findByRole('heading', { name: 'Cosmo' })
    expect(screen.queryByRole('navigation', { name: 'Main' })).not.toBeInTheDocument()
  })
})
