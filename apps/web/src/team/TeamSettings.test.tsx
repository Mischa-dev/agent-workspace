import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import axe from 'axe-core'

import { TeamSettings } from './TeamSettings'

const projectId = '019fb800-0000-7000-8000-000000000001'
const actorId = '019fb800-0000-7000-8000-000000000002'
const invitationId = '019fb800-0000-7000-8000-000000000003'
const invitationUrl = `http://127.0.0.1:3100/join#token=aw_inv_${'x'.repeat(43)}`

const member = {
  id: '019fb800-0000-7000-8000-000000000004',
  projectId,
  actorId,
  role: 'member',
  displayName: '<img src=x onerror=alert(1)>',
  handle: 'second_human',
  enabled: true,
  version: 1,
  invitedBy: null,
  acceptedInvitationId: null,
  acceptedAt: null,
  disabledByActorId: null,
  disabledAt: null,
  createdAt: '2026-08-01T20:00:00Z',
  executionProfileReadiness: 'not_configured',
  capabilities: { changeRole: true, disable: true, enable: false },
  // The server's choice (W1.37): no Admin for this caller to give.
  assignableRoles: ['member', 'viewer'],
}
const invitation = {
  id: invitationId,
  projectId,
  role: 'member',
  tokenPrefix: 'aw_inv_xxxxxxxxx',
  status: 'active',
  version: 1,
  issuedByActorId: '019fb800-0000-7000-8000-000000000005',
  issuedByDisplayName: 'Project Owner',
  expiresAt: '2026-08-02T20:00:00Z',
  acceptedByActorId: null,
  acceptedAt: null,
  revokedAt: null,
  createdAt: '2026-08-01T20:00:00Z',
}

function jsonResponse(body: unknown) {
  return Promise.resolve(
    new Response(JSON.stringify(body), {
      status: 200,
      headers: { 'content-type': 'application/json' },
    }),
  )
}

function renderTeam() {
  return render(
    <QueryClientProvider
      client={
        new QueryClient({
          defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
        })
      }
    >
      <TeamSettings projectId={projectId} />
    </QueryClientProvider>,
  )
}

describe('TeamSettings', () => {
  beforeEach(() => {
    document.cookie = 'agent_workspace_csrf=csrf-team; Path=/'
    vi.spyOn(globalThis.crypto, 'randomUUID').mockReturnValue(
      '019fb800-0000-7000-8000-000000000006',
    )
    Object.assign(navigator, {
      clipboard: { writeText: vi.fn().mockResolvedValue(undefined) },
    })
  })

  afterEach(() => {
    cleanup()
    vi.restoreAllMocks()
    document.cookie = 'agent_workspace_csrf=; Max-Age=0; Path=/'
  })

  it('renders hostile identity as text and applies an optimistic role update', async () => {
    const requests: Array<{ path: string; init?: RequestInit }> = []
    vi.stubGlobal(
      'fetch',
      vi.fn((input: RequestInfo | URL, init?: RequestInit) => {
        const path = String(input)
        requests.push({ path, init })
        if (path.endsWith('/members') && (init?.method ?? 'GET') === 'GET') {
          return jsonResponse({ members: [member] })
        }
        if (path.endsWith('/invitations') && (init?.method ?? 'GET') === 'GET') {
          return jsonResponse([invitation])
        }
        if (path.endsWith('/ops/space_member_update')) {
          return jsonResponse({
            outcome: 'ok',
            value: { accountId: actorId, name: member.displayName, handle: member.handle, role: 'viewer', version: 2, active: true, spaceId: projectId, viaGroup: false },
          })
        }
        throw new Error(`Unexpected request: ${path}`)
      }),
    )

    const rendered = renderTeam()
    expect(await screen.findByText(member.displayName)).toBeVisible()
    expect(document.querySelector('img')).toBeNull()
    expect(
      (
        await axe.run(rendered.container, {
          rules: { 'color-contrast': { enabled: false } },
        })
      ).violations,
    ).toEqual([])
    const picker = screen.getByLabelText(`Role for ${member.displayName}`)
    expect(within(picker).queryByRole('option', { name: 'Admin' })).toBeNull()
    expect(within(picker).getByRole('option', { name: 'Viewer' })).toBeInTheDocument()
    fireEvent.change(screen.getByLabelText(`Role for ${member.displayName}`), {
      target: { value: 'viewer' },
    })

    await waitFor(() => {
      const update = requests.find(({ path }) => path.endsWith('/ops/space_member_update'))
      expect(JSON.parse(String(update?.init?.body))).toEqual({
        spaceId: projectId,
        account: actorId,
        expectedVersion: 1,
        role: 'viewer',
      })
      const headers = new Headers(update?.init?.headers)
      expect(headers.get('idempotency-key')).toBeTruthy()
      expect(headers.get('x-csrf-token')).toBe('csrf-team')
    })
  })

  it('shows a newly issued link once and never places it in a request URL', async () => {
    const paths: string[] = []
    vi.stubGlobal(
      'fetch',
      vi.fn((input: RequestInfo | URL, init?: RequestInit) => {
        const path = String(input)
        paths.push(path)
        if (path.endsWith('/members')) return jsonResponse({ members: [member] })
        if (path.endsWith('/ops/invitation_create') && init?.method === 'POST') {
          return jsonResponse({ outcome: 'ok', value: { done: 'sent', invitation, joinUrl: invitationUrl } })
        }
        if (path.endsWith('/invitations')) return jsonResponse([invitation])
        throw new Error(`Unexpected request: ${path}`)
      }),
    )

    renderTeam()
    await screen.findByText('Invitation history')
    fireEvent.click(screen.getByRole('button', { name: 'Create invitation link' }))
    expect(await screen.findByText(invitationUrl)).toBeVisible()
    expect(paths.every((path) => !path.includes('aw_inv_'))).toBe(true)
    fireEvent.click(screen.getByRole('button', { name: 'Done' }))
    expect(screen.queryByText(invitationUrl)).not.toBeInTheDocument()
  })

  it('says who manages an agent before it is added', async () => {
    const agent = { actorId: '019fb800-0000-7000-8000-000000000007', actorKind: 'external_agent', displayName: 'Rook', handle: 'rook', managedBy: ['Ada', 'Bo'] }
    const person = { actorId: '019fb800-0000-7000-8000-000000000008', actorKind: 'human', displayName: 'Cy', handle: 'cy', managedBy: [] }
    vi.stubGlobal(
      'fetch',
      vi.fn((input: RequestInfo | URL) => {
        const path = String(input)
        if (path.endsWith('/members')) return jsonResponse({ members: [member] })
        if (path.endsWith('/member-candidates')) return jsonResponse([agent, person])
        return jsonResponse([invitation])
      }),
    )
    renderTeam()
    const picker = await screen.findByLabelText(/^Person/)
    await within(picker).findByRole('option', { name: /Rook/ })
    expect(screen.queryByText(/can act as it/)).toBeNull()
    fireEvent.change(picker, { target: { value: agent.actorId } })
    expect(
      await screen.findByText('Ada and Bo manage Rook and can act as it. Adding it here shares this project with them.'),
    ).toBeVisible()
    fireEvent.change(picker, { target: { value: person.actorId } })
    expect(screen.queryByText(/can act as it/)).toBeNull()
  })

  it('says when an agent is managed from another workspace, without a name (AWD-261)', async () => {
    const agent = { actorId: '019fb800-0000-7000-8000-000000000007', actorKind: 'external_agent', displayName: 'Rook', handle: 'rook', managedBy: [], managedElsewhere: true }
    vi.stubGlobal(
      'fetch',
      vi.fn((input: RequestInfo | URL) => {
        const path = String(input)
        if (path.endsWith('/members')) return jsonResponse({ members: [member] })
        if (path.endsWith('/member-candidates')) return jsonResponse([agent])
        return jsonResponse([invitation])
      }),
    )
    renderTeam()
    const picker = await screen.findByLabelText(/^Person/)
    await within(picker).findByRole('option', { name: /Rook/ })
    fireEvent.change(picker, { target: { value: agent.actorId } })
    expect(
      await screen.findByText(
        'Rook is managed from another workspace, and people who manage it there can act as it. Adding it here shares this project with them.',
      ),
    ).toBeVisible()
  })

  it('does not offer admin invitations to an Organization admin', async () => {
    vi.stubGlobal(
      'fetch',
      vi.fn((input: RequestInfo | URL) =>
        String(input).endsWith('/members')
          ? jsonResponse({ members: [member] })
          : jsonResponse([invitation]),
      ),
    )
    renderTeam()
    await screen.findByText('Invitation history')
    expect(
      within(screen.getByLabelText('Invitation role')).queryByRole('option', {
        name: 'Admin',
      }),
    ).not.toBeInTheDocument()
  })

  // AWD-100: a project's own owner who doesn't manage the workspace's
  // members restricts people here, and isn't shown its invitations.
  it('lists the members for someone the invitations are refused to', async () => {
    vi.stubGlobal(
      'fetch',
      vi.fn((input: RequestInfo | URL) =>
        String(input).endsWith('/invitations')
          ? Promise.resolve(
              new Response(JSON.stringify({ error: { code: 'forbidden', message: 'Forbidden' } }), {
                status: 403,
                headers: { 'content-type': 'application/json' },
              }),
            )
          : String(input).endsWith('/members')
            ? jsonResponse({ members: [member] })
            : jsonResponse({ roles: [] }),
      ),
    )
    renderTeam()
    expect(await screen.findByText('@second_human', { exact: false })).toBeInTheDocument()
    expect(screen.queryByText('Members didn’t load')).toBeNull()
    expect(screen.queryByText('Invitation history')).toBeNull()
    expect(screen.queryByText('Invite people')).toBeNull()
  })
})
