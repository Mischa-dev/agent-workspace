import { act, render, screen, waitFor, within } from '@testing-library/react'
import { describe, expect, it, vi } from 'vitest'

import { App } from '../app/App'
import { hrefFor } from '../app/thingHref'
import { authenticatedSession, installAppShellLifecycle, installStandardApi, jsonResponse, organization, projectA } from '../test/appHarness'

describe('search results', () => {
  installAppShellLifecycle()

  it('shows the page once and keeps an unrelated record with the same title', async () => {
    const standard = installStandardApi()
    const hit = (kind: 'page' | 'record', id: string) => ({
      id, kind, title: 'Handoff', projectId: projectA.id, workspaceId: organization.id,
      projectName: projectA.name, snippet: '', conversationName: null, author: null, at: '2026-11-01T00:00:00Z',
      path: hrefFor({ kind, id, spaceId: projectA.id, parentId: 'collection' }, organization.slug),
    })
    const page = hit('page', 'guide')
    const record = hit('record', 'other')
    const hits = [hit('record', page.id), page, record]
    vi.stubGlobal('fetch', (input: RequestInfo | URL, init?: RequestInit) =>
      String(input).startsWith('/api/v1/search?') ? jsonResponse({ hits }) : standard(input, init))
    window.history.replaceState({}, '', '/w/-/search?q=handoff')
    render(<App />)
    const results = await screen.findByRole('list', { name: 'Results' })
    const links = within(results).getAllByRole('link', { name: 'Handoff' })
    expect(links.map((link) => link.getAttribute('href'))).toEqual([page.path, record.path])
  })
  it('keeps the last results while more is typed, and never another workspace’s', async () => {
    const other = { ...organization, id: '019fb600-0000-7000-8000-0000000000f2', name: 'Other', slug: 'other' }
    const standard = installStandardApi({ ...authenticatedSession, organizations: [organization, other] })
    const asked: string[] = []
    const secret = {
      id: 'plan', kind: 'page', title: 'Private plan', projectId: projectA.id, workspaceId: organization.id,
      projectName: projectA.name, snippet: '', conversationName: null, author: null, at: '2026-11-01T00:00:00Z', path: '/w/mischa/docs/plan',
    }
    vi.stubGlobal('fetch', (input: RequestInfo | URL, init?: RequestInit) => {
      if (!String(input).startsWith('/api/v1/search?')) return standard(input, init)
      asked.push(String(input))
      // Only the first search is ever answered.
      return asked.length === 1 ? jsonResponse({ hits: [secret] }) : new Promise<Response>(() => undefined)
    })
    const go = (path: string) =>
      act(() => {
        window.history.pushState({}, '', path)
        window.dispatchEvent(new PopStateEvent('popstate', { state: {} }))
      })
    window.history.replaceState({}, '', '/w/mischa/search?q=plan')
    render(<App />)
    expect(await screen.findByRole('link', { name: 'Private plan' })).toBeVisible()
    go('/w/mischa/search?q=plans')
    await waitFor(() => expect(asked).toHaveLength(2))
    expect(screen.getByRole('link', { name: 'Private plan' })).toBeVisible()
    go('/w/other/search?q=plans')
    await waitFor(() => expect(asked.at(-1)).toContain(other.id))
    expect(screen.queryByRole('link', { name: 'Private plan' })).toBeNull()
  })
})
