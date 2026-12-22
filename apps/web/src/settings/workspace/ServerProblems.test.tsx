import { cleanup, fireEvent, screen, waitFor, within } from '@testing-library/react'
import { afterEach, describe, expect, it, vi } from 'vitest'

import { ApiError } from '../../api/errors'
import { renderPiece } from '../../pieces/testing'
import { ServerProblems } from './ServerProblems'

const callOp = vi.fn()
vi.mock('../../api/ops', async (original) => {
  const ops = await original<typeof import('../../api/ops')>()
  const call = (name: string, input: unknown, options: unknown) => callOp(name, input, options)
  return { ...ops, callOp: call, opQuery: (name: never, input: never, options: { workspaceId?: string } = {}) => ({ queryKey: ops.opKey(name, input, options.workspaceId), queryFn: () => call(name, input, options) }) }
})

const failed = {
  id: 'p1',
  key: 'backup',
  subject: 'failed',
  headline: 'The last backup failed',
  meaning: 'If the server’s disk failed now, recent work would be lost.',
  detail: 'Failed: database',
  firstSeenAt: '2026-12-21T10:00:00Z',
  lastSeenAt: '2026-12-21T12:00:00Z',
  hidden: false,
  answered: false,
}
const agents = { agents: [{ actorId: 'a1', handle: 'comet', name: 'Comet', projects: [], replyRequests: {}, status: 'active' }] }

/** A server that keeps what it is told, as the real one does. */
function server(open: (typeof failed)[]) {
  const state = { open, cleared: [] as unknown[], firstLook: null as { accountId: string; name: string } | null, firstLookMinutes: 30 }
  callOp.mockImplementation(async (name: string, input: Record<string, unknown>) => {
    if (name === 'agent_list') return agents
    if (name === 'server_problem_hide') state.open = state.open.map((problem) => ({ ...problem, hidden: input.hidden as boolean }))
    if (name === 'server_first_look_set') state.firstLook = input.account ? { accountId: input.account as string, name: 'Comet' } : null
    return { ...state }
  })
}

afterEach(() => {
  cleanup()
  callOp.mockReset()
})

describe('ServerProblems', () => {
  it('says what is wrong and what it means, and hides it without losing it', async () => {
    server([failed])
    renderPiece(<ServerProblems workspaceId="w1" />)
    const now = await screen.findByRole('list', { name: 'Problems with the server now' })
    expect(within(now).getByRole('heading', { name: 'The last backup failed' })).toBeInTheDocument()
    expect(within(now).getByText(/recent work would be lost/)).toBeInTheDocument()
    fireEvent.click(screen.getByRole('button', { name: 'Hide: The last backup failed' }))
    expect(await screen.findByText('Nothing is wrong right now.')).toBeInTheDocument()
    fireEvent.click(screen.getByText('1 hidden'))
    fireEvent.click(screen.getByRole('button', { name: 'Show: The last backup failed' }))
    expect(await screen.findByRole('list', { name: 'Problems with the server now' })).toBeInTheDocument()
  })

  it('lets an agent look first, and nobody', async () => {
    server([])
    renderPiece(<ServerProblems workspaceId="w1" />)
    const ask = await screen.findByRole('combobox', { name: 'Ask' })
    await screen.findByRole('option', { name: 'Comet' })
    fireEvent.change(ask, { target: { value: 'a1' } })
    await waitFor(() => expect(callOp).toHaveBeenCalledWith('server_first_look_set', { account: 'a1' }, { workspaceId: 'w1' }))
    await waitFor(() => expect(ask).toBeEnabled())
    expect(ask).toHaveValue('a1')
    fireEvent.change(ask, { target: { value: '' } })
    await waitFor(() => expect(callOp).toHaveBeenCalledWith('server_first_look_set', { account: null }, { workspaceId: 'w1' }))
  })

  it('leaves the page alone for someone who may not see the problems', async () => {
    callOp.mockRejectedValue(new ApiError({ status: 403, code: 'denied', message: 'Only the people who run this server can see or change this.', details: null, requestId: null }))
    renderPiece(<ServerProblems workspaceId="w1" />)
    await waitFor(() => expect(screen.queryByText('Looking for problems')).toBeNull())
    expect(screen.queryByRole('heading')).toBeNull()
    expect(screen.queryByText('The list of problems didn’t load')).toBeNull()
  })
})
