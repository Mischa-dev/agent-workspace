import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'

import { opKey } from '../../api/ops'
import type { WorkspaceMember } from './api'
import { UsualMembers } from './UsualMembers'

const callOp = vi.hoisted(() => vi.fn())
vi.mock('../../api/ops', async (original) => ({
  ...(await original<typeof import('../../api/ops')>()),
  callOp: (name: string, input: unknown, options: unknown) => callOp(name, input, options),
}))

afterEach(cleanup)

const rook = { accountId: 'rook', name: 'Rook', handle: 'rook', kind: 'external_agent', role: 'member' }
const member = (actorId: string, displayName: string, enabled = true) =>
  ({ actorId, displayName, handle: actorId, kind: 'human', enabled }) as WorkspaceMember

it('adds someone to every new project, changes their role and stops adding them', async () => {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false, staleTime: Infinity } } })
  client.setQueryData(opKey('usual_member_list', {}, 'org'), { members: [rook] })
  render(
    <QueryClientProvider client={client}>
      <UsualMembers agentsOn members={[member('rook', 'Rook'), member('cy', 'Cy'), member('gone', 'Gone', false)]} workspaceId="org" />
    </QueryClientProvider>,
  )
  // Only members who aren't on the list yet can be added.
  const picker = screen.getByLabelText('Person or agent')
  expect(within(picker).getAllByRole('option').map((option) => option.textContent)).toEqual(['Choose a member', 'Cy (@cy)'])

  const cy = { ...rook, accountId: 'cy', name: 'Cy', handle: 'cy', kind: 'human', role: 'viewer' }
  callOp.mockResolvedValueOnce({ members: [cy, rook] })
  fireEvent.change(picker, { target: { value: 'cy' } })
  fireEvent.change(screen.getByLabelText('Role'), { target: { value: 'viewer' } })
  fireEvent.click(screen.getByRole('button', { name: 'Add to new projects' }))
  expect(await screen.findByLabelText('Role for Cy in new projects')).toHaveValue('viewer')
  expect(callOp).toHaveBeenLastCalledWith('usual_member_set', { account: 'cy', role: 'viewer' }, { workspaceId: 'org' })

  callOp.mockResolvedValueOnce({ members: [cy] })
  fireEvent.click(screen.getByRole('button', { name: 'Stop adding Rook to new projects' }))
  await waitFor(() => expect(screen.queryByLabelText('Role for Rook in new projects')).toBeNull())
  expect(callOp).toHaveBeenLastCalledWith('usual_member_remove', { account: 'rook' }, { workspaceId: 'org' })
})
