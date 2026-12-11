import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { afterEach, describe, expect, it, vi } from 'vitest'

import { ToastViewport } from '../ui'
import { AgentStartCall } from './AgentStartCall'

const accountId = '019fd300-0000-7000-8000-00000000000a'
const connectionId = '019fd300-0000-7000-8000-00000000000b'

function jsonResponse(body: unknown) {
  return Promise.resolve(
    new Response(JSON.stringify(body), { status: 200, headers: { 'content-type': 'application/json' } }),
  )
}

function saved(url: string) {
  return {
    id: connectionId,
    accountId,
    name: 'Start call',
    webhookUrl: url,
    webhookShape: 'call',
    startCall: { authHeader: 'authorization', headers: { 'x-api-version': '2026-10-21' } },
    state: 'active',
    subscriptions: [],
    version: 3,
  }
}

function renderSection() {
  return render(
    <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
      <AgentStartCall accountId={accountId} name="Rook" />
      <ToastViewport />
    </QueryClientProvider>,
  )
}

describe('AgentStartCall', () => {
  afterEach(() => {
    cleanup()
    vi.unstubAllGlobals()
  })

  it('sets up a call with its secret and plain headers, and never shows the secret again', async () => {
    const writes: unknown[] = []
    let connections: unknown[] = []
    vi.stubGlobal(
      'fetch',
      vi.fn((input: RequestInfo | URL, init?: RequestInit) => {
        if (String(input).includes('/ops/connection_create')) {
          writes.push(JSON.parse(String(init?.body)))
          connections = [saved('https://start.example.test/run')]
          return jsonResponse({ outcome: 'ok', value: { connection: connections[0] } })
        }
        return jsonResponse({ outcome: 'ok', value: { connections } })
      }),
    )
    renderSection()
    fireEvent.click(await screen.findByRole('button', { name: 'Set up a start call' }))
    const save = screen.getByRole('button', { name: 'Save start call' })
    fireEvent.change(screen.getByLabelText('Address to call'), { target: { value: 'https://start.example.test/run' } })
    // No secret yet: there is nothing to save.
    expect(save).toBeDisabled()
    fireEvent.change(screen.getByLabelText('Secret'), { target: { value: 'tok_start' } })
    fireEvent.change(screen.getByLabelText('Other headers (optional)'), { target: { value: 'X-Api-Version: 2026-10-21' } })
    fireEvent.click(save)
    await waitFor(() =>
      expect(writes).toEqual([
        {
          account: accountId,
          name: 'Start call',
          webhookUrl: 'https://start.example.test/run',
          webhookShape: 'call',
          startCall: { authHeader: 'Authorization', headers: { 'X-Api-Version': '2026-10-21' }, secret: 'tok_start' },
        },
      ]),
    )
    expect(await screen.findByText('https://start.example.test/run')).toBeVisible()
    expect(document.body.textContent).not.toContain('tok_start')
  })

  it('asks for the secret again before the address moves', async () => {
    const writes: unknown[] = []
    vi.stubGlobal(
      'fetch',
      vi.fn((input: RequestInfo | URL, init?: RequestInit) => {
        if (String(input).includes('/ops/connection_update')) {
          writes.push(JSON.parse(String(init?.body)))
          return jsonResponse({ outcome: 'ok', value: { connection: saved('https://elsewhere.example.test/run') } })
        }
        return jsonResponse({ outcome: 'ok', value: { connections: [saved('https://start.example.test/run')] } })
      }),
    )
    renderSection()
    fireEvent.click(await screen.findByRole('button', { name: 'Change' }))
    const save = screen.getByRole('button', { name: 'Save start call' })
    // The same address keeps the secret we have.
    expect(save).toBeEnabled()
    fireEvent.change(screen.getByLabelText('Address to call'), { target: { value: 'https://elsewhere.example.test/run' } })
    expect(save).toBeDisabled()
    fireEvent.change(screen.getByLabelText('Secret'), { target: { value: 'tok_again' } })
    fireEvent.click(save)
    await waitFor(() =>
      expect(writes).toEqual([
        {
          connectionId,
          expectedVersion: 3,
          webhookUrl: 'https://elsewhere.example.test/run',
          startCall: { authHeader: 'Authorization', headers: { 'x-api-version': '2026-10-21' }, secret: 'tok_again' },
        },
      ]),
    )
  })
})
