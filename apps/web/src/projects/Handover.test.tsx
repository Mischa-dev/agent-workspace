import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { MemoryRouter } from 'react-router-dom'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'

import { callOp } from '../api/ops'
import { openDm, useDirectOverview } from '../direct/api'
import { Handover } from './Handover'

vi.mock('../api/ops', () => ({ callOp: vi.fn() }))
vi.mock('../direct/api', () => ({ directQueryKey: ['direct'], openDm: vi.fn(), useDirectOverview: vi.fn() }))

const agent = (id: string, displayName: string) => ({ id, displayName, handle: id, kind: 'external_agent' })

beforeEach(() => {
  window.localStorage.clear()
  vi.mocked(useDirectOverview).mockReturnValue({
    data: {
      organizationId: 'w-1',
      conversations: [],
      people: [agent('a-off', 'Off'), agent('a-1', 'Asleep'), agent('a-2', 'Ready'), { ...agent('p-1', 'Dana'), kind: 'human' }],
      agents: { 'a-off': { reach: 'off' }, 'a-1': { reach: 'asleep' }, 'a-2': { reach: 'online' } },
    },
  } as unknown as ReturnType<typeof useDirectOverview>)
  vi.mocked(openDm).mockResolvedValue('c-1')
})
afterEach(() => {
  cleanup()
  vi.clearAllMocks()
})

it('hands work to the agent that is ready, and sending again after a lost answer never says it twice', async () => {
  vi.mocked(callOp).mockRejectedValueOnce(new Error('offline')).mockRejectedValueOnce(new Error('offline')).mockResolvedValue({ conversationId: 'c-1' } as never)
  render(
    <QueryClientProvider client={new QueryClient()}>
      <MemoryRouter>
        <Handover />
      </MemoryRouter>
    </QueryClientProvider>,
  )
  expect(screen.getByRole('button', { name: 'Who does it: Ready' })).toBeTruthy()
  const box = screen.getByLabelText('What needs doing?')
  fireEvent.change(box, { target: { value: 'Fix the build' } })
  fireEvent.keyDown(box, { key: 'Enter' })
  await waitFor(() => expect(box.hasAttribute('disabled')).toBe(false))
  expect((box as HTMLTextAreaElement).value).toBe('Fix the build')
  fireEvent.keyDown(box, { key: 'Enter' })
  await waitFor(() => expect(callOp).toHaveBeenCalledTimes(2))
  await waitFor(() => expect(box.hasAttribute('disabled')).toBe(false))

  const [first, second] = vi.mocked(callOp).mock.calls
  expect(openDm).toHaveBeenCalledWith('a-2', 'w-1')
  expect(first[1]).toEqual({ conversationId: 'c-1', text: 'Fix the build' })
  expect(second[2]?.requestId).toBe(first[2]?.requestId)

  fireEvent.change(box, { target: { value: 'Fix the tests' } })
  fireEvent.keyDown(box, { key: 'Enter' })
  await waitFor(() => expect(callOp).toHaveBeenCalledTimes(3))
  expect(vi.mocked(callOp).mock.calls[2][2]?.requestId).not.toBe(first[2]?.requestId)
})
