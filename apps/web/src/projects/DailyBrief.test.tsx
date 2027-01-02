import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { cleanup, fireEvent, render, screen, within } from '@testing-library/react'
import { MemoryRouter, useLocation } from 'react-router-dom'
import { afterEach, describe, expect, it, vi } from 'vitest'

import DailyBrief from './DailyBrief'
import type { HomeQueue } from './homeQueue'

const callOp = vi.hoisted(() => vi.fn())
const requestJson = vi.hoisted(() => vi.fn())
vi.mock('../api/client', async (original) => ({ ...(await original<typeof import('../api/client')>()), requestJson }))
vi.mock('../api/ops', () => ({
  opQuery: (name: string, input: unknown) => ({ queryKey: ['op', name, input], queryFn: () => callOp(name, input) as unknown }),
}))
vi.mock('../app/workspace', () => ({ useWorkspaceId: () => 'workspace' }))
vi.mock('./hooks', () => ({
  useWorkspaceProjects: () => ({ projects: [{ id: 'garden', name: 'Garden' }, { id: 'shop', name: 'Shop' }] }),
}))

const brief = {
  date: '2027-01-02',
  lines: [
    { why: 'waiting', title: 'Which paint?', reason: 'Rook is waiting for your answer', notificationId: 'n1', notificationKind: 'request_raised', by: { id: 'rook', name: 'Rook', kind: 'agent' }, space: 'Garden', href: '/w/-/ask' },
    { why: 'overdue', title: 'Order the seeds', reason: '3 days late', taskId: 't1', taskKey: 'GA-1', space: 'Garden', href: '/w/-/seeds' },
  ],
  more: 2,
  finished: [{ taskId: 't2', taskKey: 'SH-4', title: 'Fix the till', by: { id: 'rook', name: 'Rook', kind: 'agent' }, space: 'Shop', at: '2027-01-02T08:00:00Z', href: '/w/-/till' }],
  finishedTotal: 1,
  from: { tasks: 9, notifications: 1, spaces: 2 },
}

const Where = () => <output aria-label="Route">{useLocation().pathname}</output>

function show(answer: unknown, needs: unknown[] = []) {
  callOp.mockResolvedValue(answer)
  const pick = vi.fn()
  render(
    <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
      <MemoryRouter initialEntries={['/home']}>
        <DailyBrief queue={{ needs, news: [], pick } as unknown as HomeQueue} />
        <Where />
      </MemoryRouter>
    </QueryClientProvider>,
  )
  return pick
}

afterEach(() => {
  cleanup()
  callOp.mockReset()
  requestJson.mockReset()
})

describe('daily brief', () => {
  it('says what to start with, why, and what it read', async () => {
    const item = { id: 'n1' }
    const pick = show(brief, [item])
    const lines = within(await screen.findByRole('list', { name: 'What matters today' })).getAllByRole('link')
    expect(lines[0]).toHaveTextContent('Start here. Rook is waiting for your answer')
    expect(lines[1]).toHaveTextContent('3 days late')
    expect(lines[1]).not.toHaveTextContent('Start here')
    expect(screen.getByText('2 more not shown. From 9 open tasks and 1 inbox item.')).toBeVisible()
    // An inbox line opens here; a task goes to its own page.
    fireEvent.click(lines[0])
    expect(pick).toHaveBeenCalledWith(item)
    expect(screen.getByLabelText('Route')).toHaveTextContent('/home')
    fireEvent.click(lines[1])
    expect(screen.getByLabelText('Route')).toHaveTextContent('/w/-/seeds')
  })

  it('opens a question here once it is read and no longer in the list', async () => {
    requestJson.mockResolvedValue({
      notifications: [{ id: 'n1', kind: 'request_raised', projectId: 'garden', title: 'Rook asked you', at: '2027-01-02T08:00:00Z', read: true }],
    })
    const pick = show(brief)
    fireEvent.click(await screen.findByRole('link', { name: /Which paint/ }))
    await vi.waitFor(() => expect(pick).toHaveBeenCalledWith(expect.objectContaining({ id: 'n1', read: true })))
    expect(requestJson).toHaveBeenCalledWith('/api/v1/inbox?id=n1')
    expect(screen.getByLabelText('Route')).toHaveTextContent('/home')
  })

  it('follows the link when the notification is gone', async () => {
    requestJson.mockResolvedValue({ notifications: [] })
    const pick = show(brief)
    fireEvent.click(await screen.findByRole('link', { name: /Which paint/ }))
    await vi.waitFor(() => expect(screen.getByLabelText('Route')).toHaveTextContent('/w/-/ask'))
    expect(pick).not.toHaveBeenCalled()
  })

  it('asks for one project when one is picked, and says when nothing matters', async () => {
    show({ ...brief, lines: [], more: 0, finished: [], finishedTotal: 0 })
    expect(await screen.findByText('Nothing is late, due or waiting for you today.')).toBeVisible()
    fireEvent.change(screen.getByLabelText('Projects in the brief'), { target: { value: 'shop' } })
    await vi.waitFor(() => expect(callOp).toHaveBeenLastCalledWith('daily_brief_get', expect.objectContaining({ spaceId: 'shop' })))
  })
})
