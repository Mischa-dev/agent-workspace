import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { MemoryRouter, Route, Routes, useParams } from 'react-router-dom'
import { afterEach, expect, it, vi } from 'vitest'

import { opKey } from '../api/ops'
import { queryKeys } from '../api/queryKeys'
import { WorkspaceContext } from '../app/workspace'
import { layoutKeys, normalizeEffective } from '../experience/layout'
import AllDocsPage from './AllDocsPage'
import MySpacePage from './MySpacePage'

afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

function PersonalDocs() {
  return <p>Opened {useParams().space}</p>
}

function docs() {
  const client = new QueryClient({ defaultOptions: { queries: { staleTime: 5000, retry: false } } })
  // Only North's docs have arrived. Keep any further reads in flight.
  vi.stubGlobal('fetch', vi.fn(() => new Promise<Response>(() => {})))
  for (const id of ['north', 'south']) {
    client.setQueryData(layoutKeys.workspace(id), { effective: normalizeEffective({}) })
    client.setQueryData(queryKeys.projectsIn(id), { projects: [] })
    client.setQueryData(opKey('space_personal_get', {}, id), { id: id + '-mine' })
  }
  client.setQueryData(opKey('doc_recent_list', { limit: 120 }, 'north'), {
    docs: [{ id: 'one', title: 'Northern lights', kind: 'page', spaceId: 'north-mine', updatedAt: '2026-12-09T01:00:00Z' }],
  })
  return (id: string) => (
    <QueryClientProvider client={client}>
      <WorkspaceContext.Provider value={{ id, name: id, slug: id, role: 'member', permissions: [] }}>
        <MemoryRouter initialEntries={['/w/north/docs']}>
          <Routes>
            <Route path="/w/:ws/docs" element={<AllDocsPage />} />
            <Route path="/w/:ws/my-space" element={<MySpacePage />} />
            <Route path="/w/:ws/s/:space/docs" element={<PersonalDocs />} />
          </Routes>
        </MemoryRouter>
      </WorkspaceContext.Provider>
    </QueryClientProvider>
  )
}

it('opens My space using the fresh answer already on Docs', async () => {
  const page = docs()
  render(page('north'))
  fireEvent.click(screen.getByRole('link', { name: 'My space' }))
  expect(await screen.findByText('Opened north-mine')).toBeVisible()
  expect(fetch).not.toHaveBeenCalled()
})

it('keeps known cards while filtering in this workspace only', async () => {
  const page = docs()
  const view = render(page('north'))
  fireEvent.change(screen.getByLabelText('Find a doc by title'), { target: { value: 'lights' } })
  await waitFor(() => expect(fetch).toHaveBeenCalledWith('/api/v2/w/north/ops/doc_recent_list', expect.anything()))
  expect(screen.getByText('Northern lights')).toBeVisible()
  view.rerender(page('south'))
  expect(screen.queryByText('Northern lights')).toBeNull()
  expect(screen.getByLabelText('Find a doc by title')).toHaveValue('')
})
