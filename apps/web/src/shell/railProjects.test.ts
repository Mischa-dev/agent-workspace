import { describe, expect, it } from 'vitest'

import type { Project } from '../projects/types'
import { projectsInside, railOrderAfterDrop, railOrderAfterStep, railOrderKeepingOthers, railProjects, topProjectId } from './railProjects'

function project(name: string, lastOpenedAt: string | null, pinned = false, railPosition: number | null = null): Project {
  return {
    id: name.toLowerCase(),
    organizationId: 'organization-a',
    key: name.slice(0, 3).toUpperCase(),
    name,
    archivedAt: null,
    role: 'owner',
    version: 1,
    attentionCount: 0,
    capabilities: { view: true, manage: true, archive: true, navigationWrite: true },
    navigation: {
      location: { kind: 'project_overview' },
      href: `/projects/${name.toLowerCase()}`,
      pinned,
      railPosition,
      lastOpenedAt,
      version: 1,
    },
  }
}

const names = (projects: Project[]) => projects.map((item) => item.name)

describe('sub-projects', () => {
  const site = project('Site', '2026-10-19T07:00:00Z')
  const launch = { ...project('Launch', '2026-10-19T09:00:00Z'), parentId: 'site' }
  const copy = { ...project('Copy', '2026-10-19T08:00:00Z'), parentId: 'launch' }
  const all = [site, launch, copy]

  it('gives a sub-project no tile of its own, and stands its top project in for it', () => {
    expect(names(railProjects(all, 'copy'))).toEqual(['Site'])
    expect(topProjectId(all, 'copy')).toBe('site')
    expect(names(projectsInside(all, 'site'))).toEqual(['Launch'])
  })

  it('shows a pinned sub-project, and one whose parent you cannot see', () => {
    const pinned = { ...launch, navigation: { ...launch.navigation, pinned: true } }
    expect(names(railProjects([site, pinned], null))).toEqual(['Launch', 'Site'])
    const orphan = { ...project('Orphan', null), parentId: 'hidden' }
    expect(names(railProjects([orphan], null))).toEqual(['Orphan'])
    expect(topProjectId([orphan], 'orphan')).toBe('orphan')
  })
})

describe('railProjects', () => {
  it('keeps recent tiles in name order, so opening one does not move the others', () => {
    const before = [project('Cedar', '2026-10-19T09:00:00Z'), project('Alder', '2026-10-19T08:00:00Z'), project('Birch', '2026-10-19T07:00:00Z')]
    expect(names(railProjects(before, null))).toEqual(['Alder', 'Birch', 'Cedar'])

    // Opening Birch makes it the most recent; the tiles stay where they were.
    const after = before.map((item) =>
      item.name === 'Birch' ? { ...item, navigation: { ...item.navigation, lastOpenedAt: '2026-10-19T10:00:00Z' } } : item,
    )
    expect(names(railProjects(after, 'birch'))).toEqual(['Alder', 'Birch', 'Cedar'])
  })

  it('puts pins first in their own order, then the eight most recent, then the open project', () => {
    const projects = [
      project('Zinc', '2026-10-19T01:00:00Z', true),
      project('Apple', '2026-10-18T01:00:00Z', true),
      project('Fig', '2026-10-19T06:00:00Z'),
      project('Elm', '2026-10-19T05:00:00Z'),
      project('Date', '2026-10-19T04:00:00Z'),
      project('Clove', '2026-10-19T03:00:00Z'),
      project('Basil', '2026-10-19T02:00:00Z'),
      project('Grape', '2026-10-18T03:00:00Z'),
      project('Hazel', '2026-10-18T02:00:00Z'),
      project('Iris', '2026-10-18T01:00:00Z'),
      project('Acorn', '2026-10-10T00:00:00Z'),
      project('Never', null),
    ]
    expect(names(railProjects(projects, null))).toEqual(['Zinc', 'Apple', 'Basil', 'Clove', 'Date', 'Elm', 'Fig', 'Grape', 'Hazel', 'Iris'])
    expect(names(railProjects(projects, 'never'))).toEqual(['Zinc', 'Apple', 'Basil', 'Clove', 'Date', 'Elm', 'Fig', 'Grape', 'Hazel', 'Iris', 'Never'])
  })

  it('puts dragged pins in their places, ahead of pins never placed', () => {
    const projects = [project('Zinc', null, true), project('Apple', null, true, 1), project('Mint', null, true, 0)]
    expect(names(railProjects(projects, null))).toEqual(['Mint', 'Apple', 'Zinc'])
  })
})

describe('reordering the rail', () => {
  const rail = [
    project('Alder', null, true, 0),
    project('Birch', null, true, 1),
    project('Cedar', null, true, 2),
    project('Elm', '2026-10-19T05:00:00Z'),
  ]

  it('drops a pin before or after another', () => {
    expect(railOrderAfterDrop(rail, 'cedar', { id: 'alder', after: false })).toEqual(['cedar', 'alder', 'birch'])
    expect(railOrderAfterDrop(rail, 'alder', { id: 'birch', after: true })).toEqual(['birch', 'alder', 'cedar'])
  })

  it('pins a recent project where it is dropped, and puts a pin dropped among the recent ones last', () => {
    expect(railOrderAfterDrop(rail, 'elm', { id: 'birch', after: false })).toEqual(['alder', 'elm', 'birch', 'cedar'])
    expect(railOrderAfterDrop(rail, 'alder', { id: 'elm', after: false })).toEqual(['birch', 'cedar', 'alder'])
  })

  it('saves nothing when a tile lands where it was', () => {
    expect(railOrderAfterDrop(rail, 'birch', { id: 'birch', after: true })).toBeNull()
    expect(railOrderAfterDrop(rail, 'birch', { id: 'alder', after: true })).toBeNull()
    expect(railOrderAfterDrop(rail, 'cedar', { id: 'elm', after: false })).toBeNull()
  })

  it('moves a pin one place with the keyboard, but not past the ends', () => {
    expect(railOrderAfterStep(rail, 'birch', -1)).toEqual(['birch', 'alder', 'cedar'])
    expect(railOrderAfterStep(rail, 'cedar', 1)).toBeNull()
    expect(railOrderAfterStep(rail, 'elm', -1)).toBeNull()
  })
})

describe('railOrderKeepingOthers', () => {
  it('keeps another workspace’s pins, in their order, when one workspace’s rail is reordered', () => {
    const elsewhere = (name: string, place: number) => ({ ...project(name, null, true, place), organizationId: 'organization-b' })
    const all = [project('Alder', null, true, 0), project('Birch', null, true, 1), elsewhere('Yew', 3), elsewhere('Oak', 2), project('Elm', null)]
    expect(railOrderKeepingOthers(['birch', 'alder'], all)).toEqual(['birch', 'alder', 'oak', 'yew'])
  })
})
