import { render, screen, within } from '@testing-library/react'
import { describe, expect, it, vi } from 'vitest'

import { App } from '../app/App'
import { hrefFor } from '../app/thingHref'
import { installAppShellLifecycle, installStandardApi, jsonResponse, organization, projectA } from '../test/appHarness'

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
})
