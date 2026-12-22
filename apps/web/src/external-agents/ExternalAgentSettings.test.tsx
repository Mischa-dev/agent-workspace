import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import type { ReactNode } from 'react'
import { MemoryRouter } from 'react-router-dom'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import axe from 'axe-core'

import { AgentAccess } from './AgentAccess'
import { ExternalAgentSettings } from './ExternalAgentSettings'

const projectId = '019fd100-0000-7000-8000-000000000001'
const connectionId = '019fd100-0000-7000-8000-000000000002'
const actorId = '019fd100-0000-7000-8000-000000000003'
const token = `aw_ext_${'x'.repeat(43)}`
const hostileName = '<img src=x onerror=alert(1)>'

const connection = {
  id: connectionId,
  projectId,
  actorId,
  connectionName: 'Rook',
  displayName: hostileName,
  handle: 'rook',
  role: 'member',
  runtimeKind: 'custom_mcp',
  runtimeVersion: null,
  scopes: ['read', 'write', 'events'],
  status: 'active',
  version: 1,
  lastUsedAt: null,
  lastErrorCategory: null,
  disabledAt: null,
  removedAt: null,
  createdAt: '2026-08-05T07:00:00Z',
  updatedAt: '2026-08-05T07:00:00Z',
}

type Sent = { path: string; method: string; body: unknown; headers: Headers }

/** A server with one agent's connection; answers every op with nothing in it. */
function serve(connections: unknown[], change?: (sent: Sent) => unknown) {
  const sent: Sent[] = []
  vi.stubGlobal(
    'fetch',
    vi.fn((input: RequestInfo | URL, init?: RequestInit) => {
      const path = String(input)
      const answer = (body: unknown) =>
        Promise.resolve(new Response(JSON.stringify(body), { status: 200, headers: { 'content-type': 'application/json' } }))
      if (path.includes('/ops/')) return answer({ outcome: 'ok', value: { statuses: [], budgets: [], meters: [], connections: [] } })
      const method = init?.method ?? 'GET'
      if (method === 'GET') return answer({ connections })
      const request = { path, method, body: init?.body ? JSON.parse(String(init.body)) : null, headers: new Headers(init?.headers) }
      sent.push(request)
      return answer(change?.(request) ?? {})
    }),
  )
  return sent
}

function show(children: ReactNode) {
  return render(
    <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false }, mutations: { retry: false } } })}>
      <MemoryRouter>{children}</MemoryRouter>
    </QueryClientProvider>,
  )
}

beforeEach(() => {
  document.cookie = 'agent_workspace_csrf=csrf-external; Path=/'
  Object.assign(navigator, { clipboard: { writeText: vi.fn().mockResolvedValue(undefined) } })
})

afterEach(() => {
  cleanup()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
  document.cookie = 'agent_workspace_csrf=; Max-Age=0; Path=/'
})

describe('the agents of a project', () => {
  it('links each to its page, with its name kept inert', async () => {
    serve([connection, { ...connection, id: actorId, displayName: 'Gone', status: 'removed' }])
    const rendered = show(<ExternalAgentSettings projectId={projectId} />)
    const link = await screen.findByRole('link', { name: hostileName })
    expect(link).toHaveAttribute('href', expect.stringContaining(`/messages/agents/${actorId}`))
    expect(screen.queryByRole('link', { name: 'Gone' })).not.toBeInTheDocument()
    expect(document.querySelector('img')).toBeNull()
    expect((await axe.run(rendered.container, { rules: { 'color-contrast': { enabled: false } } })).violations).toEqual([])
  })

  it('leads to adding one when there are none', async () => {
    serve([])
    show(<ExternalAgentSettings projectId={projectId} />)
    expect(await screen.findByText('No agents here yet')).toBeVisible()
    expect(screen.getByRole('link', { name: 'Add an agent' })).toHaveAttribute(
      'href',
      expect.stringContaining(`/messages/agents/new?project=${projectId}`),
    )
  })
})

describe('an agent’s sign-in', () => {
  const access = <AgentAccess accountId={actorId} connectionId={connectionId} name="Rook" spaceId={projectId} />

  it('is turned off and removed only on purpose', async () => {
    const sent = serve([connection], () => ({ connection: { ...connection, status: 'disabled', version: 2 }, oneTimeCredential: null }))
    show(access)
    fireEvent.click(await screen.findByRole('button', { name: 'Turn off' }))
    await waitFor(() => expect(sent).toHaveLength(1))
    expect(sent[0]).toMatchObject({ method: 'PATCH', body: { expectedVersion: 1, enabled: false } })
    expect(sent[0].headers.get('x-csrf-token')).toBe('csrf-external')

    fireEvent.click(await screen.findByRole('button', { name: 'Remove' }))
    expect(await screen.findByRole('dialog', { name: 'Remove Rook?' })).toBeVisible()
    fireEvent.click(screen.getByRole('button', { name: 'Cancel' }))
    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument())
    expect(sent).toHaveLength(1)
  })

  it('shows a new token once, and never puts it in an address', async () => {
    const sent = serve([connection], () => ({
      connection: { ...connection, version: 2 },
      oneTimeCredential: { id: connectionId, token, tokenPrefix: token.slice(0, 16), expiresAt: '2026-09-04T07:00:00Z' },
    }))
    show(access)
    fireEvent.click(await screen.findByRole('button', { name: 'New token' }))
    fireEvent.click(await screen.findByRole('button', { name: 'Make a new token' }))
    expect(await screen.findByText(token)).toBeVisible()
    expect(sent.every(({ path }) => !path.includes('aw_ext_'))).toBe(true)
    fireEvent.click(screen.getByRole('button', { name: 'Copy token' }))
    await waitFor(() => expect(navigator.clipboard.writeText).toHaveBeenCalledWith(token))
    fireEvent.click(screen.getByRole('button', { name: 'Done' }))
    expect(screen.queryByText(token)).not.toBeInTheDocument()
  })
})
