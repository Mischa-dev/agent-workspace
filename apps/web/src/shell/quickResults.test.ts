import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { renderHook, waitFor } from '@testing-library/react'
import { createElement, type ReactNode } from 'react'
import { describe, expect, it, vi } from 'vitest'

import type { CommandItem } from '../ui'
import { filterCommands } from '../ui/commandModel'
import { stillFits, useQuickSearch, withResults, type QuickHit } from './quickResults'
import type { RecentPlace } from './recentPlaces'

const { callOp, here } = vi.hoisted(() => ({ callOp: vi.fn(), here: { workspace: 'one' } }))
vi.mock('../app/workspace', () => ({ useWorkspaceId: () => here.workspace }))
vi.mock('../api/ops', () => ({
  opQuery: (name: string, input: unknown, options: { workspaceId?: string }) => ({
    queryKey: ['op', options.workspaceId ?? null, name, input],
    queryFn: () => callOp(options.workspaceId, input),
  }),
}))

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

  it('finds a person by handle, a project by key and a channel by its written name', () => {
    const items = [
      { ...item(`u:${id(1)}`, 'People', 'Tamara Jones'), hint: '@tj' },
      { ...item(`pr:${id(2)}`, 'Projects', 'Launch'), hint: 'AWD' },
      item(`c:${id(3)}`, 'Channels', '#general'),
    ]
    for (const typed of ['@tj', 'tj', '@tamara']) expect(shown(typed, { items })).toEqual(['Results: Tamara Jones'])
    expect(shown('awd', { items })).toEqual(['Results: Launch'])
    for (const typed of ['#gen', 'general']) expect(shown(typed, { items })).toEqual(['Results: #general'])
  })

  it('keeps the last results as more is typed, and never another workspace’s or project’s', async () => {
    callOp.mockResolvedValueOnce({ hits: [hit(1, 'page', 'Private plan')] }).mockReturnValue(new Promise(() => undefined))
    const client = new QueryClient()
    const wrapper = ({ children }: { children: ReactNode }) => createElement(QueryClientProvider, { client }, children)
    const { rerender, result } = renderHook(({ q, space }: { q: string; space: string }) => useQuickSearch(q, space, true), {
      initialProps: { q: 'pla', space: 's1' },
      wrapper,
    })
    await waitFor(() => expect(result.current.data?.hits).toHaveLength(1))
    rerender({ q: 'plan', space: 's1' })
    expect(result.current.data?.hits).toHaveLength(1)
    rerender({ q: 'plan', space: 's2' })
    expect(result.current.data).toBeUndefined()
    here.workspace = 'two'
    rerender({ q: 'plan', space: 's1' })
    expect(result.current.data).toBeUndefined()
  })
})
