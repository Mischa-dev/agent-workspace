import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { MemoryRouter } from 'react-router-dom'
import { afterEach, describe, expect, it, vi } from 'vitest'

import { WorkingRows } from './WatchWork'
import type { WorkingAnswer } from './working'

const call = vi.hoisted(() => vi.fn())
vi.mock('../api/generated/client', () => ({ callOp: call }))

const answer: WorkingAnswer = {
  requestId: 'r-1',
  generation: 1,
  agent: { id: 'a-rook', name: 'Rook', handle: 'rook', kind: 'external_agent' },
  conversationId: 'c-1',
  conversationKind: 'channel',
  conversationName: 'releases',
  href: '/projects/p-1/channels/c-1',
  asked: { by: 'Dana', text: 'Why did the build fail?' },
  progress: 'Reading the logs',
  stepCount: 1,
  waiting: false,
  mayPost: true,
  startedAt: new Date(Date.now() - 60_000).toISOString(),
}

function serve(work: Record<string, unknown>) {
  call.mockImplementation((name: string) =>
    Promise.resolve(
      name === 'reply_work_get'
        ? {
            requestId: 'r-1',
            generation: 1,
            agentId: 'a-rook',
            conversationId: 'c-1',
            status: 'claimed',
            draft: 'The cache was full',
            progress: 'Reading the logs',
            stepCount: 1,
            steps: [{ id: 's1', title: 'Read the logs', state: 'running', at: '2026-12-22T10:00:00Z' }],
            ...work,
          }
        : name === 'request_list'
          ? { requests: [] }
          : {},
    ),
  )
}

const page = (answers: WorkingAnswer[]) => (
  <MemoryRouter>
    <WorkingRows answers={answers} />
  </MemoryRouter>
)

function show(answers: WorkingAnswer[]) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  return render(page(answers), { wrapper: ({ children }) => <QueryClientProvider client={client}>{children}</QueryClientProvider> })
}

describe('WorkingRows', () => {
  afterEach(() => {
    cleanup()
    call.mockReset()
  })

  it('opens an agent’s work in place: its steps, its words, and a way to tell it something', async () => {
    serve({})
    show([answer])
    const row = screen.getByRole('button', { name: /Rook\s+in #releases/ })
    expect(row).toHaveTextContent('Reading the logs')
    fireEvent.click(row)
    expect(await screen.findByText('The cache was full')).toBeVisible()
    expect(screen.getByText('Why did the build fail?')).toBeVisible()
    expect(screen.getByRole('list')).toHaveTextContent('Read the logs')
    fireEvent.change(screen.getByRole('textbox', { name: 'Tell Rook something' }), { target: { value: 'Look at the disk' } })
    fireEvent.click(screen.getByRole('button', { name: 'Send' }))
    // Named, so that a message in a channel is the agent's own.
    await waitFor(() =>
      expect(call).toHaveBeenCalledWith(
        'message_send',
        {
          conversationId: 'c-1',
          content: { version: 1, nodes: [{ type: 'mention', actorId: 'a-rook' }, { type: 'text', text: ' Look at the disk' }] },
          whileWorking: 'steer',
        },
        expect.anything(),
      ),
    )
    expect(await screen.findByText('Sent to Rook.')).toBeVisible()
  })

  it('keeps the one being watched when it finishes, and says where the answer is', async () => {
    serve({ status: 'replied', replyMessageId: 'm-2', draft: null, progress: null, endedAt: new Date().toISOString() })
    const { rerender } = show([answer])
    fireEvent.click(screen.getByRole('button', { name: /Rook/ }))
    rerender(page([]))
    expect(await screen.findByText(/Rook answered after 1m, 1 step/)).toBeVisible()
    expect(screen.getByRole('link', { name: 'Open the answer' })).toHaveAttribute('href', answer.href)
    expect(screen.queryByRole('textbox')).toBeNull()
  })
})
