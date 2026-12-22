import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter } from 'react-router-dom'
import { afterEach, describe, expect, it, vi } from 'vitest'

import { WorksAs } from './WorksAs'

const agent = { agentConnectionId: 'c1', accountId: 'a1', name: 'Rook', handle: 'rook', actAs: 'rook', paused: false }

function serve() {
  const calls: { op: string; input: unknown }[] = []
  vi.stubGlobal(
    'fetch',
    vi.fn((input: RequestInfo | URL, init?: RequestInit) => {
      const op = new URL(String(input), 'http://workspace.test').pathname.split('/ops/')[1]
      if (op && init?.body) calls.push({ op, input: JSON.parse(String(init.body)) })
      const value: Record<string, unknown> = {
        connected_app_agent_list: { appId: 'app', agents: [], available: [agent] },
        agent_create: { accountId: 'a2', connectionId: 'c2', spaceId: 's1' },
        connected_app_account_set: { appId: 'app-2', accountId: 'a2' },
      }
      const body = op ? { outcome: 'ok', value: value[op] ?? {} } : { projects: [] }
      return Promise.resolve(new Response(JSON.stringify(body), { status: 200, headers: { 'content-type': 'application/json' } }))
    }),
  )
  return calls
}

const show = (actingAs: string, agentId: string | null, onChanged = vi.fn()) => {
  render(
    <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false }, mutations: { retry: false } } })}>
      <MemoryRouter>
        <WorksAs app={{ id: 'app', clientName: 'Desk', actingAs, agentId }} onChanged={onChanged} />
      </MemoryRouter>
    </QueryClientProvider>,
  )
  return onChanged
}

const open = async () => {
  const button = await screen.findByRole('button', { name: 'Change' })
  await waitFor(() => expect(button).toBeEnabled())
  fireEvent.click(button)
}

afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

describe('who a connected app works as', () => {
  it('moves to an agent of its own, made on the way', async () => {
    const calls = serve()
    const changed = show('you', null)
    await open()
    fireEvent.click(await screen.findByRole('menuitem', { name: 'A new agent of its own' }))
    expect(await screen.findByLabelText('Its name')).toHaveValue('Desk')
    fireEvent.click(screen.getByRole('button', { name: 'Give it an agent' }))
    await waitFor(() => expect(changed).toHaveBeenCalled())
    expect(calls.map((call) => call.op).filter((op) => op !== 'connected_app_agent_list')).toEqual(['agent_create', 'connected_app_account_set'])
    expect(calls.at(-1)?.input).toEqual({ appId: 'app', agentConnectionId: 'c2' })
  })

  it('goes back to you, and isn’t offered who it already is', async () => {
    const calls = serve()
    const changed = show('Rook', 'a1')
    await open()
    expect(screen.queryByRole('menuitem', { name: /Rook/ })).not.toBeInTheDocument()
    fireEvent.click(await screen.findByRole('menuitem', { name: 'You' }))
    await waitFor(() => expect(changed).toHaveBeenCalled())
    expect(calls.at(-1)).toEqual({ op: 'connected_app_account_set', input: { appId: 'app' } })
  })
})
