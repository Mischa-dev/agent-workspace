/// <reference types="node" />
import { readFileSync, readdirSync, statSync } from 'node:fs'
import { join, relative } from 'node:path'

import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { cleanup, render, screen } from '@testing-library/react'
import type { ReactNode } from 'react'
import { MemoryRouter } from 'react-router-dom'
import { afterEach, describe, expect, it, vi } from 'vitest'

import { queryKeys } from '../api/queryKeys'
import type { Project } from '../projects/types'
import { PlaceTabs } from '../shell/PlaceTabs'
import { ProjectPlaces } from '../shell/ProjectPlaces'
import { MemoryTabs, WorkTabs } from '../shell/ProjectTabs'
import { authenticatedSession, organization } from '../test/appHarness'
import { OFF_BY_DEFAULT, OWN_WORDS, experienceFrom, layoutKeys, normalizeEffective, type EffectiveLayout } from './layout'
import { NOUN_IDS, PART_IDS } from './parts'
import { REGISTRY, keepModuleChanges, layoutFrom, layoutShowsModule, modulePart, moduleSwitches, presetShape, withModuleSwitches, type SavedPreset } from './registry'

// Keeps layouts (AWD-66) whole as the app grows: the ids the code names
// match registry.json, presets name only real parts, and every row of a
// project's sidebar and every tab goes away when the layout hides its part,
// so a new one can't be added without registering it.

const projectId = '019fb600-0000-7000-8000-000000000001'
const channelId = '019fb600-0000-7000-8000-000000000002'

const project: Project = {
  id: projectId,
  organizationId: organization.id,
  key: 'AW',
  name: 'Agent Workspace',
  archivedAt: null,
  role: 'owner',
  version: 1,
  attentionCount: 0,
  capabilities: { view: true, manage: true, archive: true, navigationWrite: true },
  navigation: {
    location: { kind: 'project_overview' },
    href: `/projects/${projectId}`,
    pinned: false,
    lastOpenedAt: '2026-10-28T08:00:00Z',
    version: 1,
  },
}

const sidebarData = {
  projectId,
  channels: [
    {
      id: channelId,
      name: 'General',
      archivedAt: null,
      highestSequence: 1,
      highestSeenSequence: 1,
      unread: false,
      threads: [
        {
          id: '019fb600-0000-7000-8000-000000000010',
          parentChannelId: channelId,
          originMessageId: null,
          name: 'Plans for the week',
          archivedAt: null,
          parentArchivedAt: null,
          highestSequence: 1,
          highestSeenSequence: 1,
          attention: { kind: 'settled', label: 'Seen' },
        },
      ],
      hasMoreThreads: true,
    },
  ],
  capabilities: { createChannel: true },
}

function layout(hidden: readonly string[]): { effective: EffectiveLayout } {
  return { effective: { source: 'project', preset: null, hidden: [...hidden], layoutHidden: [...hidden], words: {}, lead: [], showingHidden: false, modulesOff: [] } }
}

function renderWith(hidden: readonly string[], children: ReactNode, answers: Record<string, unknown> = {}, at = `/projects/${projectId}`) {
  const answer = (address: string) => {
    if (address.includes('/conversation-sidebar')) return sidebarData
    const found = Object.entries(answers).find(([path]) => address.includes(path))
    return found ? found[1] : {}
  }
  vi.stubGlobal(
    'fetch',
    vi.fn((input: RequestInfo | URL) =>
      Promise.resolve(
        new Response(JSON.stringify(answer(String(input))), {
          headers: { 'content-type': 'application/json' },
        }),
      ),
    ),
  )
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  queryClient.setQueryData(queryKeys.session, authenticatedSession)
  queryClient.setQueryData(layoutKeys.project(projectId), layout(hidden))
  queryClient.setQueryData(layoutKeys.workspace(organization.id), layout(hidden))
  return render(
    <QueryClientProvider client={queryClient}>
      <MemoryRouter initialEntries={[at]}>{children}</MemoryRouter>
    </QueryClientProvider>,
  )
}

const linkNames = () => screen.queryAllByRole('link').map((link) => link.textContent?.trim() ?? '')

afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

describe('layout registry', () => {
  it('keeps what is off by default away until a layout turns it on', () => {
    expect(REGISTRY.parts.filter((part) => !part.default).map((part) => part.id)).toEqual([...OFF_BY_DEFAULT])
    for (const part of OFF_BY_DEFAULT) {
      expect(experienceFrom(null).shows(part)).toBe(false)
      expect(experienceFrom(layout([]).effective).shows(part)).toBe(true)
    }
    expect(experienceFrom(null).shows('home.handover')).toBe(true)
  })

  it('names the same parts and nouns as the code', () => {
    expect(REGISTRY.parts.map((part) => part.id)).toEqual([...PART_IDS])
    expect(REGISTRY.nouns.map((noun) => noun.id)).toEqual([...NOUN_IDS])
    for (const noun of REGISTRY.nouns) expect(OWN_WORDS[noun.id]).toEqual({ one: noun.one, many: noun.many })
    const groups = new Set(REGISTRY.groups.map((group) => group.id))
    for (const part of REGISTRY.parts) {
      expect(groups.has(part.group), `${part.id} is in group ${part.group}, which isn't listed`).toBe(true)
      expect(part.label && part.description, `${part.id} needs a label and a one-line description`).toBeTruthy()
    }
  })

  it('has at least 15 presets, each naming only parts and nouns that exist', () => {
    expect(REGISTRY.presets.length).toBeGreaterThanOrEqual(15)
    expect(new Set(REGISTRY.presets.map((preset) => preset.id)).size).toBe(REGISTRY.presets.length)
    const parts = new Set<string>(PART_IDS)
    const nouns = new Set<string>(NOUN_IDS)
    for (const preset of REGISTRY.presets) {
      expect(Boolean(preset.only) !== Boolean(preset.hide), `${preset.id} lists parts to show (only) or to hide (hide), not both`).toBe(true)
      for (const part of [...(preset.only ?? []), ...(preset.hide ?? []), ...(preset.lead ?? [])]) {
        expect(parts.has(part), `${preset.id} names ${part}, which isn't a part`).toBe(true)
      }
      for (const noun of Object.keys(preset.words ?? {})) expect(nouns.has(noun), `${preset.id} renames ${noun}`).toBe(true)
      expect(preset.name && preset.description && preset.tone, `${preset.id} needs a name, a description and a tone`).toBeTruthy()
    }
  })

  it('shows no part in a preset without an area it lives in', () => {
    // A sheet's charts are nowhere to be seen in a layout with neither Sheets
    // nor Docs; a preset that lists them anyway offers a switch that does
    // nothing. `within` names the areas a part lives in (any one will do).
    const parts = new Set<string>(PART_IDS)
    const housed = REGISTRY.parts.filter((part) => part.within)
    expect(housed.length).toBeGreaterThan(0)
    for (const part of housed) {
      expect(part.group, `${part.id} is an area itself`).not.toBe('areas')
      for (const area of part.within ?? []) {
        expect(parts.has(area) && area.startsWith('area.'), `${part.id} lives in ${area}, which isn't an area`).toBe(true)
      }
    }
    for (const preset of REGISTRY.presets) {
      const shape = presetShape(preset.id, [])
      expect(shape, preset.id).not.toBeNull()
      for (const part of housed) {
        if (!shape?.visible.has(part.id)) continue
        expect(
          part.within?.some((area) => shape.visible.has(area)),
          `${preset.id} shows ${part.id} but none of ${part.within?.join(', ')}`,
        ).toBe(true)
      }
    }
  })

  it('hides every row of a project’s sidebar whose part is hidden', async () => {
    const view = renderWith([], <ProjectPlaces onNavigate={vi.fn()} project={project} />)
    await screen.findByText('Plans for the week')
    expect(linkNames()).toEqual(expect.arrayContaining(['Tasks', 'Docs', 'General', 'Plans for the week, Seen', 'All threads']))
    view.unmount()

    renderWith(PART_IDS, <ProjectPlaces onNavigate={vi.fn()} project={project} />)
    await new Promise((resolve) => window.setTimeout(resolve, 50))
    // Anything here is a row added without a part: register it in
    // registry.json and gate it with useProjectExperience(...).shows(part).
    expect(linkNames()).toEqual([])
  })

  it('shows a built module’s sidebar entries in their space, and hides them with the module’s part', async () => {
    const builtModule = {
      id: '019fb600-0000-7000-8000-000000000020',
      key: 'local.crm',
      name: 'CRM',
      description: '',
      on: true,
      parts: 2,
      // A workspace-wide module: each entry shows in the space it points into.
      spaceId: null,
      nav: [
        { id: '019fb600-0000-7000-8000-000000000021', label: 'Leads', icon: 'table', target: { kind: 'collection', collection: '019fb600-0000-7000-8000-000000000022' }, spaceId: projectId },
        // In another space: shown there, not here.
        { id: '019fb600-0000-7000-8000-000000000023', label: 'Elsewhere', icon: null, target: { kind: 'page', page: '019fb600-0000-7000-8000-000000000024' }, spaceId: channelId },
      ],
    }
    const answers = { '/ops/module_list': { outcome: 'ok', value: { built: [builtModule], modules: [], workspaceId: organization.id } } }
    const view = renderWith([], <ProjectPlaces onNavigate={vi.fn()} project={project} />, answers)
    const leads = await screen.findByRole('link', { name: 'Leads' })
    expect(leads.getAttribute('href')).toContain('/collections/019fb600-0000-7000-8000-000000000022')
    expect(linkNames()).not.toContain('Elsewhere')
    view.unmount()

    renderWith(['module.crm'], <ProjectPlaces onNavigate={vi.fn()} project={project} />, answers)
    await screen.findByText('Plans for the week')
    await new Promise((resolve) => window.setTimeout(resolve, 50))
    expect(linkNames()).not.toContain('Leads')
  })

  it('draws connected apps’ tabs only once the layout says they’re on', async () => {
    expect(REGISTRY.parts.find((part) => part.id === 'workspace.app_panels')?.default).toBe(false)
    const panels = [{ moduleId: 'app-1', moduleKey: 'me.desk', panel: 'now', slot: 'space.tab', title: 'Desk now', part: 'panel.me.desk.now' }]
    const answers = { '/ops/module_panel_list': { outcome: 'ok', value: { panels } } }
    const view = renderWith([], <ProjectPlaces onNavigate={vi.fn()} project={project} />, answers)
    expect((await screen.findByRole('link', { name: 'Desk now' })).getAttribute('href')).toMatch(/\/apps\/app-1\/now$/)
    view.unmount()

    renderWith(['workspace.app_panels'], <ProjectPlaces onNavigate={vi.fn()} project={project} />, answers)
    await screen.findByText('Plans for the week')
    await new Promise((resolve) => window.setTimeout(resolve, 50))
    expect(linkNames()).not.toContain('Desk now')
    // Nothing is asked for while they're off.
    expect(vi.mocked(fetch).mock.calls.some(([address]) => String(address).includes('module_panel_list'))).toBe(false)
  })

  it('reads built modules’ hidden parts from the server, and keeps them through a layout save', () => {
    const effective = normalizeEffective({ hidden: ['area.pages'], hiddenModules: ['module.crm'] })
    expect(effective.hidden).toEqual(['area.pages', 'module.crm'])

    // The editor has no switch for a built module yet: saving anything else keeps the stored one.
    const stored = { preset: 'software_team', changes: { 'module.crm': false } } as Parameters<typeof keepModuleChanges>[1]
    const edited = layoutFrom('software_team', new Set(), {}, [])
    expect(keepModuleChanges(edited, stored).changes).toMatchObject({ 'module.crm': false })
    expect(keepModuleChanges(edited, null)).toEqual(edited)
  })

  it('keeps built modules’ switches both ways, over what a saved preset says', () => {
    const stored = { preset: 'software_team', changes: { 'module.crm': false, 'module.desk': true } } as Parameters<typeof keepModuleChanges>[1]
    expect(moduleSwitches(stored?.changes)).toEqual({ 'module.crm': false, 'module.desk': true })
    const edited = layoutFrom('software_team', new Set(), {}, [])
    expect(keepModuleChanges(edited, stored).changes).toMatchObject({ 'module.crm': false, 'module.desk': true })
    expect(withModuleSwitches(edited, { [modulePart('local.hiring')]: false }).changes).toMatchObject({ 'module.hiring': false })
    expect(withModuleSwitches(edited, {})).toEqual(edited)

    // A saved preset that hides a module: the layout's own switch turns it back on.
    const saved = [{ id: 'quiet', name: 'Quiet', description: '', base: 'software_team', changes: { 'module.crm': false }, words: {}, version: 1, removed: false }] as unknown as SavedPreset[]
    expect(layoutShowsModule({ preset: 'quiet' }, saved, modulePart('local.crm'))).toBe(false)
    expect(layoutShowsModule({ preset: 'quiet', changes: { 'module.crm': true } } as Parameters<typeof layoutShowsModule>[0], saved, modulePart('local.crm'))).toBe(true)
    expect(layoutShowsModule({ preset: 'software_team' }, saved, modulePart('local.crm'))).toBe(true)
  })

  it('hides every tab whose part is hidden, and the tab bar once one tab is left', () => {
    const view = renderWith([], <WorkTabs current="items" projectId={projectId} />)
    expect(linkNames()).toEqual(['Tasks', 'Milestones', 'Timeline', 'Planning'])
    view.unmount()
    const pages = renderWith([], <MemoryTabs current="pages" projectId={projectId} />)
    expect(linkNames()).toEqual(['Pages', 'Decisions'])
    pages.unmount()

    renderWith(PART_IDS, <WorkTabs current="items" projectId={projectId} />)
    expect(linkNames()).toEqual([])
  })

  it('hides the pages under a place that the workspace layout hides', () => {
    const tabs = (at: string, hidden: readonly string[]) => {
      const view = renderWith(hidden, <PlaceTabs />, {}, at)
      const names = linkNames()
      view.unmount()
      return names
    }
    expect(tabs('/home', [])).toEqual(['Overview', 'Inbox', 'Later', 'Private notes'])
    expect(tabs('/messages', [])).toEqual(['All chats', 'Threads'])
    expect(tabs('/my-work', [])).toEqual(['My tasks', 'Initiatives'])
    expect(tabs('/docs', [])).toEqual(['All docs', 'Pages', 'Whiteboards'])
    expect(tabs('/messages/agents', [])).toEqual(['All agents', 'Assistant', 'Standing jobs', 'Runs'])
    // The inbox is where everything that needs you starts, so it always shows.
    expect(tabs('/home', PART_IDS)).toEqual(['Overview', 'Inbox'])
    for (const at of ['/messages', '/my-work', '/docs', '/messages/agents']) expect(tabs(at, PART_IDS)).toEqual([])
  })

  it('knows every sidebar and tab bar in the app', () => {
    const src = join(process.cwd(), 'src')
    const files = (dir: string): string[] =>
      readdirSync(dir).flatMap((name) => {
        const path = join(dir, name)
        if (statSync(path).isDirectory()) return files(path)
        return name.endsWith('.tsx') && !name.includes('.test.') ? [path] : []
      })
    const users = files(src)
      .filter((path) => /<(?:SidebarLink|PageTabs)\b/.test(readFileSync(path, 'utf8')))
      .map((path) => relative(src, path).split('\\').join('/'))
      .sort()
    // Checked above, or outside layouts: Messages (direct conversations)
    // belongs to no project or workspace layout, and a collection's tabs are
    // its own saved views, made by people, not parts of the app. A new
    // sidebar or tab bar takes part in layouts: gate its entries on parts,
    // test it here, and add it to this list. Your own sidebar sections
    // show only where a sidebar above shows talk.sidebar_sections; an
    // agent's home and pinned agents only where it shows talk.agent_homes.
    expect(users).toEqual([
      'agent-home/SidebarAgentHomes.tsx',
      'collections/CollectionPage.tsx',
      'conversations/SidebarSections.tsx',
      'shell/BuiltModuleRows.tsx',
      'shell/ModulePanelRows.tsx',
      'shell/PlaceTabs.tsx',
      'shell/ProjectPlaces.tsx',
      'shell/ProjectTabs.tsx',
      'shell/ProjectTree.tsx',
      'shell/ProjectsInside.tsx',
      'shell/Sidebar.tsx',
      'shell/SidebarChats.tsx',
    ])
  })
})
