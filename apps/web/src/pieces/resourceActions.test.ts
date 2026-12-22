import { describe, expect, it } from 'vitest'

import { resourceItem, resourceMenu } from './resourceActions'

const labels = (menu: ReturnType<typeof resourceMenu>) => menu.map((entry) => ('label' in entry ? entry.label : 'separator' in entry ? '—' : '?'))

describe('resource actions', () => {
  it('keeps one order and leaves no separator for an empty group', () => {
    const nothing = () => {}
    const menu = resourceMenu({
      end: [resourceItem.archive(nothing)],
      place: [resourceItem.copy(nothing), false, resourceItem.moveSpace(nothing)],
      about: [],
      link: [resourceItem.copyLink('page', 'p1')],
    })
    expect(labels(menu)).toEqual(['Copy link', '—', 'Make a copy', 'Move to another space', '—', 'Archive'])
    expect(labels(resourceMenu({ about: [null], out: [] }))).toEqual([])
  })
})
