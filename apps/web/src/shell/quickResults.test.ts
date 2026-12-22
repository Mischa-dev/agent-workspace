import { describe, expect, it } from 'vitest'

import type { CommandItem } from '../ui'
import { filterCommands } from '../ui/commandModel'
import { stillFits, withResults, type QuickHit } from './quickResults'
import type { RecentPlace } from './recentPlaces'

const id = (n: number) => `019fb600-0000-7000-8000-${String(n).padStart(12, '0')}`
const hit = (n: number, kind: string, title: string, more: Partial<QuickHit> = {}): QuickHit => ({ kind, id: id(n), title, path: `/w/-/x/${id(n)}`, ...more })
const item = (itemId: string, group: string, label: string): CommandItem => ({ id: itemId, group, label, onSelect: () => undefined })

/** The window's list for `typed`, as `Group: label`. */
function shown(typed: string, given: { hits?: QuickHit[]; items?: CommandItem[]; places?: RecentPlace[] }) {
  const items = withResults({ hits: given.hits ?? [], items: given.items ?? [], open: () => undefined, places: given.places ?? [], typed })
  return filterCommands(items, typed).map((entry) => `${entry.group}: ${entry.label}`)
}

describe('quick search results', () => {
  it('leads with the places used most, lists each thing once, and keeps commands below', () => {
    const now = Date.now()
    const places = [
      { path: `/projects/p/pages/${id(1)}`, title: 'Deploy log', at: now, weight: 1 },
      { path: `/projects/p/pages/${id(2)}`, title: 'Deploy steps', at: now - 86_400_000, weight: 9 },
    ]
    expect(
      shown('deploy', {
        hits: [hit(3, 'task', 'Deploy the site'), hit(2, 'page', 'Deploy steps', { snippet: 'How to **deploy**' }), hit(4, 'message', 'Mara in #general')],
        items: [
          item(`r:${places[0].path}`, 'Recent', 'Deploy log'),
          item(`r:${places[1].path}`, 'Recent', 'Deploy steps'),
          item(`c:${id(5)}`, 'Channels', '#general'),
          item('a:x', 'Actions', 'Watch a deploy'),
        ],
        places,
      }),
    ).toEqual(['Results: Deploy steps', 'Results: Deploy log', 'Results: Deploy the site', 'Results: Mara in #general', 'Actions: Watch a deploy'])
  })

  it('tells a project from a list inside it', () => {
    const items = [item(`r:/projects/${id(1)}/pages`, 'Recent', 'Beta pages'), item(`pr:${id(1)}`, 'Projects', 'Beta')]
    expect(shown('beta', { items })).toEqual(['Results: Beta', 'Results: Beta pages'])
  })

  it('puts a command first when it is what was typed, unless a result is called exactly that', () => {
    const items = [item('g:settings', 'Go to', 'Settings')]
    expect(shown('settings', { hits: [hit(1, 'page', 'Notes on settings')], items })[0]).toBe('Go to: Settings')
    expect(shown('settings', { hits: [hit(1, 'page', 'Settings')], items })[0]).toBe('Results: Settings')
  })

  it('shows someone you have a DM with as that DM', () => {
    const items = [item(`d:${id(1)}`, 'Messages', 'Mara'), item(`u:${id(2)}`, 'People', 'Mara')]
    expect(shown('mara', { hits: [hit(1, 'dm', 'Mara', { accountId: id(2) })], items })).toEqual(['Results: Mara'])
  })

  it('keeps an earlier answer only where it fits what is typed now', () => {
    const page = { title: 'Release notes', detail: 'Launch', snippet: 'when we **deploy** on Friday' }
    expect(stillFits(page, 'deploy fri')).toBe(true)
    expect(stillFits(page, 'deploy monday')).toBe(false)
  })
})
