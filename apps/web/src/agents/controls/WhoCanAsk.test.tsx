import { cleanup, fireEvent, render, screen } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { useState } from 'react'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'

import type { Asker } from './model'
import { Askers } from './WhoCanAsk'

const people = [
  { id: 'a-mara', name: 'Mara', handle: 'mara', kind: 'human' },
  { id: 'a-finch', name: 'Finch', handle: 'finch', kind: 'external_agent' },
  { id: 'a-rook', name: 'Rook', handle: 'rook', kind: 'external_agent' },
]

function Chooser() {
  const [askers, setAskers] = useState<Asker[]>([])
  return <Askers agentId="a-rook" agentName="Rook" askers={askers} disabled={false} onChange={setAskers} />
}
const chosen = () => screen.queryAllByRole('button', { name: /^Remove / }).map((button) => button.getAttribute('aria-label'))

beforeEach(() => {
  vi.stubGlobal(
    'fetch',
    vi.fn(() => Promise.resolve(new Response(JSON.stringify({ outcome: 'ok', value: { people } }), { status: 200, headers: { 'content-type': 'application/json' } }))),
  )
})

afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

it('takes people and agents alike, never the agent itself, and says when there is nobody', async () => {
  render(
    <QueryClientProvider client={new QueryClient()}>
      <Chooser />
    </QueryClientProvider>,
  )
  expect(screen.getByText('Nobody yet, so only whoever manages it can ask.')).toBeVisible()
  fireEvent.click(screen.getByRole('button', { name: 'Choose people and agents' }))
  fireEvent.click(await screen.findByRole('option', { name: /Mara/ }))
  fireEvent.click(screen.getByRole('option', { name: /Finch/ }))
  expect(screen.queryByRole('option', { name: /Rook/ })).not.toBeInTheDocument()
  expect(chosen()).toEqual(['Remove Mara', 'Remove Finch'])

  fireEvent.click(screen.getByRole('button', { name: 'Remove Mara' }))
  expect(chosen()).toEqual(['Remove Finch'])
})
