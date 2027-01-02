import { fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { describe, expect, it } from 'vitest'

import { App } from '../app/App'
import {
  authenticatedSession,
  installAppShellLifecycle,
  installStandardApi,
  jsonResponse,
  organization,
  ownerOrganizationId,
  projectAId,
  projectBId,
} from '../test/appHarness'
import { parseSettingsPath } from './route'
import { setCurrentWorkspaceSlug } from '../app/href'
import { permissionsOf } from '../test/permissions'

describe('settings addresses', () => {
  installAppShellLifecycle()

  it.each([
    ['/settings', '/settings/account/profile'],
    ['/settings/account', '/settings/account/profile'],
    ['/settings/appearance', '/settings/account/appearance'],
    [`/projects/${projectBId}/settings`, `/w/mischa/settings/spaces/${projectBId}/general`],
    [`/projects/${projectBId}/settings?tab=members`, `/w/mischa/settings/spaces/${projectBId}/members`],
    [`/projects/${projectBId}/settings?tab=agents`, `/w/mischa/settings/spaces/${projectBId}/agents`],
    [`/projects/${projectBId}/settings?tab=codex`, `/w/mischa/settings/spaces/${projectBId}/run-requests`],
    [`/projects/${projectBId}/settings?tab=repositories`, `/w/mischa/settings/spaces/${projectBId}/repositories`],
    [`/projects/${projectBId}/settings?tab=github`, `/w/mischa/settings/spaces/${projectBId}/repositories`],
  ])('sends the old link %s to %s', async (from, to) => {
    installStandardApi()
    window.history.replaceState({}, '', from)
    render(<App />)
    await waitFor(() => expect(window.location.pathname).toBe(to))
    expect(await screen.findByRole('navigation', { name: 'Settings' })).toBeVisible()
  })

  it.each([
    ['/settings/workspace/run-defaults', '/w/mischa/settings/runs#defaults'],
    ['/settings/workspace/ai', '/w/mischa/settings/runs#suggestions'],
    ['/settings/workspace/modules', '/w/mischa/settings/features'],
    ['/settings/workspace/layout', '/w/mischa/settings/features#layout'],
    [`/settings/projects/${projectBId}/environments`, `/w/mischa/settings/spaces/${projectBId}/runs#environments`],
    [`/settings/projects/${projectBId}/ai`, `/w/mischa/settings/spaces/${projectBId}/runs#suggestions`],
    // A link to one setting keeps pointing at it.
    [`/settings/projects/${projectBId}/environments#setting-run.environment`, `/w/mischa/settings/spaces/${projectBId}/runs#setting-run.environment`],
  ])('sends the moved page %s to %s', async (from, to) => {
    installStandardApi()
    window.history.replaceState({}, '', from)
    render(<App />)
    await waitFor(() => expect(`${window.location.pathname}${window.location.hash}`).toBe(to))
  })

  it('completes a Project address without a page and sends unknown ones to the account', () => {
    // Outside any workspace's pages, addresses are built in the current one.
    setCurrentWorkspaceSlug(null)
    expect(parseSettingsPath(`projects/${projectBId}`)).toEqual({
      kind: 'redirect',
      to: `/w/-/settings/spaces/${projectBId}/general`,
    })
    expect(parseSettingsPath(`projects/${projectBId}`, '?tab=unknown')).toEqual({
      kind: 'redirect',
      to: `/w/-/settings/spaces/${projectBId}/general`,
    })
    expect(parseSettingsPath('nowhere/at/all')).toEqual({ kind: 'redirect', to: '/settings/account/profile' })
    expect(parseSettingsPath(`projects/${projectBId}/codex-runs`)).toEqual({
      kind: 'redirect',
      to: `/w/-/settings/spaces/${projectBId}/run-requests`,
    })
    expect(parseSettingsPath(`projects/${projectBId}/automation`)).toEqual({
      kind: 'redirect',
      to: `/w/-/settings/spaces/${projectBId}/automations`,
    })
  })

  it('says why GitHub didn’t connect when the return has no Project in it', async () => {
    installStandardApi()
    window.history.replaceState({}, '', '/settings?github=error&reason=expired')
    render(<App />)
    expect(await screen.findByText(/link expired/)).toBeVisible()
    await waitFor(() => expect(window.location.pathname).toBe('/settings/account/profile'))
    await waitFor(() => expect(window.location.search).toBe(''))
  })

  it('says why single sign-on didn’t link when the link comes back', async () => {
    installStandardApi()
    window.history.replaceState({}, '', '/settings/account/profile?workosError=linked_elsewhere')
    render(<App />)
    expect(await screen.findByText(/already linked to a different account here/)).toBeVisible()
    await waitFor(() => expect(window.location.search).toBe(''))
    expect(window.location.pathname).toBe('/settings/account/profile')
  })

  it('finds a single setting by name and links to the page that holds it', async () => {
    const fetchMock = installStandardApi()
    const standard = fetchMock.getMockImplementation()
    fetchMock.mockImplementation((input, init) => {
      if (String(input) === '/api/v1/settings/registry') {
        return jsonResponse({
          settings: [
            {
              key: 'run.reasoning',
              label: 'Reasoning',
              description: 'How hard the model thinks before answering.',
              valueType: { type: 'choice', options: ['default', 'high'] },
              scopes: ['workspace', 'user', 'project'],
              launchOverride: true,
              default: 'default',
            },
          ],
        })
      }
      return standard ? standard(input, init) : jsonResponse({})
    })
    window.sessionStorage.clear()
    window.history.replaceState({}, '', '/settings/account/profile')
    render(<App />)

    fireEvent.change(await screen.findByRole('searchbox', { name: 'Search settings' }), {
      target: { value: 'thinks' },
    })
    const results = await screen.findByRole('list', { name: 'Matching settings' })
    const links = within(results).getAllByRole('link')
    expect(links.map((link) => link.getAttribute('href'))).toEqual([
      '/w/mischa/settings/runs#setting-run.reasoning',
      `/w/mischa/settings/spaces/${projectAId}/runs#setting-run.reasoning`,
    ])
    expect(within(results).getAllByText('Reasoning')).toHaveLength(2)
  })

  it('starts a workspace page afresh on another workspace, so nothing typed for one is saved to it', async () => {
    const side = { id: ownerOrganizationId, name: 'Side project', slug: 'side', role: 'owner' as const, permissions: permissionsOf('owner') }
    const fetchMock = installStandardApi({ ...authenticatedSession, organizations: [organization, side] })
    const standard = fetchMock.getMockImplementation()
    fetchMock.mockImplementation((input, init) => {
      if (String(input).endsWith('/mail')) {
        return jsonResponse({
          configured: false,
          enabled: false,
          provider: null,
          smtp: null,
          fromAddress: null,
          fromName: null,
          passwordSet: false,
          lastTest: null,
          updatedAt: null,
          yourAddress: null,
        })
      }
      return standard ? standard(input, init) : jsonResponse({})
    })
    window.sessionStorage.clear()
    window.history.replaceState({}, '', '/w/-/settings/email')
    render(<App />)

    // Both workspaces' email settings are loaded once, so later switches show them at once.
    const picker = await screen.findByRole('combobox', { name: 'Workspace' })
    fireEvent.change(picker, { target: { value: side.id } })
    await screen.findByText(/How Side project sends email/)
    fireEvent.change(picker, { target: { value: organization.id } })
    await screen.findByText(/How Mischa sends email/)
    fireEvent.change(await screen.findByLabelText('Server'), { target: { value: 'smtp.mischa.example' } })

    fireEvent.change(picker, { target: { value: side.id } })
    await screen.findByText(/How Side project sends email/)
    expect(screen.getByLabelText('Server')).toHaveValue('')
    expect(window.location.pathname).toBe('/w/side/settings/email')
  })

  it('opens the server’s problems to a plain member who runs the server, and nothing that takes a manager', async () => {
    const member = { ...organization, role: 'member' as const, permissions: permissionsOf('member') }
    const session = { ...authenticatedSession, organizations: [member], user: { ...authenticatedSession.user, capabilities: { createProject: true, serverStatus: true } } }
    const fetchMock = installStandardApi(session)
    const standard = fetchMock.getMockImplementation()
    fetchMock.mockImplementation((input, init) => {
      const path = String(input)
      if (path.endsWith('/server')) return jsonResponse({ error: { code: 'permission_denied', message: 'Not for your role.' } }, 403)
      if (path.includes('server_update_list')) return jsonResponse({ outcome: 'ok', value: { open: null, past: [], updater: null } })
      if (path.includes('server_problem_list')) return jsonResponse({ outcome: 'ok', value: { open: [], cleared: [], firstLook: null, firstLookMinutes: 30 } })
      return standard ? standard(input, init) : jsonResponse({})
    })
    window.history.replaceState({}, '', '/w/mischa/settings/server')
    render(<App />)
    expect(await screen.findByText('Nothing is wrong right now.')).toBeVisible()
    expect(await screen.findByText(/These are shown to owners of this workspace/)).toBeVisible()
    expect(screen.queryByRole('button', { name: 'Check again' })).toBeNull()
    const nav = screen.getByRole('navigation', { name: 'Settings' })
    expect(within(nav).getByRole('link', { name: 'Server' })).toBeInTheDocument()
    expect(within(nav).queryByRole('link', { name: 'Sign-in' })).toBeNull()
    expect(within(nav).queryByRole('link', { name: 'Email' })).toBeNull()
  })
})
