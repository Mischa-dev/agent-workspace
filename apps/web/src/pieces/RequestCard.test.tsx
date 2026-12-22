import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'

import { ApiError } from '../api/errors'
import { opKey } from '../api/ops'
import { toastError } from '../app/toastError'
import { RequestCard, type RequestCardData } from './RequestCard'
import { RequestReview } from './RequestReview'

const send = vi.hoisted(() => vi.fn())
vi.mock('../api/generated/client', () => ({ callOp: send }))
vi.mock('../app/toastError', () => ({ toastError: vi.fn() }))

afterEach(() => {
  cleanup()
  send.mockReset()
  vi.mocked(toastError).mockReset()
})

const approval: RequestCardData = {
  id: 'retry-review',
  title: 'Move the import to Ready?',
  detail: 'Both passes produced the same totals.',
  kind: 'approval',
  status: 'open',
  options: [{ id: 'approve', label: 'Approve' }, { id: 'deny', label: 'Decline' }],
  allowText: false,
}

it('marks only an open request this reader can answer for attention', () => {
  const { rerender } = render(<RequestCard canAnswer={false} request={approval} />)
  const question = screen.getByRole('region', { name: approval.title })
  expect(screen.getByRole('heading', { name: approval.title, level: 2 })).toBeVisible()
  expect(question).toHaveTextContent('Both passes produced the same totals.')
  expect(question).not.toHaveAttribute('data-attention')
  expect(screen.queryByText('Needs you')).toBeNull()
  expect(screen.queryByRole('button')).toBeNull()

  rerender(<RequestCard canAnswer request={approval} />)
  expect(question).toHaveAttribute('data-attention')
  expect(screen.getByText('Needs you')).toBeVisible()
  expect(screen.getByRole('button', { name: 'Approve' })).toBeEnabled()

  rerender(<RequestCard canAnswer request={{ ...approval, status: 'answered', answer: { label: 'Approved' } }} />)
  expect(question).not.toHaveAttribute('data-attention')
  expect(question).toHaveTextContent('Answered: Approved')
  expect(screen.queryByRole('button')).toBeNull()
})

it('retries the same answer once per id and uses a fresh id for an edited note', async () => {
  const answered = vi.fn()
  const question = { ...approval, allowText: true }
  const receipt = { ...question, status: 'answered', answer: { label: 'Approved', text: 'After the second pass.' } }
  send.mockRejectedValueOnce(new Error('Try again')).mockRejectedValueOnce(new Error('Try again')).mockResolvedValueOnce(receipt)
  render(<RequestCard canAnswer onAnswered={answered} request={question} />)
  // The answers come first; writing is one press away.
  expect(screen.queryByRole('textbox')).toBeNull()
  fireEvent.click(screen.getByRole('button', { name: 'Add a note…' }))
  const note = screen.getByRole('textbox', { name: 'Or answer in your own words' })
  const button = screen.getByRole('button', { name: 'Approve' })
  fireEvent.change(note, { target: { value: 'After the first pass.' } })
  fireEvent.keyDown(note, { key: 'Enter', ctrlKey: true, isComposing: true })
  expect(send).not.toHaveBeenCalled()
  for (let index = 0; index < 2; index++) {
    fireEvent.click(button)
    await waitFor(() => expect(button).toBeEnabled())
    expect(note).toHaveValue('After the first pass.')
  }
  fireEvent.change(note, { target: { value: receipt.answer.text } })
  fireEvent.click(button)
  await waitFor(() => expect(answered).toHaveBeenCalledWith(receipt))
  expect(send).toHaveBeenCalledTimes(3)
  const ids = send.mock.calls.map(([, , options]) => (options as { requestId: string }).requestId)
  expect(ids[0]).toBeTruthy()
  expect(ids[1]).toBe(ids[0])
  expect(ids[2]).not.toBe(ids[1])
  expect(send.mock.calls[2][1]).toEqual({ requestId: question.id, optionId: 'approve', text: receipt.answer.text })
})

it('keeps a confirmed answer and focus when the surrounding view fails to refresh', async () => {
  const error = new Error('Refresh failed')
  send.mockResolvedValueOnce({ ...approval, status: 'answered', answer: { label: 'Approved' } })
  render(<RequestCard canAnswer onAnswered={() => Promise.reject(error)} request={approval} />)
  const button = screen.getByRole('button', { name: 'Approve' })
  button.focus()
  fireEvent.click(button)
  const status = await screen.findByRole('status')
  expect(status).toHaveTextContent('Answered: Approved')
  expect(status).toHaveFocus()
  expect(screen.queryByRole('button')).toBeNull()
  expect(send).toHaveBeenCalledTimes(1)
  expect(toastError).toHaveBeenCalledExactlyOnceWith('Your answer was sent, but this view didn’t refresh', error)
})

it('rechecks a fresh cached request when the reader expands it', async () => {
  const client = new QueryClient({ defaultOptions: { queries: { staleTime: Infinity } } })
  client.setQueryData(opKey('request_get', { requestId: approval.id }), { request: approval, mayAnswer: true })
  send.mockResolvedValueOnce({ request: approval, mayAnswer: false })
  render(
    <QueryClientProvider client={client}>
      <RequestReview defer onAnswered={vi.fn()} summary={approval} />
    </QueryClientProvider>,
  )
  expect(send).not.toHaveBeenCalled()
  fireEvent.click(screen.getByRole('button', { name: 'Show request' }))
  expect(screen.queryByRole('button', { name: 'Approve' })).toBeNull()
  await screen.findByText(approval.detail!)
  expect(screen.queryByRole('button', { name: 'Approve' })).toBeNull()
  expect(send.mock.calls.map(([name]) => name)).toEqual(['request_get'])
  client.clear()
})

it('waits for current permission, preserves a failed summary and never offers a read-only approval', async () => {
  const client = new QueryClient()
  send.mockRejectedValueOnce(new Error('Not loaded')).mockResolvedValueOnce({ request: approval, mayAnswer: false })
  render(
    <QueryClientProvider client={client}>
      <RequestReview defer onAnswered={vi.fn()} summary={approval} titleAs="h3" />
    </QueryClientProvider>,
  )
  const heading = () => screen.getByRole('heading', { name: approval.title, level: 3 })
  expect(heading()).toBeVisible()
  expect(send).not.toHaveBeenCalled()
  fireEvent.click(screen.getByRole('button', { name: 'Show request' }))
  const retry = await screen.findByRole('button', { name: 'Try again' })
  expect(heading()).toBeVisible()
  expect(screen.queryByRole('button', { name: 'Approve' })).toBeNull()
  fireEvent.click(retry)
  await screen.findByText(approval.detail!)
  expect(heading()).toBeVisible()
  expect(screen.queryByRole('button', { name: 'Approve' })).toBeNull()
  expect(send.mock.calls.map(([name]) => name)).toEqual(['request_get', 'request_get'])
  client.clear()
})

it('does not expose a cached approval while rechecking access', async () => {
  const client = new QueryClient()
  client.setQueryData(opKey('request_get', { requestId: approval.id }), { request: approval, mayAnswer: true })
  send.mockRejectedValueOnce(new ApiError({ code: 'not_found', status: 200, message: 'Unavailable.' }))
  render(
    <QueryClientProvider client={client}>
      <RequestReview onAnswered={vi.fn()} summary={approval} />
    </QueryClientProvider>,
  )
  expect(screen.queryByRole('button', { name: 'Approve' })).toBeNull()
  await screen.findByText('This request isn’t available.')
  expect(screen.queryByRole('button', { name: 'Approve' })).toBeNull()
  client.clear()
})

it('refreshes a conflict instead of letting a stale answer be sent again', async () => {
  const client = new QueryClient()
  const answered = vi.fn()
  send.mockResolvedValueOnce({ request: approval, mayAnswer: true })
    .mockRejectedValueOnce(new ApiError({ code: 'conflict', status: 200, message: 'Answered elsewhere.' }))
    .mockResolvedValueOnce({ request: { ...approval, status: 'answered', answer: { label: 'Declined' } }, mayAnswer: false })
  render(
    <QueryClientProvider client={client}>
      <RequestReview onAnswered={answered} summary={approval} />
    </QueryClientProvider>,
  )
  fireEvent.click(await screen.findByRole('button', { name: 'Approve' }))
  await screen.findByText('Answered: Declined')
  expect(screen.queryByRole('button', { name: 'Approve' })).toBeNull()
  expect(answered).not.toHaveBeenCalled()
  expect(send.mock.calls.map(([name]) => name)).toEqual(['request_get', 'request_respond', 'request_get'])
  client.clear()
})

const result: RequestCardData = {
  id: 'cover-review',
  title: 'The new cover',
  kind: 'result',
  status: 'open',
  options: [{ id: 'approve', label: 'Approve', style: 'approve' }, { id: 'send_back', label: 'Send back', style: 'deny' }],
  allowText: true,
  changes: ['A larger title', 'A small one for phones'],
  messageId: 'm-1',
}

it('shows what changed, and asks what should change before work goes back', async () => {
  const receipt = { ...result, status: 'answered', answer: { optionId: 'send_back', text: 'Use the blue one' } }
  send.mockResolvedValueOnce(receipt)
  const { rerender } = render(<RequestCard canAnswer request={result} />)
  expect(screen.getByRole('list', { name: 'What changed' })).toHaveTextContent('A larger title')
  expect(screen.getByText('Ready to check')).toBeVisible()
  fireEvent.click(screen.getByRole('button', { name: 'Send back' }))
  expect(send).not.toHaveBeenCalled()
  const words = screen.getByRole('textbox', { name: 'What should change?' })
  expect(screen.queryByRole('button', { name: 'Approve' })).toBeNull()
  expect(screen.getByRole('button', { name: 'Send back' })).toBeDisabled()
  fireEvent.click(screen.getByRole('button', { name: 'Cancel' }))
  expect(screen.getByRole('button', { name: 'Approve' })).toBeEnabled()
  fireEvent.click(screen.getByRole('button', { name: 'Send back' }))
  fireEvent.change(screen.getByRole('textbox'), { target: { value: 'Use the blue one' } })
  fireEvent.click(screen.getByRole('button', { name: 'Send back' }))
  await waitFor(() => expect(send).toHaveBeenCalledTimes(1))
  expect(send.mock.calls[0]?.[1]).toMatchObject({ optionId: 'send_back', text: 'Use the blue one' })
  expect(words).not.toBeInTheDocument()

  rerender(<RequestCard canAnswer={false} request={receipt} />)
  expect(await screen.findByText('Sent back: Use the blue one')).toBeVisible()
})
