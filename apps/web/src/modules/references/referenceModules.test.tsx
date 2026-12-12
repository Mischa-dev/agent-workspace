import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act, render, screen, waitFor } from '@testing-library/react'
import { MemoryRouter } from 'react-router-dom'
import { expect, it, vi } from 'vitest'
import owners from 'virtual:modules/thing-owners'

import { ApiError } from '../../api/errors'
import { queryKeys } from '../../api/queryKeys'
import { spaceHref } from '../../app/href'
import { MessageContent } from '../../conversations/MessageContent'
import { ReferenceModules, type ReferenceLayout } from './referenceModules'
import ThingChip from './ThingChip'

it('withholds cached previews and leaves the message readable while the layout loads and after a module is switched off', () => {
  const id = '019fb8b0-0000-7000-8000-000000000002'
  const path = spaceHref('019fb8b0-0000-7000-8000-000000000001', `/tasks/${id}`, 'ledger')
  const client = new QueryClient({ defaultOptions: { queries: { staleTime: Infinity, retry: false } } })
  const title = 'Verify the import'
  client.setQueryData(queryKeys.thing('task', id), { thing: { id, title, kind: 'task', status: 'Ready' } })
  const moduleOn = vi.fn<ReferenceLayout['moduleOn']>(() => true)
  const view = (modules: ReferenceLayout['modules']) => (
    <MemoryRouter>
      <QueryClientProvider client={client}>
        <ReferenceModules.Provider value={{ modules, moduleOn }}>
          <ThingChip address={{ id, kind: 'task', path }} bare={false}>the import</ThingChip>
          <MessageContent
            actors={[]}
            content={{ version: 1, nodes: [{ type: 'work_item_ref', work_item_id: id }] }}
            fallbackPlainText="QA-7"
            workItems={[{ id, key: 'QA-7', title, href: path, archivedAt: null, statusCategory: 'started' }]}
          />
        </ReferenceModules.Provider>
      </QueryClientProvider>
    </MemoryRouter>
  )
  const { rerender, unmount } = render(view('loading'))
  expect(screen.queryByText(/Ready/)).toBeNull()
  expect(screen.getByText(/QA-7/)).toHaveTextContent(title)
  expect(moduleOn).not.toHaveBeenCalled()

  rerender(view('known'))
  expect(owners.task).toBeTruthy()
  expect(moduleOn).toHaveBeenCalledWith(owners.task)
  expect(screen.getByText(/Ready/)).toBeVisible()
  expect(screen.getByRole('link', { name: /QA-7/ })).toBeVisible()

  moduleOn.mockReturnValue(false)
  rerender(view('known'))
  expect(screen.getByRole('link', { name: 'the import' })).toHaveAttribute('href', path)
  expect(screen.queryByText(/Ready/)).toBeNull()
  expect(screen.queryByRole('link', { name: /QA-7/ })).toBeNull()
  expect(screen.getByText(/QA-7/)).toHaveTextContent(title)
  unmount()
  client.clear()
})

it('keeps a preview offline but drops the cached title and status after a refusal', async () => {
  const id = '019fb8b0-0000-7000-8000-000000000003'
  const path = spaceHref('019fb8b0-0000-7000-8000-000000000001', `/tasks/${id}`, 'ledger')
  const client = new QueryClient({ defaultOptions: { queries: { staleTime: Infinity, retry: false } } })
  const queryKey = queryKeys.thing('task', id)
  client.setQueryData(queryKey, { thing: { id, kind: 'task', title: 'November invoice run', status: 'Ready' } })
  const { unmount } = render(
    <MemoryRouter>
      <QueryClientProvider client={client}>
        <ThingChip address={{ id, kind: 'task', path }} bare={false}>the import</ThingChip>
      </QueryClientProvider>
    </MemoryRouter>,
  )
  const failedRefresh = async (error: Error) => {
    await act(async () => {
      await expect(client.fetchQuery({ queryKey, staleTime: 0, queryFn: () => Promise.reject(error) })).rejects.toBe(error)
    })
  }
  await failedRefresh(new Error('Offline'))
  expect(screen.getByTitle('November invoice run')).toHaveTextContent('Ready')
  await failedRefresh(new ApiError({ status: 403, code: 'permission_denied', message: 'Unavailable.' }))
  await waitFor(() => expect(screen.queryByTitle('November invoice run')).toBeNull())
  expect(screen.queryByText(/Ready/)).toBeNull()
  expect(screen.getByRole('link', { name: 'the import' })).toHaveAttribute('href', path)
  unmount()
  client.clear()
})
