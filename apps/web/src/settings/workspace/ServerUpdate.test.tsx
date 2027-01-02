import { cleanup, fireEvent, screen, waitFor, within } from '@testing-library/react'
import { afterEach, describe, expect, it, vi } from 'vitest'

import { ApiError } from '../../api/errors'
import { renderPiece } from '../../pieces/testing'
import { ServerUpdate } from './ServerUpdate'

const callOp = vi.fn()
vi.mock('../../api/ops', async (original) => {
  const ops = await original<typeof import('../../api/ops')>()
  const call = (name: string, input: unknown, options: unknown) => callOp(name, input, options)
  return { ...ops, callOp: call, opQuery: (name: never, input: never, options: { workspaceId?: string } = {}) => ({ queryKey: ops.opKey(name, input, options.workspaceId), queryFn: () => call(name, input, options) }) }
})

const COMMIT = 'b1b2'.repeat(10)
const waiting = {
  id: 'u1',
  commit: COMMIT,
  fromCommit: 'a'.repeat(40),
  state: 'waiting',
  asks: ['changes_database'],
  checks: 'green',
  databaseChanges: 2,
  undoesItself: false,
  canGo: true,
  freeBytes: 40 * 1024 ** 3,
  changes: [
    { commit: COMMIT, title: 'Rework the search index', words: 'Search finds more of what you meant.', pictures: [] },
    { commit: 'c'.repeat(40), title: 'Fix the export button', pictures: [] },
  ],
  offeredAt: '2027-01-02T10:00:00Z',
}
const updater = { seenAt: new Date().toISOString(), safeOnesGo: true }

/** A server that keeps what it is told, as the real one does. */
function server(open: Record<string, unknown> | null, past: Record<string, unknown>[] = [], by: unknown = updater) {
  const state = { open, past, updater: by }
  callOp.mockImplementation(async (name: string, input: Record<string, unknown>) => {
    if (name === 'server_update_decide') {
      const row = { ...(state.open ?? state.past[0]), state: 'waiting', ...(input.approved ? { approvedAt: new Date().toISOString(), approvedBy: 'Sam' } : { approvedAt: undefined, approvedBy: undefined }) }
      state.open = row
      return row
    }
    return { ...state }
  })
}

afterEach(() => {
  cleanup()
  callOp.mockReset()
})

describe('ServerUpdate', () => {
  it('says what changes and what to know, and approves exactly what it showed', async () => {
    server(waiting)
    renderPiece(<ServerUpdate workspaceId="w1" />)
    const changes = await screen.findByRole('list', { name: 'What changes' })
    expect(within(changes).getByText('Search finds more of what you meant.')).toBeInTheDocument()
    // Whoever wrote the words can't hide what it was merged as.
    expect(within(changes).getByText('Rework the search index')).toBeInTheDocument()
    expect(within(changes).getByText('Fix the export button')).toBeInTheDocument()
    expect(screen.getByText(/makes 2 changes to the database/)).toBeInTheDocument()
    fireEvent.click(screen.getByRole('button', { name: 'Approve' }))
    await waitFor(() =>
      expect(callOp).toHaveBeenCalledWith('server_update_decide', { updateId: 'u1', commit: COMMIT, accepts: ['changes_database'], approved: true }, { workspaceId: 'w1' }),
    )
    expect(await screen.findByText(/Approved by Sam/)).toBeInTheDocument()
    fireEvent.click(screen.getByRole('button', { name: 'Take it back' }))
    expect(await screen.findByRole('button', { name: 'Approve' })).toBeInTheDocument()
  })

  it('asks nobody about a safe one, and shows how far one is', async () => {
    server({ ...waiting, asks: [], databaseChanges: 0 })
    const { unmount } = renderPiece(<ServerUpdate workspaceId="w1" />)
    expect(await screen.findByText(/goes live by itself/)).toBeInTheDocument()
    expect(screen.queryByRole('button', { name: 'Approve' })).not.toBeInTheDocument()
    unmount()
    server({ ...waiting, state: 'working', step: 'rehearse', approvedAt: '2027-01-02T10:01:00Z' })
    renderPiece(<ServerUpdate workspaceId="w1" />)
    const steps = await screen.findByRole('list', { name: 'How far it is' })
    expect(within(steps).getByText('Trying it on the live data').closest('li')).toHaveAttribute('aria-current', 'step')
    expect(screen.queryByRole('button')).not.toBeInTheDocument()
  })

  it('offers another try only where one can work', async () => {
    const stopped = { ...waiting, state: 'stopped', detail: 'Nothing was changed. The backup didn’t work.', finishedAt: '2027-01-02T10:05:00Z' }
    server(null, [stopped])
    const { unmount } = renderPiece(<ServerUpdate workspaceId="w1" />)
    expect(await screen.findByText(/The backup didn’t work/)).toBeInTheDocument()
    expect(screen.getByRole('button', { name: 'Approve it again' })).toBeInTheDocument()
    unmount()
    server(null, [{ ...stopped, canGo: false }])
    renderPiece(<ServerUpdate workspaceId="w1" />)
    await screen.findByRole('heading', { name: 'The last update was stopped' })
    expect(screen.queryByRole('button', { name: 'Approve it again' })).not.toBeInTheDocument()
  })

  it('says when the updater stopped, and shows nothing to someone who doesn’t run the server or has none', async () => {
    server(null, [], { ...updater, seenAt: '2026-12-01T00:00:00Z' })
    const quiet = renderPiece(<ServerUpdate workspaceId="w1" />)
    expect(await screen.findByText(/Updates have stopped/)).toBeInTheDocument()
    quiet.unmount()
    for (const answer of [async () => ({ open: null, past: [], updater: null }), async () => Promise.reject(new ApiError({ status: 403, code: 'denied', message: 'No', details: null, requestId: null }))]) {
      callOp.mockReset()
      callOp.mockImplementation(answer)
      const { container, unmount } = renderPiece(<ServerUpdate workspaceId="w1" />)
      await waitFor(() => expect(callOp).toHaveBeenCalled())
      expect(container).toBeEmptyDOMElement()
      unmount()
    }
  })
})
