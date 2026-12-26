import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, describe, expect, it, vi } from 'vitest'

import { ReplyStatusList } from './ReplyStatus'
import { describeReplyRequest } from './replyStatusModel'
import type { Pickup, ReplyRequest } from './types'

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
    expect(line({ ...pending, agentReach: 'asleep' })).toBe('Waiting for Codex to start')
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

  it('says who has a message that tags nobody, and when nobody took it', () => {
    const offered = { because: 'offered' as const, required: false, progress: null }
    const list = (pickup: Pickup | undefined, requests: ReplyRequest[]) => (
      <ReplyStatusList conversationId="c-1" onRetry={vi.fn()} pickup={pickup} requests={requests} />
    )
    const { rerender } = render(list({ messageId: 'message-1', state: 'open' }, []))
    expect(screen.getByText('Finding someone for this')).toBeVisible()
    rerender(list({ messageId: 'message-1', state: 'open' }, [request({ ...offered, status: 'pending', agentReach: 'online' })]))
    expect(screen.getByText('Asking Codex')).toBeVisible()
    rerender(list({ messageId: 'message-1', state: 'open' }, [request(offered)]))
    expect(screen.getByText('Codex is looking at this')).toBeVisible()
    rerender(list({ messageId: 'message-1', state: 'nobody' }, [request({ ...offered, status: 'passed' })]))
    expect(screen.getByText('No agent picked this up. Tag one to ask it.')).toBeVisible()
    rerender(list(undefined, [request({ ...offered, status: 'passed' })]))
    expect(screen.queryByRole('status')).not.toBeInTheDocument()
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
