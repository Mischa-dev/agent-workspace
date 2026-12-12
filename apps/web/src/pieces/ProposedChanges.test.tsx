import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'

import { ApiError } from '../api/errors'
import { queryKeys } from '../api/queryKeys'
import { ProposedChanges } from './ProposedChanges'

const send = vi.hoisted(() => vi.fn())
vi.mock('../api/generated/client', () => ({ callOp: send }))

afterEach(() => {
  cleanup()
  send.mockReset()
})

const pending = {
  id: 'review', author: 'Finch', authorId: 'agent', createdAt: '2026-01-02T12:00:00Z', status: 'pending',
  change: { changes: [{ name: 'Status', field: 'status', wasShown: 'Backlog', isShown: 'Ready' }] },
}

function review() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  const preview = queryKeys.thing('task', 'replay')
  const other = queryKeys.thing('task', 'archive')
  client.setQueryData(preview, { status: 'Backlog' })
  client.setQueryData(other, { status: 'Backlog' })
  const applied = vi.fn()
  render(
    <QueryClientProvider client={client}>
      <ProposedChanges canDecide kind="task" onDecided={applied} thingId="replay" viewerId="reader" />
    </QueryClientProvider>,
  )
  return { applied, client, other, preview }
}

it('keeps a failed read separate from decisions and lets the reader try again', async () => {
  send.mockRejectedValueOnce(new TypeError('Failed to fetch')).mockResolvedValueOnce({ proposals: [pending] })
  const { client, applied } = review()
  expect(await screen.findByRole('status')).toHaveTextContent('You seem to be offline.')
  fireEvent.click(screen.getByRole('button', { name: 'Try again' }))
  expect(await screen.findByRole('button', { name: 'Accept' })).toBeEnabled()
  expect(screen.queryByRole('status')).toBeNull()
  expect(applied).not.toHaveBeenCalled()
  expect(send.mock.calls.map(([name]) => name)).toEqual(['proposal_list', 'proposal_list'])
  client.clear()
})

it('holds focus through a retry, then refreshes only the accepted task preview', async () => {
  send.mockResolvedValueOnce({ proposals: [pending] })
    .mockRejectedValueOnce(new Error('Try later.'))
    .mockResolvedValueOnce({ ...pending, status: 'accepted' })
    .mockResolvedValueOnce({ proposals: [] })
  const { client, applied, preview, other } = review()
  const accept = await screen.findByRole('button', { name: 'Accept' })
  accept.focus()
  fireEvent.click(accept)
  await waitFor(() => expect(screen.getByRole('alert')).toHaveFocus())
  expect(applied).not.toHaveBeenCalled()
  expect(client.getQueryState(preview)?.isInvalidated).toBe(false)
  accept.focus()
  fireEvent.click(accept)
  await waitFor(() => expect(screen.getByRole('status')).toHaveFocus())
  expect(screen.getByRole('status')).toHaveTextContent('Suggestion accepted.')
  expect(screen.queryByRole('button', { name: 'Accept' })).toBeNull()
  expect(applied).toHaveBeenCalledTimes(1)
  expect(client.getQueryState(preview)?.isInvalidated).toBe(true)
  expect(client.getQueryState(other)?.isInvalidated).toBe(false)
  const decisions = send.mock.calls.filter(([name]) => name === 'proposal_decide')
  expect(decisions).toHaveLength(2)
  expect(decisions[1][2].requestId).toBeTruthy()
  expect(decisions[1][2].requestId).toBe(decisions[0][2].requestId)
  client.clear()
})

it('retires a decision made elsewhere without claiming it was accepted here', async () => {
  send.mockResolvedValueOnce({ proposals: [pending] })
    .mockRejectedValueOnce(new ApiError({ status: 200, code: 'conflict', details: { reason: 'already_decided' }, message: 'Already withdrawn.' }))
    .mockResolvedValueOnce({ proposals: [] })
  const { client, applied } = review()
  fireEvent.click(await screen.findByRole('button', { name: 'Accept' }))
  await waitFor(() => expect(screen.queryByRole('button', { name: 'Accept' })).toBeNull())
  expect(screen.getByRole('alert')).toHaveTextContent('Already withdrawn.')
  expect(applied).not.toHaveBeenCalled()
  client.clear()
})
