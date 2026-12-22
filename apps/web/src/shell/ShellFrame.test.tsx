import { useState, type ReactElement } from 'react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { MemoryRouter, useNavigate } from 'react-router-dom'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import { queryKeys } from '../api/queryKeys'
import type { SessionUser } from '../auth/session'
import type { Project } from '../projects/types'
import { ShellFrame } from './ShellFrame'

vi.mock('./Sidebar', () => ({
  Sidebar: ({ mobileOpen, onKeepOpen }: { mobileOpen: boolean; onKeepOpen: () => void }) => (
    <nav data-mobile-open={mobileOpen} id="project-sidebar">
      <a href="/home">First sidebar destination</a>
      <button onClick={onKeepOpen} type="button">
        Last sidebar action
      </button>
    </nav>
  ),
}))
vi.mock('./PlaceTabs', () => ({ PlaceTabs: () => null }))

const user: SessionUser = {
  id: 'user-a',
  actorId: 'actor-a',
  actorKind: 'human',
  loginName: 'mischa',
  displayName: 'Mischa Nelson',
  capabilities: { createProject: true },
}

const project: Project = {
  id: 'project-a',
  organizationId: 'organization-a',
  key: 'AW',
  name: 'Agent Workspace',
  archivedAt: null,
  role: 'owner',
  version: 1,
  attentionCount: 0,
  capabilities: {
    view: true,
    manage: true,
    archive: true,
    navigationWrite: true,
  },
  navigation: {
    location: { kind: 'project_overview' },
    href: '/projects/project-a',
    pinned: true,
    lastOpenedAt: '2026-07-31T08:00:00Z',
    version: 1,
  },
}

/** The frame reads the address, as it does inside the app. */
function renderInApp(ui: ReactElement) {
  const client = new QueryClient()
  client.setQueryData(queryKeys.projects, { projects: [] })
  return render(
    <QueryClientProvider client={client}>
      <MemoryRouter initialEntries={['/projects/project-a']}>{ui}</MemoryRouter>
    </QueryClientProvider>,
  )
}

describe('the shell frame on narrow screens', () => {
  beforeEach(() => {
    vi.stubGlobal('requestAnimationFrame', (callback: FrameRequestCallback) => {
      callback(0)
      return 1
    })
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

  it('opens the sidebar as a drawer, keeps focus inside it, and makes the rest inert', async () => {
    renderInApp(
      <ShellFrame context={<aside className="context-drawer">Context</aside>} project={project} user={user}>
        <button type="button">Main action</button>
      </ShellFrame>,
    )

    await screen.findByText('First sidebar destination')
    const menuButton = screen.getByRole('button', { name: 'Agent Workspace: open navigation' })
    const sidebar = document.querySelector<HTMLElement>('#project-sidebar')
    const main = document.querySelector<HTMLElement>('#main-workspace')
    const context = document.querySelector<HTMLElement>('.context-drawer')
    const skipLink = screen.getByRole('link', { name: 'Skip to main workspace' })

    fireEvent.click(menuButton)
    expect(menuButton).toHaveAttribute('aria-expanded', 'true')
    expect(sidebar).toHaveAttribute('data-mobile-open', 'true')
    expect(sidebar).not.toHaveAttribute('inert')
    expect(main).toHaveAttribute('inert')
    expect(context).toHaveAttribute('inert')
    expect(skipLink).toHaveAttribute('inert')

    const closeButton = screen.getByRole('button', { name: 'Close navigation' })
    const firstSidebar = screen.getByRole('link', { name: 'First sidebar destination' })
    const lastSidebar = screen.getByRole('button', { name: 'Last sidebar action' })
    await waitFor(() => expect(firstSidebar).toHaveFocus())

    fireEvent.keyDown(document, { key: 'Tab' })
    expect(lastSidebar).toHaveFocus()
    fireEvent.keyDown(document, { key: 'Tab' })
    expect(closeButton).toHaveFocus()
    fireEvent.keyDown(document, { key: 'Tab' })
    expect(firstSidebar).toHaveFocus()
    fireEvent.keyDown(document, { key: 'Tab', shiftKey: true })
    expect(closeButton).toHaveFocus()

    fireEvent.keyDown(document, { key: 'Escape' })
    expect(menuButton).toHaveAttribute('aria-expanded', 'false')
    expect(screen.queryByRole('button', { name: 'Close navigation' })).not.toBeInTheDocument()
    expect(menuButton).toHaveFocus()
    expect(main).not.toHaveAttribute('inert')
    expect(skipLink).not.toHaveAttribute('inert')
  })

  it('closes the drawer from the backdrop and restores its trigger focus', () => {
    renderInApp(
      <ShellFrame project={project} user={user}>
        <h1>Workspace</h1>
      </ShellFrame>,
    )

    const menuButton = screen.getByRole('button', { name: 'Agent Workspace: open navigation' })
    fireEvent.click(menuButton)
    fireEvent.click(screen.getByRole('button', { name: 'Close navigation' }))
    expect(menuButton).toHaveAttribute('aria-expanded', 'false')
    expect(menuButton).toHaveFocus()
  })

  it('opens details as a modal drawer and tells the page when it is dismissed', async () => {
    function Page() {
      const [open, setOpen] = useState(false)
      return (
        <ShellFrame
          context={open ? <aside className="context-drawer">Thread details</aside> : undefined}
          contextKey={open ? 'details' : undefined}
          mainClassName="aw-main--conversation"
          onContextDismiss={() => setOpen(false)}
          project={project}
          user={user}
        >
          <button aria-pressed={open} onClick={() => setOpen(!open)} type="button">
            Show details
          </button>
        </ShellFrame>
      )
    }
    renderInApp(<Page />)

    // A conversation brings its own header, so the shell's bar is gone.
    expect(screen.queryByRole('button', { name: /open navigation/ })).not.toBeInTheDocument()

    const toggle = screen.getByRole('button', { name: 'Show details' })
    toggle.focus()
    fireEvent.click(toggle)
    expect(screen.getByRole('dialog', { name: 'Details' })).toHaveAttribute('aria-modal', 'true')
    expect(document.querySelector('#main-workspace')).toHaveAttribute('inert')
    await waitFor(() => expect(screen.getByRole('button', { name: 'Close details' })).toHaveFocus())

    fireEvent.keyDown(document, { key: 'Escape' })
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument()
    expect(toggle).toHaveAttribute('aria-pressed', 'false')
    expect(toggle).toHaveFocus()

    // Dismissing reset the page, so its toggle opens the drawer again in one tap.
    fireEvent.click(toggle)
    expect(screen.getByRole('dialog', { name: 'Details' })).toBeInTheDocument()
  })

  it('enters a thread through its own Close button even when a status action comes first', async () => {
    const panel = (
      <aside className="context-drawer">
        <button type="button">Close with outcome</button>
        <button className="aw-panelclose" type="button">Close thread</button>
      </aside>
    )
    renderInApp(
      <ShellFrame context={panel} contextKey="thread" project={project} user={user}>
        <h1>Conversation</h1>
      </ShellFrame>,
    )
    await waitFor(() => expect(screen.getByRole('button', { name: 'Close thread' })).toHaveFocus())
  })

  it('keeps the drawer open through a project unfolded in it and closes it on any other navigation', () => {
    function Probe() {
      const navigate = useNavigate()
      return (
        <>
          <button onClick={() => navigate('/projects/b')} type="button">
            Go to project B
          </button>
          <button onClick={() => navigate('/projects/b/channels/c')} type="button">
            Open channel
          </button>
        </>
      )
    }
    renderInApp(
      <ShellFrame project={project} user={user}>
        <Probe />
      </ShellFrame>,
    )
    const sidebar = document.querySelector<HTMLElement>('#project-sidebar')

    fireEvent.click(screen.getByRole('button', { name: 'Agent Workspace: open navigation' }))
    expect(sidebar).toHaveAttribute('data-mobile-open', 'true')
    act(() => fireEvent.click(screen.getByRole('button', { name: 'Last sidebar action' })))
    act(() => fireEvent.click(screen.getByRole('button', { name: 'Go to project B' })))
    expect(sidebar).toHaveAttribute('data-mobile-open', 'true')

    act(() => fireEvent.click(screen.getByRole('button', { name: 'Open channel' })))
    expect(sidebar).toHaveAttribute('data-mobile-open', 'false')
  })
})
