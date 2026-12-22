import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { describe, expect, it, vi } from 'vitest'

import { rememberPlace } from '../shell/recentPlaces'
import {
  installAppShellLifecycle,
  installStandardApi,
  jsonResponse,
  organization,
  projectA,
  projectAId,
  projectB,
  projectBId,
  user,
} from '../test/appHarness'
import { App } from './App'

// AWD-75: each entry point follows the modules of where it leads, there: a
// project's own page or action that project's, the rest Home's. Home and a
// project disagree in each test, both ways round.

function effectiveWith(modulesOff: string[]) {
  return { source: 'default', preset: null, hidden: [], layoutHidden: [], words: {}, lead: [], showingHidden: false, modulesOff }
}

type Scopes = {
  /** Off at Home (the workspace layout). */
  home: string[]
  /** Off in each project, in its layout and in the projects lists. */
  projects?: Record<string, string[]>
  /** Projects only search finds, beyond the first page of the list. */
  found?: Array<typeof projectA>
  /** Answers some requests first, such as a run or a task key. */
  extra?: (path: string, init?: RequestInit) => Promise<Response> | undefined
  /** Holds Home's layout (or with 'all', every layout) until the returned function is called. */
  homeLater?: boolean | 'all'
  /** Layouts fail instead, as when the settings can't load. */
  layoutsFail?: boolean
}

function withScopes({ home, projects = {}, found = [], extra, homeLater, layoutsFail }: Scopes) {
  const standard = installStandardApi()
  const off = (project: typeof projectA) => ({ ...project, modulesOff: projects[project.id] ?? [] })
  const waiting: Array<() => void> = []
  let released = !homeLater
  const layout = (modulesOff: string[], held: boolean) => {
    if (layoutsFail) return Promise.resolve(new Response('{"error":{"code":"unavailable"}}', { status: 503 }))
    if (released || !held) return jsonResponse({ effective: effectiveWith(modulesOff) })
    return new Promise<Response>((resolve) => waiting.push(() => void jsonResponse({ effective: effectiveWith(modulesOff) }).then(resolve)))
  }
  vi.stubGlobal('fetch', (input: RequestInfo | URL, init?: RequestInit) => {
    const path = String(input)
    const answered = extra?.(path, init)
    if (answered) return answered
    const project = /\/projects\/([^/]+)\/layout$/.exec(path)?.[1]
    if (project) return layout(projects[project] ?? [], homeLater === 'all')
    if (path.endsWith('/layout')) return layout(home, true)
    if (path.startsWith('/api/v1/projects?')) {
      const searched = new URLSearchParams(path.split('?')[1]).get('q')
      return jsonResponse({ projects: [projectA, projectB, ...(searched ? found : [])].map(off) })
    }
    for (const listed of [projectA, projectB]) {
      if (path.endsWith(`/projects/${listed.id}`)) return jsonResponse(off(listed))
    }
    return standard(input, init)
  })
  return async () => {
    released = true
    await act(async () => {
      for (const release of waiting.splice(0)) release()
    })
  }
}

/** A request for the run `runId`'s view. */
const asksFor = (path: string, init: RequestInit | undefined, runId: string) =>
  path.endsWith('/ops/run_detail_get') && String(init?.body ?? '').includes(runId)

const opAnswer = (value: unknown) => jsonResponse({ outcome: 'ok', value })

const settle = () =>
  act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 60))
  })

const turnedOff = (name: string) => screen.queryByRole('heading', { name: `${name} is turned off` })

describe('entry points follow the modules where they lead', () => {
  installAppShellLifecycle()

  const runId = '019fb600-0000-7000-8000-0000000000d0'
  const run = {
    id: runId,
    state: 'completed',
    organizationId: organization.id,
    projectId: projectAId,
    projectKey: 'AW',
    projectName: 'Agent Workspace',
    conversationId: null,
    threadName: null,
    taskId: null,
    taskKey: null,
    taskTitle: null,
    inputTokens: 0,
    outputTokens: 0,
    cachedInputTokens: 0,
    cost: null,
    currency: null,
    createdAt: '2026-11-01T00:00:00Z',
    startedAt: null,
    finishedAt: null,
    updatedAt: '2026-11-01T00:00:00Z',
  }

  it('a run follows its own project’s Runs, waiting for the run, not Home’s', async () => {
    // Runs on at Home, off in the run's project; the run answers late.
    let answer: (() => void) | null = null
    withScopes({
      home: [],
      projects: { [projectAId]: ['runs'] },
      extra: (path, init) =>
        asksFor(path, init, runId)
          ? new Promise<Response>((resolve) => (answer = () => void opAnswer(run).then(resolve)))
          : undefined,
    })
    window.history.replaceState({}, '', `/w/-/runs/${runId}`)
    const first = render(<App />)
    await settle()
    expect(turnedOff('Runs')).toBeNull()
    await act(async () => answer?.())
    expect(await screen.findByRole('heading', { name: 'Runs is turned off' })).toBeVisible()
    first.unmount()

    // Off at Home, on in the run's project: the run's page, not the turned-off one.
    withScopes({ home: ['runs'], extra: (path, init) => (asksFor(path, init, runId) ? opAnswer(run) : undefined) })
    render(<App />)
    await settle()
    await settle()
    expect(turnedOff('Runs')).toBeNull()
  })

  it('a run whose space has Runs off, refused by the server, shows the turned-off page', async () => {
    const refused = () =>
      jsonResponse(
        { outcome: 'permission_denied', code: 'module_off', message: 'Runs is off here.', details: { module: 'runs' } },
        403,
      )
    withScopes({ home: [], extra: (path, init) => (asksFor(path, init, runId) ? refused() : undefined) })
    window.history.replaceState({}, '', `/w/-/runs/${runId}`)
    render(<App />)
    expect(await screen.findByRole('heading', { name: 'Runs is turned off' })).toBeVisible()
    // The refusal doesn't say which switch turned it off, so no workspace switch is offered.
    expect(screen.queryByRole('link', { name: 'Turn modules on or off' })).toBeNull()
  })

  it('a task key leaves the decision to the task’s project', async () => {
    const references = (path: string) =>
      path.includes(`/projects/${projectAId}/work-item-references`)
        ? jsonResponse({ items: [{ id: 'item-7', key: 'AW-7', title: 'Ship it', statusCategory: 'started', href: `/projects/${projectAId}/work-items/item-7` }] })
        : undefined
    // Tasks off at Home, on in AW: the key opens the task's project.
    withScopes({ home: ['tasks'], extra: references })
    window.history.replaceState({}, '', '/AW-7')
    const first = render(<App />)
    await waitFor(() => expect(window.location.pathname).toBe(`/w/mischa/s/${projectAId}/tasks/item-7`))
    await settle()
    expect(turnedOff('Tasks')).toBeNull()
    first.unmount()

    // On at Home, off in AW: the project's page says so.
    withScopes({ home: [], projects: { [projectAId]: ['tasks'] }, extra: references })
    window.history.replaceState({}, '', '/AW-7')
    render(<App />)
    expect(await screen.findByRole('heading', { name: 'Tasks is turned off' })).toBeVisible()
    expect(window.location.pathname).toBe(`/w/mischa/s/${projectAId}/tasks/item-7`)
  })

  it('names the recipient list for people alone when Agents is off', async () => {
    withScopes({
      home: ['agents'],
      extra: (path) => path.startsWith('/api/v1/direct?') ? jsonResponse({
        projectId: 'direct',
        organizationId: organization.id,
        conversations: [],
        people: [{ id: 'reader', kind: 'human', displayName: 'Reader', handle: 'reader' }],
        capabilities: { startConversation: true, manageAgents: false },
      }) : undefined,
    })
    window.history.replaceState({}, '', '/w/-/messages/new')
    render(<App />)
    fireEvent.focus(await screen.findByRole('combobox', { name: 'To' }))
    const people = await screen.findByRole('listbox')
    expect(people).toHaveAccessibleName('People')
    expect(within(people).getByRole('option')).toHaveTextContent('Reader')
  })

  it('the command menu follows each entry’s own project, Home for the rest', async () => {
    const gamma = { ...projectB, id: '019fb600-0000-7000-8000-0000000000e1', key: 'GAMMA', name: 'Gamma Project' }
    const delta = { ...projectB, id: '019fb600-0000-7000-8000-0000000000e2', key: 'DELTA', name: 'Delta Project' }
    // Pages off in AW, the project you're in; on at Home and in Beta. Tasks
    // off in Beta. Projects off in Gamma, which only search finds.
    withScopes({
      home: [],
      projects: { [projectAId]: ['pages'], [projectBId]: ['tasks'], [gamma.id]: ['projects'] },
      found: [gamma, delta],
    })
    rememberPlace(user.actorId, { path: `/projects/${projectBId}/pages`, title: 'Beta pages', at: Date.now() })
    rememberPlace(user.actorId, { path: `/projects/${projectAId}/pages`, title: 'AW pages', at: Date.now() })
    rememberPlace(user.actorId, { path: `/projects/${projectBId}/work-items`, title: 'Beta tasks', at: Date.now() })
    window.history.replaceState({}, '', `/projects/${projectAId}`)
    render(<App />)
    fireEvent.click(await screen.findByRole('button', { name: 'Search and commands' }))
    const menu = await screen.findByRole('dialog')
    // Recent places follow their own project: Beta's Pages show, AW's and Beta's Tasks don't.
    expect(await within(menu).findByRole('option', { name: /Beta pages/ })).toBeVisible()
    expect(within(menu).queryByRole('option', { name: /AW pages/ })).toBeNull()
    expect(within(menu).queryByRole('option', { name: /Beta tasks/ })).toBeNull()
    const search = screen.getByRole('combobox', { name: 'Command menu' })
    // Creating a task: in AW (on there), not in Beta (off there).
    fireEvent.change(search, { target: { value: 'create task' } })
    expect(await within(menu).findByRole('option', { name: /^Create task(?! in)/ })).toBeVisible()
    expect(within(menu).queryByRole('option', { name: /Create task in Beta Project/ })).toBeNull()
    // AW's own Pages entry is off; Home's Inbox is on.
    fireEvent.change(search, { target: { value: 'pages' } })
    await settle()
    expect(within(menu).queryByRole('option', { name: /^Pages/ })).toBeNull()
    fireEvent.change(search, { target: { value: 'inbox' } })
    expect(await within(menu).findByRole('option', { name: /^Inbox/ })).toBeVisible()
    // A project search finds: Delta shows, Gamma (Projects off there) doesn't.
    fireEvent.change(search, { target: { value: 'project' } })
    expect(await within(menu).findByRole('option', { name: /Delta Project/ })).toBeVisible()
    expect(within(menu).queryByRole('option', { name: /Gamma Project/ })).toBeNull()
  })

  it('the command menu holds Home’s entries back while Home’s settings load', async () => {
    const release = withScopes({ home: [], homeLater: true })
    window.history.replaceState({}, '', `/projects/${projectAId}`)
    render(<App />)
    fireEvent.click(await screen.findByRole('button', { name: 'Search and commands' }))
    const menu = await screen.findByRole('dialog')
    fireEvent.change(screen.getByRole('combobox', { name: 'Command menu' }), { target: { value: 'inbox' } })
    await settle()
    expect(within(menu).queryByRole('option', { name: /^Inbox/ })).toBeNull()
    await release()
    expect(await within(menu).findByRole('option', { name: /^Inbox/ })).toBeVisible()
  })

  const press = (...keys: string[]) => {
    for (const key of keys) fireEvent.keyDown(document, { key })
  }

  it('shortcuts and their sheet agree: project keys follow the project, the rest Home', async () => {
    // Tasks on in AW, off at Home: G T opens AW's tasks; G W (My work) does nothing.
    withScopes({ home: ['tasks'] })
    window.history.replaceState({}, '', `/projects/${projectAId}`)
    const first = render(<App />)
    await settle()
    await waitFor(() => {
      press('g', 't')
      expect(window.location.pathname).toBe(`/w/mischa/s/${projectAId}/tasks`)
    })
    press('g', 'w')
    await settle()
    expect(window.location.pathname).not.toBe('/w/mischa/my-work')
    press('?')
    const sheet = await screen.findByRole('dialog', { name: 'Keyboard shortcuts' })
    expect(sheet.querySelector('dd[aria-label="G then T"]')).toBeTruthy()
    expect(sheet.querySelector('dd[aria-label="G then W"]')).toBeNull()
    first.unmount()

    // Off in AW, on at Home: the other way round.
    withScopes({ home: [], projects: { [projectAId]: ['tasks'] } })
    window.history.replaceState({}, '', `/projects/${projectAId}`)
    render(<App />)
    await settle()
    await waitFor(() => {
      press('g', 'w')
      expect(window.location.pathname).toBe('/w/mischa/my-work')
    })
    window.history.pushState({}, '', `/projects/${projectAId}`)
    await act(async () => window.dispatchEvent(new PopStateEvent('popstate')))
    await settle()
    press('g', 't')
    await settle()
    expect(window.location.pathname).toBe(`/w/mischa/s/${projectAId}`)
    press('?')
    const again = await screen.findByRole('dialog', { name: 'Keyboard shortcuts' })
    expect(again.querySelector('dd[aria-label="G then W"]')).toBeTruthy()
    expect(again.querySelector('dd[aria-label="G then T"]')).toBeNull()
  })

  const go = (to: string) =>
    act(async () => {
      window.history.pushState({}, '', to)
      window.dispatchEvent(new PopStateEvent('popstate'))
    })

  const openMenu = async () => {
    fireEvent.click(await screen.findByRole('button', { name: 'Search and commands' }))
    return screen.findByRole('dialog')
  }

  it('recent runs and boards follow their own project, from their pages; an unknown one is left to its page', async () => {
    const runAw = '019fb600-0000-7000-8000-0000000000d1'
    const unknownRun = '019fb600-0000-7000-8000-0000000000d2'
    const boardAw = '019fb600-0000-7000-8000-0000000000f1'
    const boardHome = '019fb600-0000-7000-8000-0000000000f2'
    const board = (id: string, projectId: string | null) => ({
      whiteboard: { id, projectId, organizationId: organization.id, title: 'Plans', deleted: false },
      links: [],
      canEdit: true,
      revisions: [],
    })
    // Runs and Whiteboards off at Home, on in AW.
    withScopes({
      home: ['runs', 'whiteboards'],
      extra: (path, init) => {
        if (asksFor(path, init, runAw)) return opAnswer({ ...run, id: runAw })
        if (path.endsWith(`/whiteboards/${boardAw}`)) return jsonResponse(board(boardAw, projectAId))
        if (path.endsWith(`/whiteboards/${boardHome}`)) return jsonResponse(board(boardHome, null))
        return undefined
      },
    })
    // Their pages, opened earlier, know where they are.
    window.history.replaceState({}, '', `/w/-/runs/${runAw}`)
    render(<App />)
    await settle()
    await go(`/w/-/whiteboards/${boardAw}`)
    await settle()
    await go(`/w/-/whiteboards/${boardHome}`)
    expect(await screen.findByRole('heading', { name: 'Whiteboards is turned off' })).toBeVisible()
    await go(`/projects/${projectAId}`)
    await settle()
    rememberPlace(user.actorId, { path: `/runs/${runAw}`, title: 'AW run', at: Date.now() })
    rememberPlace(user.actorId, { path: `/runs/${unknownRun}`, title: 'Unknown run', at: Date.now() })
    rememberPlace(user.actorId, { path: `/whiteboards/${boardAw}`, title: 'AW board', at: Date.now() })
    rememberPlace(user.actorId, { path: `/whiteboards/${boardHome}`, title: 'Home board', at: Date.now() })
    const menu = await openMenu()
    expect(await within(menu).findByRole('option', { name: /AW run/ })).toBeVisible()
    expect(within(menu).getByRole('option', { name: /Unknown run/ })).toBeVisible()
    expect(within(menu).getByRole('option', { name: /AW board/ })).toBeVisible()
    expect(within(menu).queryByRole('option', { name: /Home board/ })).toBeNull()
  })

  it('the menu’s slash entries lead to Later, so they follow Home’s Inbox, not the project’s', async () => {
    // Inbox off in AW, on at Home: listed.
    withScopes({ home: [], projects: { [projectAId]: ['inbox'] } })
    window.history.replaceState({}, '', `/projects/${projectAId}`)
    const first = render(<App />)
    let menu = await openMenu()
    fireEvent.change(screen.getByRole('combobox', { name: 'Command menu' }), { target: { value: 'reminder' } })
    expect(await within(menu).findByRole('option', { name: /Set a reminder for yourself/ })).toBeVisible()
    first.unmount()
    // On in AW, off at Home: not listed.
    withScopes({ home: ['inbox'] })
    window.history.replaceState({}, '', `/projects/${projectAId}`)
    render(<App />)
    menu = await openMenu()
    fireEvent.change(screen.getByRole('combobox', { name: 'Command menu' }), { target: { value: 'reminder' } })
    await settle()
    expect(within(menu).queryByRole('option', { name: /Set a reminder for yourself/ })).toBeNull()
  })

  /** Watches for a page titled `name`; the returned function stops and says whether it ever showed. */
  const watchFor = (name: string) => {
    let seen = false
    const watch = new MutationObserver(() => {
      if (screen.queryByRole('heading', { level: 1, name })) seen = true
    })
    watch.observe(document.body, { childList: true, subtree: true })
    return () => {
      watch.disconnect()
      return seen
    }
  }

  it('a settings page of a module that’s off never shows while the settings load', async () => {
    const cases: Array<[path: string, title: string, module: string, home: string[], projects: Record<string, string[]>]> = [
      ['/settings/account/webhooks', 'Webhooks', 'Agents', ['agents'], {}],
      ['/settings/workspace/runs', 'Runs and models', 'Runs', ['runs'], {}],
      [`/settings/projects/${projectAId}/runs`, 'Runs and models', 'Runs', [], { [projectAId]: ['runs'] }],
    ]
    for (const [path, title, module, home, projects] of cases) {
      const release = withScopes({ home, projects, homeLater: 'all' })
      window.history.replaceState({}, '', path)
      const shown = watchFor(title)
      const view = render(<App />)
      await settle()
      expect(turnedOff(module)).toBeNull()
      await release()
      expect(await screen.findByRole('heading', { name: `${module} is turned off` })).toBeVisible()
      expect(shown()).toBe(false)
      view.unmount()
    }
  })

  it('where the settings can’t load, a settings page shows, as before', async () => {
    withScopes({ home: ['agents'], layoutsFail: true })
    window.history.replaceState({}, '', '/settings/account/webhooks')
    render(<App />)
    expect(await screen.findByRole('heading', { level: 1, name: 'Webhooks' }, { timeout: 5000 })).toBeVisible()
  })
})
