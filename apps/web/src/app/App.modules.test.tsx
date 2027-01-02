import { act, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { describe, expect, it, vi } from 'vitest'

import {
  installAppShellLifecycle,
  installStandardApi,
  jsonResponse,
  organization,
  projectA,
  projectAId,
  projectB,
  projectBId,
} from '../test/appHarness'
import { App } from './App'

// AWD-75: a link into a module that's off shows a turned-off page, not a 404,
// and the module's rows leave the navigation. While the person's module
// settings load, a page or shortcut of a module that can be off waits rather
// than show or run first. This is the app hiding things; the server checks
// access on its own.

function effectiveWith(modulesOff: string[], hidden: string[] = []) {
  return {
    source: 'default',
    preset: null,
    hidden,
    layoutHidden: [],
    words: {},
    lead: [],
    showingHidden: false,
    modulesOff,
  }
}

/** These modules off in every layout and project; Projects is off in the projects listed in `projectsOff` (the default: all of them when it's off), as the server says it in `modulesOff`. */
function withModulesOff(
  modulesOff: string[],
  hidden: string[] = [],
  projectsOff = modulesOff.includes('projects') ? [projectAId, projectBId] : [],
) {
  const standard = installStandardApi()
  vi.stubGlobal('fetch', (input: RequestInfo | URL, init?: RequestInit) => {
    const path = String(input)
    if (path.endsWith('/layout')) return jsonResponse({ effective: effectiveWith(modulesOff, hidden) })
    const flagged = (project: typeof projectA) => ({
      ...project,
      modulesOff: [...modulesOff.filter((module) => module !== 'projects'), ...(projectsOff.includes(project.id) ? ['projects'] : [])],
    })
    if (path.startsWith('/api/v1/projects?')) return jsonResponse({ projects: [projectA, projectB].map(flagged) })
    // A single project, opened or switched to, carries it too.
    for (const project of [projectA, projectB]) {
      if (path.endsWith(`/projects/${project.id}`)) return jsonResponse(flagged(project))
      if (path.endsWith(`/projects/${project.id}/switch`)) {
        return jsonResponse({ project: flagged(project), navigation: project.navigation, href: project.navigation.href })
      }
    }
    return standard(input, init)
  })
}

/** Layout requests wait until `answer` is called, with these modules off (or `fail` for an error). */
function withLayoutLater() {
  const standard = installStandardApi()
  const waiting: Array<(response: Promise<Response>) => void> = []
  let settled: (() => Promise<Response>) | null = null
  vi.stubGlobal('fetch', (input: RequestInfo | URL, init?: RequestInit) => {
    if (!String(input).endsWith('/layout')) return standard(input, init)
    if (settled) return settled()
    return new Promise<Response>((resolve) => waiting.push((response) => void response.then(resolve)))
  })
  const settle = async (respond: () => Promise<Response>) => {
    settled = respond
    await act(async () => {
      for (const resolve of waiting.splice(0)) resolve(respond())
    })
  }
  return {
    answer: (modulesOff: string[]) => settle(() => jsonResponse({ effective: effectiveWith(modulesOff) })),
    fail: () => settle(() => Promise.resolve(new Response('{"error":{"code":"unavailable"}}', { status: 503 }))),
  }
}

const pagesPage = () => screen.queryByRole('heading', { level: 1, name: 'Pages' })

/** Shows the settings pages folded behind "N more", also in the groups that are folded themselves. */
function unfoldSettings() {
  for (const button of screen.queryAllByRole('button', { name: /^\d+ more$/, hidden: true })) fireEvent.click(button)
}

describe('modules that are off', () => {
  installAppShellLifecycle()

  it('a link into an off module opens the turned-off page', async () => {
    withModulesOff(['pages'], ['area.pages', 'area.decisions'])
    window.history.replaceState({}, '', `/projects/${projectAId}/pages`)
    render(<App />)
    expect(await screen.findByRole('heading', { name: 'Pages is turned off' })).toBeVisible()
    expect(screen.getByText(/Nothing was deleted/)).toBeVisible()
    expect(screen.queryByRole('heading', { name: 'Page not found' })).toBeNull()
  })

  it('with Projects off, neither Home nor the sidebar lists projects', async () => {
    withModulesOff(['projects', 'channels', 'tasks', 'pages', 'whiteboards', 'code', 'runs', 'automations'])
    window.history.replaceState({}, '', '/w/-/home')
    render(<App />)
    expect(await screen.findByRole('heading', { name: /^(Welcome|Good (morning|afternoon|evening)), / })).toBeVisible()
    expect(await screen.findByRole('link', { name: 'Chats' })).toBeVisible()
    expect(screen.queryByRole('heading', { name: 'Recent projects' })).toBeNull()
    expect(document.querySelector('.aw-tree')).toBeNull()
    expect(screen.queryByRole('link', { name: 'New project' })).toBeNull()
  })

  it('the sidebar follows each project’s own Projects setting, not Home’s', async () => {
    const tile = `[data-project="${projectAId}"]`
    // Projects off at Home but on in Agent Workspace (another workspace, say).
    withModulesOff(['projects'], [], [])
    window.history.replaceState({}, '', '/w/-/home')
    const first = render(<App />)
    await waitFor(() => expect(first.container.querySelector(tile)).toBeTruthy())
    first.unmount()
    // Projects on at Home but off in Agent Workspace.
    withModulesOff([], [], [projectAId])
    const second = render(<App />)
    // Once the list has loaded, Home lists Agent Workspace; the sidebar doesn't.
    await waitFor(() =>
      expect(
        screen
          .getAllByRole('link', { name: /^Agent Workspace/ })
          .some((link) => link.classList.contains('aw-projectcard')),
      ).toBe(true),
    )
    expect(second.container.querySelector(tile)).toBeNull()
  })

  it('turning Projects off in Features takes its projects out of the sidebar', async () => {
    let off = false
    const standard = installStandardApi()
    const modules = () => ({
      built: [],
      modules: [{ id: 'projects', name: 'Projects', description: 'Projects', switchable: true, on: !off, switchedOn: !off, needs: [] }],
    })
    vi.stubGlobal('fetch', (input: RequestInfo | URL, init?: RequestInit) => {
      const path = String(input)
      if (path.endsWith('/layout')) return jsonResponse({ effective: effectiveWith(off ? ['projects'] : []) })
      if (path.endsWith(`/w/${organization.id}/ops/workspace_update`)) {
        off = true
        return jsonResponse({ outcome: 'ok', value: { switched: { projects: false } } })
      }
      if (path.endsWith(`/w/${organization.id}/ops/module_list`)) return jsonResponse({ outcome: 'ok', value: modules() })
      if (path.startsWith('/api/v1/projects?')) {
        return jsonResponse({ projects: [projectA, projectB].map((project) => ({ ...project, modulesOff: off ? ['projects'] : [] })) })
      }
      return standard(input, init)
    })
    window.history.replaceState({}, '', '/settings/workspace/features')
    const { container } = render(<App />)
    const tile = `[data-project="${projectAId}"]`
    await waitFor(() => expect(container.querySelector(tile)).toBeTruthy())
    fireEvent.click(await screen.findByRole('switch', { name: 'Projects' }))
    await waitFor(() => expect(container.querySelector(tile)).toBeNull())
  })

  it('turning off a feature with share links, or one others need, asks first and says what goes', async () => {
    const standard = installStandardApi()
    const sent: unknown[] = []
    const feature = (id: string, name: string, needs: string[] = []) => ({ id, name, description: '', switchable: true, on: true, switchedOn: true, needs })
    vi.stubGlobal('fetch', (input: RequestInfo | URL, init?: RequestInit) => {
      const path = String(input)
      if (path.endsWith(`/w/${organization.id}/ops/workspace_update`)) {
        sent.push(JSON.parse(String(init?.body)))
        return jsonResponse({ outcome: 'ok', value: { switched: {}, linksEnded: 2 } })
      }
      if (path.endsWith(`/w/${organization.id}/ops/module_list`)) {
        const modules = [feature('pages', 'Pages'), feature('collections', 'Collections'), feature('dashboards', 'Dashboards', ['collections']), feature('inbox', 'Inbox')]
        return jsonResponse({ outcome: 'ok', value: { modules, built: [] } })
      }
      return standard(input, init)
    })
    window.history.replaceState({}, '', '/settings/workspace/features')
    render(<App />)
    fireEvent.click(await screen.findByRole('switch', { name: 'Collections' }))
    expect(await screen.findByRole('dialog', { name: 'Turn off Collections?' })).toHaveTextContent('This also turns off Dashboards')
    fireEvent.click(screen.getByRole('button', { name: 'Cancel' }))
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull())
    fireEvent.click(screen.getByRole('switch', { name: 'Pages' }))
    expect(await screen.findByRole('dialog', { name: 'Turn off Pages?' })).toHaveTextContent('end now and stay ended')
    expect(sent).toEqual([])
    fireEvent.click(screen.getByRole('button', { name: 'Turn off Pages' }))
    await waitFor(() => expect(sent).toEqual([expect.objectContaining({ modules: { pages: false } })]))
    expect(await screen.findByText(/2 share links ended/)).toBeVisible()
  })

  it('turning Projects off for a role you hold takes its projects out of the sidebar', async () => {
    let off = false
    const standard = installStandardApi()
    const role = () => ({
      id: '019fb600-0000-7000-8000-0000000000c0',
      key: 'member',
      builtIn: true,
      baseRole: 'member',
      name: 'Member',
      description: '',
      permissions: [],
      agentLimit: null,
      defaults: {},
      modulesOff: off ? ['projects'] : [],
      isDefault: true,
      version: off ? 2 : 1,
      updatedAt: '2026-11-01T00:00:00Z',
      workspaceHolders: 0,
      projectHolders: 1,
      capabilities: { edit: true, editPermissions: false, remove: false, assign: true, invite: true },
    })
    vi.stubGlobal('fetch', (input: RequestInfo | URL, init?: RequestInit) => {
      const path = String(input)
      if (path.endsWith('/layout')) return jsonResponse({ effective: effectiveWith([]) })
      if (path.endsWith(`/w/${organization.id}/ops/role_list`)) {
        return jsonResponse({
          outcome: 'ok',
          value: { roles: [role()], modules: [], permissions: [], startingPoints: [], canManage: true, yourPermissions: [] },
        })
      }
      if (path.endsWith(`/w/${organization.id}/ops/role_update`)) {
        off = true
        return jsonResponse({ outcome: 'ok', value: role() })
      }
      // You hold Member in Agent Workspace: with Projects off for it, so is
      // that project for you.
      if (path.startsWith('/api/v1/projects?')) {
        return jsonResponse({
          projects: [projectA, projectB].map((project) => ({ ...project, modulesOff: off && project.id === projectAId ? ['projects'] : [] })),
        })
      }
      return standard(input, init)
    })
    window.history.replaceState({}, '', '/settings/workspace/roles')
    const { container } = render(<App />)
    const tile = `[data-project="${projectAId}"]`
    await waitFor(() => expect(container.querySelector(tile)).toBeTruthy())
    fireEvent.click(await screen.findByRole('button', { name: 'Edit' }))
    fireEvent.click(await screen.findByRole('checkbox', { name: 'Projects' }))
    fireEvent.click(screen.getByRole('button', { name: 'Save role' }))
    await waitFor(() => expect(container.querySelector(tile)).toBeNull())
  })

  it('turning a module off for a role you hold reaches a project you had open', async () => {
    let off = false
    const standard = installStandardApi()
    const role = () => ({
      id: '019fb600-0000-7000-8000-0000000000c1',
      key: 'member',
      builtIn: true,
      baseRole: 'member',
      name: 'Member',
      description: '',
      permissions: [],
      agentLimit: null,
      defaults: {},
      modulesOff: off ? ['pages'] : [],
      isDefault: true,
      version: off ? 2 : 1,
      updatedAt: '2026-11-01T00:00:00Z',
      workspaceHolders: 0,
      projectHolders: 1,
      capabilities: { edit: true, editPermissions: false, remove: false, assign: true, invite: true },
    })
    vi.stubGlobal('fetch', (input: RequestInfo | URL, init?: RequestInit) => {
      const path = String(input)
      // You hold Member in Agent Workspace, so its layout carries the role's modules.
      if (path.endsWith(`/projects/${projectAId}/layout`)) return jsonResponse({ effective: effectiveWith(off ? ['pages'] : []) })
      if (path.endsWith('/layout')) return jsonResponse({ effective: effectiveWith([]) })
      if (path.endsWith(`/w/${organization.id}/ops/role_list`)) {
        return jsonResponse({
          outcome: 'ok',
          value: { roles: [role()], modules: [], permissions: [], startingPoints: [], canManage: true, yourPermissions: [] },
        })
      }
      if (path.endsWith(`/w/${organization.id}/ops/role_update`)) {
        off = true
        return jsonResponse({ outcome: 'ok', value: role() })
      }
      return standard(input, init)
    })
    const go = (to: string) =>
      act(() => {
        window.history.pushState({}, '', to)
        window.dispatchEvent(new PopStateEvent('popstate'))
      })
    window.history.replaceState({}, '', `/projects/${projectAId}/pages`)
    render(<App />)
    expect(await screen.findByRole('heading', { level: 1, name: 'Pages' })).toBeVisible()
    go('/settings/workspace/roles')
    fireEvent.click(await screen.findByRole('button', { name: 'Edit' }))
    fireEvent.click(await screen.findByRole('checkbox', { name: 'Pages' }))
    fireEvent.click(screen.getByRole('button', { name: 'Save role' }))
    await waitFor(() => expect(screen.queryByRole('button', { name: 'Save role' })).toBeNull())
    go(`/projects/${projectAId}/pages`)
    expect(await screen.findByRole('heading', { name: 'Pages is turned off' })).toBeVisible()
  })

  it('account and workspace settings leave out pages of modules that are off', async () => {
    // The account's Webhooks page and the workspace's Runs and models page
    // (a project has a page of that name too, which follows the project).
    const webhooks = 'a[href="/settings/account/webhooks"]'
    const runs = 'a[href$="/settings/runs"]'
    withModulesOff([])
    window.history.replaceState({}, '', '/settings/account/profile')
    const first = render(<App />)
    await waitFor(() => expect(first.container.querySelector('a[href$="/settings/features"]')).toBeTruthy())
    unfoldSettings()
    await waitFor(() => {
      expect(first.container.querySelector(webhooks)).toBeTruthy()
      expect(first.container.querySelector(runs)).toBeTruthy()
    })
    first.unmount()
    withModulesOff(['agents', 'runs'])
    const second = render(<App />)
    expect(await screen.findByRole('link', { name: 'Profile' })).toBeVisible()
    await waitFor(() => expect(second.container.querySelector('a[href$="/settings/features"]')).toBeTruthy())
    unfoldSettings()
    await waitFor(() => {
      expect(second.container.querySelector(webhooks)).toBeNull()
      expect(second.container.querySelector(runs)).toBeNull()
    })
    // Search doesn't offer it either: Profile still matches, Webhooks doesn't.
    fireEvent.change(screen.getByRole('searchbox', { name: 'Search settings' }), { target: { value: 'webhooks' } })
    expect(second.container.querySelector('a.aw-settings__result[href="/settings/account/webhooks"]')).toBeNull()
    fireEvent.change(screen.getByRole('searchbox', { name: 'Search settings' }), { target: { value: 'profile' } })
    expect(await screen.findByRole('list', { name: 'Matching settings' })).toBeVisible()
    second.unmount()
    // And a link straight to it says Agents is turned off.
    window.history.replaceState({}, '', '/settings/account/webhooks')
    render(<App />)
    expect(await screen.findByRole('heading', { name: 'Agents is turned off' })).toBeVisible()
  })

  it('switching to a project where Projects is off keeps it out of the sidebar', async () => {
    // Projects on at Home, off in Beta.
    withModulesOff([], [], [projectBId])
    window.history.replaceState({}, '', '/w/-/home')
    const { container } = render(<App />)
    // Home's card for Beta, once the list has loaded.
    const beta = await waitFor(() => {
      const link = screen
        .getAllByRole('link', { name: /^Beta Project/ })
        .find((candidate) => candidate.classList.contains('aw-projectcard'))
      expect(link).toBeTruthy()
      return link as HTMLElement
    })
    // The project must never come back, not even until the list is next fetched.
    const tile = `[data-project="${projectBId}"]`
    let appeared = false
    const watch = new MutationObserver(() => {
      if (container.querySelector(tile)) appeared = true
    })
    watch.observe(container, { childList: true, subtree: true })
    fireEvent.click(beta)
    await waitFor(() => expect(window.location.pathname).toContain(projectBId))
    // Let the switch's answer land in the cached list.
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 50))
    })
    watch.disconnect()
    expect(appeared).toBe(false)
    expect(container.querySelector(tile)).toBeNull()
  })

  it('a link into an off module waits for the settings and never shows the page first', async () => {
    const layout = withLayoutLater()
    window.history.replaceState({}, '', `/projects/${projectAId}/pages`)
    render(<App />)
    // Give the app every chance to show the page while the settings load.
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 50))
    })
    expect(pagesPage()).toBeNull()
    expect(screen.queryByRole('heading', { name: 'Pages is turned off' })).toBeNull()
    await layout.answer(['pages'])
    expect(await screen.findByRole('heading', { name: 'Pages is turned off' })).toBeVisible()
    expect(pagesPage()).toBeNull()
    expect(window.location.pathname).toBe(`/w/mischa/s/${projectAId}/pages`)
  })

  it('a link into a module that is on waits, keeps the address, then shows the page', async () => {
    const layout = withLayoutLater()
    window.history.replaceState({}, '', `/projects/${projectAId}/pages`)
    render(<App />)
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 50))
    })
    expect(pagesPage()).toBeNull()
    await layout.answer([])
    expect(await screen.findByRole('heading', { level: 1, name: 'Pages' })).toBeVisible()
    expect(window.location.pathname).toBe(`/w/mischa/s/${projectAId}/pages`)
    expect(screen.queryByRole('heading', { name: 'Pages is turned off' })).toBeNull()
  })

  it('where the settings can’t load, the page shows, as before', async () => {
    const layout = withLayoutLater()
    window.history.replaceState({}, '', `/projects/${projectAId}/pages`)
    render(<App />)
    await layout.fail()
    expect(await screen.findByRole('heading', { level: 1, name: 'Pages' }, { timeout: 5000 })).toBeVisible()
  })

  it('a shortcut into a module waits for the settings, then follows them', async () => {
    const layout = withLayoutLater()
    window.history.replaceState({}, '', `/projects/${projectAId}`)
    render(<App />)
    const goPages = () => {
      fireEvent.keyDown(document, { key: 'g' })
      fireEvent.keyDown(document, { key: 'p' })
    }
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 50))
    })
    // While the settings load, G then P does nothing.
    goPages()
    expect(window.location.pathname).toBe(`/w/mischa/s/${projectAId}`)
    // With Pages off it still does nothing.
    await layout.answer(['pages'])
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 50))
    })
    goPages()
    expect(window.location.pathname).toBe(`/w/mischa/s/${projectAId}`)
  })

  it('a shortcut into a module that is on works once the settings say so', async () => {
    const layout = withLayoutLater()
    window.history.replaceState({}, '', `/projects/${projectAId}`)
    render(<App />)
    await layout.answer([])
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 50))
    })
    await waitFor(() => {
      fireEvent.keyDown(document, { key: 'g' })
      fireEvent.keyDown(document, { key: 'p' })
      expect(window.location.pathname).toBe(`/w/mischa/s/${projectAId}/pages`)
    })
  })

  // A whiteboard's address has no project in it: the board's own project, or
  // its own workspace, decides, not Home's.
  function withBoard(board: { projectId: string | null; organizationId: string }, offAt: string) {
    const standard = installStandardApi()
    vi.stubGlobal('fetch', (input: RequestInfo | URL, init?: RequestInit) => {
      const path = String(input)
      if (path.endsWith('/layout')) {
        return jsonResponse({ effective: effectiveWith(path.endsWith(`${offAt}/layout`) ? ['whiteboards'] : []) })
      }
      if (path.endsWith(`/api/v1/whiteboards/${boardId}`)) {
        return jsonResponse({ whiteboard: { id: boardId, title: 'Plans', deleted: false, ...board }, links: [], canEdit: true, revisions: [] })
      }
      return standard(input, init)
    })
  }
  const boardId = '019fb600-0000-7000-8000-0000000000b0'

  it('a project’s whiteboard follows that project’s modules, not Home’s', async () => {
    withBoard({ projectId: projectAId, organizationId: organization.id }, `/projects/${projectAId}`)
    window.history.replaceState({}, '', `/w/-/whiteboards/${boardId}`)
    render(<App />)
    expect(await screen.findByRole('heading', { name: 'Whiteboards is turned off' })).toBeVisible()
    expect(window.location.pathname).toBe(`/w/mischa/whiteboards/${boardId}`)
  })

  it('a whiteboard across another workspace follows that workspace’s modules', async () => {
    const other = '019fb600-0000-7000-8000-0000000000b1'
    withBoard({ projectId: null, organizationId: other }, `/organizations/${other}`)
    window.history.replaceState({}, '', `/w/-/whiteboards/${boardId}`)
    render(<App />)
    expect(await screen.findByRole('heading', { name: 'Whiteboards is turned off' })).toBeVisible()
  })
})
