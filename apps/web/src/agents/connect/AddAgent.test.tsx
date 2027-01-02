import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter } from 'react-router-dom'
import { afterEach, describe, expect, it, vi } from 'vitest'

import { AddAgent, type AddAgentProps } from './AddAgent'
import { Hello } from './Hello'

const computer = {
  id: 'h1',
  name: 'Laptop',
  status: 'active',
  canManage: true,
  capabilities: { linkedComputer: true },
  owner: { kind: 'person', name: 'Ana' },
  describedAgents: [
    { hostAgentRef: 'coder', name: 'Coder', program: { title: 'Coder', version: '1.2' } },
    { hostAgentRef: 'helper', name: 'Helper', program: { title: 'Helper' } },
    { hostAgentRef: 'broken', name: 'Broken', program: { title: 'Broken' }, problem: 'Broken isn’t signed in.' },
  ],
  agents: [],
}

type Call = { op: string; input: Record<string, unknown>; key: string | null }

/** Answers operations by name; a function sees what was sent. */
function serve(answers: Record<string, unknown>) {
  const calls: Call[] = []
  vi.stubGlobal(
    'fetch',
    vi.fn((input: RequestInfo | URL, init?: RequestInit) => {
      const url = new URL(String(input), 'http://workspace.test')
      const op = url.pathname.split('/ops/')[1]
      const respond = (status: number, body: unknown) =>
        Promise.resolve(new Response(JSON.stringify(body), { status, headers: { 'content-type': 'application/json' } }))
      if (!op) return respond(200, { people: [{ id: 'p', handle: 'coder', name: 'Coder' }], conversations: [] })
      const asked = url.searchParams.get('input')
      const sent = init?.body ? JSON.parse(String(init.body)) : asked ? JSON.parse(asked) : {}
      calls.push({ op, input: sent, key: new Headers(init?.headers).get('idempotency-key') })
      const answer = answers[op]
      const value = typeof answer === 'function' ? answer(sent) : answer
      if (value instanceof Error) return respond(400, { outcome: 'invalid_request', field: 'handle', message: value.message, retryCategory: 'fix_input' })
      return respond(200, { outcome: 'ok', value: value ?? {} })
    }),
  )
  return calls
}

function show(props: AddAgentProps = {}) {
  render(
    <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false }, mutations: { retry: false } } })}>
      <MemoryRouter>
        <AddAgent {...props} />
      </MemoryRouter>
    </QueryClientProvider>,
  )
}

const settingsOf = (runsOn: Record<string, unknown>) => ({ agent: 'a1', displayName: 'Coder', version: 1, reach: 'online', runsOn })

afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

describe('adding an agent', () => {
  it('on a linked computer takes a press, and is done when it said hello', async () => {
    const connected = vi.fn()
    const calls = serve({
      host_list: { hosts: [computer] },
      agent_create: { accountId: 'a1', connectionId: 'c1', spaceId: 's1' },
      agent_settings_get: settingsOf({ kind: 'computer', inTouch: true, helloAnsweredAt: '2026-12-21T00:00:00Z' }),
    })
    show({ onConnected: connected, spaceId: 's9' })
    expect(await screen.findByRole('checkbox', { name: /Broken/ })).toBeDisabled()
    fireEvent.click(screen.getByRole('checkbox', { name: /Coder/ }))
    fireEvent.change(await screen.findByLabelText('Name'), { target: { value: 'Otto' } })
    expect(screen.getByLabelText('Handle')).toHaveValue('otto')
    fireEvent.click(screen.getByRole('button', { name: 'Add Otto' }))
    expect(await screen.findByText('Otto said hello')).toBeVisible()
    await waitFor(() => expect(connected).toHaveBeenCalledExactlyOnceWith('a1'))
    expect(screen.getByRole('link', { name: 'Message Otto' })).toBeVisible()
    expect(calls.find((call) => call.op === 'agent_create')?.input).toEqual({
      displayName: 'Otto',
      handle: 'otto',
      setup: { computer: { hostId: 'h1', hostAgentRef: 'coder' } },
      joins: ['s9'],
    })
    expect(calls.some((call) => call.op === 'agent_hello_ask')).toBe(true)
  })

  it('says a taken handle beside it, and trying the same one again asks for the same agent', async () => {
    let refuse = true
    const calls = serve({
      host_list: { hosts: [computer] },
      agent_create: () => (refuse ? new Error('Someone here already has that handle. Choose another.') : { accountId: 'a1' }),
      agent_settings_get: settingsOf({ kind: 'computer', inTouch: true }),
    })
    show()
    fireEvent.click(await screen.findByRole('checkbox', { name: /Helper/ }))
    fireEvent.click(await screen.findByRole('button', { name: 'Add Helper' }))
    expect(await screen.findByText(/already has that handle/)).toBeVisible()
    refuse = false
    fireEvent.click(screen.getByRole('button', { name: 'Add Helper' }))
    expect(await screen.findByText('Starting it. Waiting for Helper to say hello')).toBeVisible()
    const keys = calls.filter((call) => call.op === 'agent_create').map((call) => call.key)
    expect(keys).toHaveLength(2)
    expect(keys[0]).toBe(keys[1])
  })

  it('in another app gives one message to paste, with no token in sight', async () => {
    const url = 'https://workspace.test/connect/agent/abc'
    const calls = serve({
      host_list: { hosts: [] },
      agent_recipe_list: { recipes: [{ id: 'first', title: 'First app' }] },
      agent_create: { accountId: 'a1', link: { url, app: 'first', expiresAt: '2036-01-01T00:00:00Z' } },
      agent_settings_get: { ...settingsOf({ kind: 'nothing' }), reach: 'never' },
    })
    show({ preset: { name: 'Mara', instructions: 'Be kind.' } })
    fireEvent.click(await screen.findByRole('button', { name: 'Choose the app' }))
    expect(await screen.findByLabelText('Handle')).toHaveValue('mara')
    fireEvent.click(screen.getByRole('button', { name: 'Add Mara' }))
    expect(await screen.findByText(new RegExp(url))).toBeVisible()
    expect(screen.getByText('Waiting for it to sign in')).toBeVisible()
    expect(calls.find((call) => call.op === 'agent_create')?.input).toMatchObject({ handle: 'mara', instructions: 'Be kind.' })
  })

  it('in an app that runs when it’s called asks for its start call, then says hello by it', async () => {
    let signedIn = false
    let called = false
    const startCall = () => ({ help: 'Open the routine.', set: called, proven: called })
    const calls = serve({
      host_list: { hosts: [] },
      agent_recipe_list: { recipes: [{ id: 'bot', title: 'Bot app' }] },
      agent_create: { accountId: 'a1', link: { url: 'https://workspace.test/connect/agent/abc', app: 'bot', expiresAt: '2036-01-01T00:00:00Z' } },
      agent_settings_get: () => ({
        ...settingsOf({ kind: signedIn ? 'app' : 'nothing', name: 'Bot app', startCall: startCall(), helloAnsweredAt: signedIn ? '2027-01-01T00:00:00Z' : undefined }),
      }),
      agent_hello_ask: { agent: 'a1', conversationId: 'd1', messageId: 'm1' },
      connection_list: { connections: [] },
      connection_create: () => {
        called = true
        return { connection: { id: 'k1' } }
      },
    })
    show({ preset: { name: 'Mara' } })
    fireEvent.click(await screen.findByRole('button', { name: 'Choose the app' }))
    fireEvent.click(await screen.findByRole('button', { name: 'Add Mara' }))
    expect(await screen.findByText('Waiting for it to sign in')).toBeVisible()
    expect(screen.queryByLabelText('Address to call')).toBeNull()
    signedIn = true
    // Its hello was answered in the app; it still has to be called.
    fireEvent.change(await screen.findByLabelText('Address to call', {}, { timeout: 4000 }), { target: { value: 'https://bot.example.test/hook/1' } })
    expect(screen.getByText(/Open the routine\./)).toBeVisible()
    expect(screen.queryByText('Mara said hello')).toBeNull()
    fireEvent.change(screen.getByLabelText('Secret'), { target: { value: 'shh' } })
    const hellos = () => calls.filter((call) => call.op === 'agent_hello_ask').length
    expect(hellos()).toBe(1)
    fireEvent.click(screen.getByRole('button', { name: 'Save start call' }))
    expect(await screen.findByText('Mara said hello', {}, { timeout: 4000 })).toBeVisible()
    expect(hellos()).toBe(2)
    expect(calls.find((call) => call.op === 'connection_create')?.input).toMatchObject({
      account: 'a1',
      webhookUrl: 'https://bot.example.test/hook/1',
      webhookShape: 'call',
      startCall: { authHeader: 'Authorization', secret: 'shh' },
    })
  })

  it('asks about a start call from where the agent ran before', async () => {
    const link = { url: 'https://workspace.test/connect/agent/abc', app: 'called', expiresAt: '2036-01-01T00:00:00Z' }
    let kind = 'nothing'
    let proven = false
    let refuses = true
    const done = vi.fn()
    const calls = serve({
      agent_settings_get: () => settingsOf({ kind, inTouch: true, startCall: { help: 'Copy it there.', set: true, proven } }),
      connection_list: { connections: [{ id: 'k1', version: 3, webhookShape: 'call', webhookUrl: 'https://old.test/run', startCall: { authHeader: 'authorization', headers: {} } }] },
      connection_update: {},
      agent_hello_ask: () => {
        if (refuses) return new Error('Not now.')
        proven = false
        return { agent: 'a1', conversationId: 'd1', messageId: 'm1' }
      },
    })
    render(
      <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false }, mutations: { retry: false } } })}>
        <MemoryRouter>
          <Hello added={{ accountId: 'a1', handle: 'otto', hello: null, link, missing: null, name: 'Otto', token: null }} onDone={done} />
        </MemoryRouter>
      </QueryClientProvider>,
    )
    expect(await screen.findByText(new RegExp(link.url))).toBeVisible()
    expect(screen.queryByLabelText('Address to call')).toBeNull()
    // It signed in and answered, and only the old address was called.
    kind = 'app'
    proven = true
    const address = await screen.findByLabelText('Address to call', {}, { timeout: 4000 })
    expect(address).toHaveValue('https://old.test/run')
    expect(done).not.toHaveBeenCalled()
    fireEvent.change(address, { target: { value: 'https://new.test/run' } })
    fireEvent.change(screen.getByLabelText('Secret'), { target: { value: 'shh' } })
    fireEvent.click(screen.getByRole('button', { name: 'Save start call' }))
    // The hello is refused: what the old address proved doesn't finish it.
    expect(await screen.findByText(/That didn’t go through/)).toBeVisible()
    expect(screen.getByText(/Starting it/)).toBeVisible()
    expect(screen.queryByText('Otto said hello')).toBeNull()
    expect(done).not.toHaveBeenCalled()
    refuses = false
    fireEvent.click(screen.getByRole('button', { name: 'Say hello again' }))
    await waitFor(() => expect(calls.filter((call) => call.op === 'agent_hello_ask')).toHaveLength(2))
    await waitFor(() => expect(screen.queryByText(/That didn’t go through/)).toBeNull())
    expect(calls.find((call) => call.op === 'connection_update')?.input).toMatchObject({ connectionId: 'k1', webhookUrl: 'https://new.test/run' })
    expect(done).not.toHaveBeenCalled()
    proven = true
    await waitFor(() => expect(done).toHaveBeenCalledExactlyOnceWith('a1'), { timeout: 4000 })
  })

  it('hands the new agent over unsaid to when the page around it goes on from there', async () => {
    const url = 'https://workspace.test/connect/agent/abc'
    const calls = serve({
      host_list: { hosts: [] },
      agent_recipe_list: { recipes: [{ id: 'first', title: 'First app' }] },
      agent_create: { accountId: 'a1', link: { url, app: 'first', expiresAt: '2036-01-01T00:00:00Z' } },
    })
    const made = vi.fn()
    show({ onMade: made, preset: { name: 'Researcher', handle: 'researcher', teammate: 'researcher' } })
    fireEvent.click(await screen.findByRole('button', { name: 'Choose the app' }))
    fireEvent.click(await screen.findByRole('button', { name: 'Add Researcher' }))
    await waitFor(() => expect(made).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({ accountId: 'a1', link: expect.objectContaining({ url }) })))
    expect(calls.find((call) => call.op === 'agent_create')?.input).toMatchObject({ handle: 'researcher', teammate: 'researcher' })
    expect(calls.some((call) => call.op === 'agent_hello_ask')).toBe(false)
  })

  it('with nothing linked leads to linking a computer', async () => {
    const calls = serve({
      host_list: { hosts: [] },
      host_enrolment_create: { enrolmentId: 'e1', code: 'AB', command: 'curl example.test/link.sh | sh', expiresAt: '2036-01-01T00:00:00Z' },
      host_enrolment_get: { state: 'waiting' },
    })
    show()
    fireEvent.click(await screen.findByRole('button', { name: 'Link a computer' }))
    expect(await screen.findByText(/link\.sh/)).toBeVisible()
    expect(screen.getByText(/Waiting for it to run/)).toBeVisible()
    expect(calls.filter((call) => call.op === 'host_enrolment_create')).toHaveLength(1)
  })

  it('waits for a computer just linked to say which agents are on it', async () => {
    let hosts: unknown[] = []
    serve({
      host_list: () => ({ hosts }),
      host_enrolment_create: { enrolmentId: 'e1', code: 'AB', command: 'curl example.test/link.sh | sh', expiresAt: '2036-01-01T00:00:00Z' },
      host_enrolment_get: { state: 'linked', host: { id: 'h1', name: 'Laptop' } },
    })
    show()
    fireEvent.click(await screen.findByRole('button', { name: 'Link a computer' }))
    expect(await screen.findByText(/Laptop is linked\. Looking for agents on it/)).toBeVisible()
    hosts = [{ ...computer, capabilities: {}, describedAgents: [] }]
    await new Promise((resolve) => setTimeout(resolve, 1200))
    expect(screen.getByText(/Looking for agents on it/)).toBeVisible()
    hosts = [computer]
    expect(await screen.findByRole('checkbox', { name: /Coder/ }, { timeout: 3000 })).toBeVisible()
  })
})
