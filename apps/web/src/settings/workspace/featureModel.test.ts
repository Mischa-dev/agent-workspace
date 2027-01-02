import { describe, expect, it } from 'vitest'

import { layoutShape } from '../../experience/registry'
import { alsoOff, alsoOn, canEndLinks, featureParts, hiddenByLayout, layoutShowing, layoutWithPart, type ModuleView } from './featureModel'

const module = (id: string, needs: string[] = [], on = true): ModuleView => ({ id, name: id, description: '', switchable: true, on, switchedOn: on, needs })

describe('features', () => {
  it('names everything that goes off with a feature, and nothing that is off already', () => {
    const modules = [module('projects'), module('collections', ['projects']), module('dashboards', ['collections']), module('sheets', ['projects'], false), module('inbox')]
    expect(alsoOff('projects', modules).map((entry) => entry.id)).toEqual(['collections', 'dashboards'])
    expect(alsoOff('inbox', modules)).toEqual([])
  })

  it('names everything off that a feature needs, also through another', () => {
    const modules = [module('projects', [], false), module('collections', ['projects'], false), module('dashboards', ['collections'], false), module('inbox', [], false)]
    expect(alsoOn('dashboards', modules).map((entry) => entry.id)).toEqual(['projects', 'collections'])
    expect(alsoOn('inbox', modules)).toEqual([])
    // Switched on already, and off only because Projects is.
    modules[1].switchedOn = true
    expect(alsoOn('dashboards', modules).map((entry) => entry.id)).toEqual(['projects'])
  })

  it('knows which features can have share links', () => {
    expect(canEndLinks(['projects', 'sheets'])).toBe(true)
    expect(canEndLinks(['inbox', 'runs'])).toBe(false)
  })

  it('hides one part and leaves the rest of what everyone saw', () => {
    const before = layoutShape(null, []).visible
    const after = layoutShape(layoutWithPart(null, [], 'area.milestones', false), []).visible
    expect([...before].filter((part) => !after.has(part))).toEqual(['area.milestones'])
    expect([...after].filter((part) => !before.has(part))).toEqual([])
  })

  it('keeps a layout’s words and built modules when a part changes', () => {
    const layout = { preset: 'personal_life', changes: { 'module.recipes': false }, words: { task: { one: 'chore', many: 'chores' } } }
    const next = layoutWithPart(layout as never, [], 'area.milestones', true)
    expect(next).toMatchObject({ preset: 'personal_life', words: layout.words, changes: { 'module.recipes': false } })
    expect(layoutShape(next, []).visible.has('area.milestones')).toBe(true)
  })

  it('turning a feature on shows its place where the layout hid it, and changes no layout otherwise', () => {
    expect(layoutShowing(['sheets'], null, [])).toBeNull()
    const hidden = layoutWithPart(null, [], 'area.sheets', false)
    expect(hiddenByLayout('sheets', layoutShape(hidden, []).visible)).toBe(true)
    expect(layoutShape(layoutShowing(['sheets'], hidden, []), []).visible.has('area.sheets')).toBe(true)
  })

  it('shows the places of several features in one layout', () => {
    const hidden = layoutWithPart(layoutWithPart(null, [], 'area.sheets', false), [], 'area.milestones', false)
    const both = layoutWithPart(hidden, [], 'area.collections', false)
    const visible = layoutShape(layoutShowing(['sheets', 'collections'], both, []), []).visible
    expect([visible.has('area.sheets'), visible.has('area.collections'), visible.has('area.milestones')]).toEqual([true, true, false])
  })

  it('lists a feature’s own place among its parts only while it is hidden', () => {
    const visible = layoutShape(null, []).visible
    expect(featureParts('tasks', visible).map((part) => part.id)).toContain('area.milestones')
    expect(featureParts('tasks', visible).map((part) => part.id)).not.toContain('area.tasks')
    visible.delete('area.tasks')
    expect(featureParts('tasks', visible).map((part) => part.id)).toContain('area.tasks')
  })
})
