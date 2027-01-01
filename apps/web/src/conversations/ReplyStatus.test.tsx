import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, describe, expect, it, vi } from 'vitest'

import { ReplyStatusList, HeardBy } from './ReplyStatus'
import { describeReplyRequest, interimWork } from './replyStatusModel'
import type { ConversationMessage, ReplyRequest } from './types'

const agent = { id: 'agent-1', kind: 'external_agent' as const, displayName: 'Codex', handle: 'codex', avatarUrl: null }

function request(overrides: Partial<ReplyRequest>): ReplyRequest {
  return {
    id: 'request-1',
    messageId: 'message-1',
    agent,
    required: true,
    status: 'claimed',
    reason: null,
    progress: 'Running the server tests',
    progressAt: new Date().toISOString(),
    updatedAt: new Date().toISOString(),
    agentLastSeenAt: null,
    ...overrides,
  } as ReplyRequest
}

describe('interim work', () => {
  const note = { interim: true, author: agent, createdAt: '2026-12-29T12:00:00Z' } as ConversationMessage
  const start = '2026-12-29T11:59:58Z'
  const end = '2026-12-29T12:03:00Z'
  const claim = request({ claimedAt: start, answersIn: 'thread-1' })
  const closed = { ...claim, status: 'released', updatedAt: end } as const

  it('leaves the work open with a quiet heading only when the answer is on screen', () => {
    expect(interimWork(note, [claim], 'thread-1', true)).toBe('updates')
    expect(interimWork(note, [claim], 'thread-1', false)).toBeUndefined()
    expect(interimWork(note, [closed], 'thread-1', false)).toBe('past')
  })

  it('keeps old updates in history when the same ask is picked up again', () => {
    expect(interimWork(note, [{ ...claim, generation: 2, claimedAt: end }], 'thread-1', true)).toBe('past')
  })

  it('ignores another agent, another thread and attempts that ended before the note', () => {
    expect(interimWork(note, [
      { ...closed, agent: { ...agent, id: 'another' } },
      { ...closed, answersIn: 'another' },
      { ...closed, updatedAt: start },
    ], 'thread-1', true)).toBeUndefined()
  })
})

describe('ReplyStatusList', () => {
  afterEach(cleanup)

  it('stops a working agent, and offers to ask again once stopped', async () => {
    const onStop = vi.fn().mockResolvedValue(undefined)
    const onRetry = vi.fn()
    const { rerender } = render(<ReplyStatusList onRetry={onRetry} onStop={onStop} requests={[request({})]} />)
    expect(screen.getByText(/Codex is working · Running the server tests/)).toBeVisible()
    fireEvent.click(screen.getByRole('button', { name: 'Stop Codex' }))
    await waitFor(() => expect(onStop).toHaveBeenCalledWith('request-1'))

    rerender(
      <ReplyStatusList
        onRetry={onRetry}
        onStop={onStop}
        requests={[request({ status: 'cancelled', reason: 'Stopped by Mischa.', progress: null })]}
      />,
    )
    expect(screen.getByText('Codex was stopped')).toBeVisible()
    expect(screen.getByText('Stopped by Mischa.')).toBeVisible()
    expect(screen.queryByRole('button', { name: 'Stop Codex' })).not.toBeInTheDocument()
    fireEvent.click(screen.getByRole('button', { name: 'Ask again' }))
    expect(onRetry).toHaveBeenCalledWith('request-1')
  })

  it('says why nothing comes of a tag, instead of waiting', () => {
    const pending = { status: 'pending', progress: null } as const
    const line = (overrides: Partial<ReplyRequest>) => describeReplyRequest(request(overrides))
    expect(line({ ...pending, agentReach: 'never_connected' })).toBe('Codex has never connected')
    expect(line({ ...pending, agentReach: 'offline' })).toBe('Codex isn’t running')
    expect(line({ ...pending, agentReach: 'asleep' })).toBe('Waking Codex…')
    expect(line({ ...pending, agentReach: 'asleep', unresponsiveAt: '2026-01-01T00:00:00Z' })).toBe('Codex was called but didn’t pick this up')
    expect(line(pending)).toBe('Waiting for Codex to reply')

    render(
      <ReplyStatusList
        conversationId="c-1"
        onRetry={vi.fn()}
        requests={[request({ status: 'not_started', progress: null, reason: 'Mischa can’t start runs in this space.' })]}
      />,
    )
    expect(screen.getByText('Codex didn’t start')).toBeVisible()
    expect(screen.getByText('Mischa can’t start runs in this space.')).toBeVisible()
    expect(screen.queryByRole('button')).not.toBeInTheDocument()
  })

  it('says on one line who heard a message, and keeps everyone in it while they decide', async () => {
    const heard = (agentId: string, name: string, state: 'reading' | 'quiet', reason: string | null = null) => ({ messageId: 'message-1', agentId, name, state, reason })
    const onStop = vi.fn().mockResolvedValue(undefined)
    const line = (agents: ReturnType<typeof heard>[], requests: ReplyRequest[] = []) => <HeardBy heard={agents} onRetry={vi.fn()} onStop={onStop} requests={requests} />
    const { container, rerender } = render(line([]))
    expect(container).toBeEmptyDOMElement()

    // One works, one reads, one is done: each has its own place.
    rerender(line([heard('b', 'Mara', 'quiet', 'Just a thank you'), heard('c', 'Rook', 'reading')], [request({ because: 'joins_in', required: false })]))
    const button = screen.getByRole('button', { name: 'Codex is working · Rook is reading · Mara had nothing to add' })
    expect(screen.queryByText(/Just a thank you/)).not.toBeInTheDocument()
    fireEvent.click(button)
    expect(screen.getByText(/Just a thank you/)).toBeVisible()
    fireEvent.click(screen.getByRole('button', { name: 'Stop Codex' }))
    await waitFor(() => expect(onStop).toHaveBeenCalledWith('request-1'))

    // The one that worked and then passed is still named, with the others.
    rerender(line([heard('agent-1', 'Codex', 'quiet'), heard('b', 'Mara', 'quiet', 'Just a thank you'), heard('c', 'Rook', 'quiet')]))
    expect(screen.getByRole('button', { name: 'Read by Codex, Mara and Rook, nothing to add' })).toBeVisible()
    expect(screen.getAllByText('had nothing to add')).toHaveLength(2)
  })

  it('takes back what waits its turn, and leaves the Stop to the answer being written', async () => {
    const onStop = vi.fn().mockResolvedValue(undefined)
    const { rerender } = render(
      <ReplyStatusList
        conversationId="c-1"
        onRetry={vi.fn()}
        onStop={onStop}
        requests={[request({ status: 'pending', progress: null, queued: true, followsRequestId: 'request-0' })]}
      />,
    )
    expect(screen.getByText('Codex will do this next')).toBeVisible()
    expect(screen.queryByRole('button', { name: 'Why?' })).not.toBeInTheDocument()
    fireEvent.click(screen.getByRole('button', { name: 'Don’t ask Codex this next' }))
    await waitFor(() => expect(onStop).toHaveBeenCalledWith('request-1'))

    rerender(
      <ReplyStatusList
        conversationId="c-1"
        onRetry={vi.fn()}
        onStop={onStop}
        requests={[request({ status: 'pending', progress: null, followsRequestId: 'request-0' })]}
      />,
    )
    expect(screen.getByText('Passed on to Codex while it works')).toBeVisible()
    expect(screen.queryByRole('button')).not.toBeInTheDocument()
  })

  it('offers Why? only when no answer is coming', () => {
    const row = (overrides: Partial<ReplyRequest>) => <ReplyStatusList conversationId="c-1" onRetry={vi.fn()} requests={[request({ progress: null, ...overrides })]} />
    const { rerender } = render(row({ status: 'pending', agentReach: 'asleep' }))
    const why = () => screen.queryByRole('button', { name: 'Why?' })
    expect(why()).not.toBeInTheDocument()
    rerender(row({ status: 'pending', agentReach: 'asleep', unresponsiveAt: '2026-12-29T12:00:00Z' }))
    expect(why()).toBeVisible()
    rerender(row({ status: 'released', agentReach: 'asleep' }))
    expect(why()).toBeVisible()
  })

  it('has no Stop for people who can’t post, and says when a follow-up waits', () => {
    render(
      <ReplyStatusList
        onRetry={vi.fn()}
        requests={[request({ id: 'request-2', status: 'pending', required: false, followsRequestId: 'request-1' })]}
      />,
    )
    expect(screen.getByText('Passed on to Codex while it works')).toBeVisible()
    expect(screen.queryByRole('button', { name: /Stop/ })).not.toBeInTheDocument()
  })

  it('keeps an optional pass quiet, and folds several agents into one line that opens', () => {
    const mara = { ...agent, id: 'agent-2', displayName: 'Mara', handle: 'mara' }
    const { rerender } = render(
      <ReplyStatusList onRetry={vi.fn()} requests={[request({ status: 'passed', required: false, progress: null })]} />,
    )
    expect(screen.queryByRole('list', { name: 'Replies' })).not.toBeInTheDocument()

    rerender(
      <ReplyStatusList
        onRetry={vi.fn()}
        requests={[request({}), request({ id: 'request-2', agent: mara, status: 'pending', progress: null })]}
      />,
    )
    const summary = screen.getByRole('button', { name: /Codex is working · 1 waiting/ })
    expect(screen.queryByText(/Waiting for Mara/)).not.toBeInTheDocument()
    fireEvent.click(summary)
    expect(summary).toHaveAttribute('aria-expanded', 'true')
    expect(screen.getByText(/Waiting for Mara/)).toBeVisible()
  })
})
