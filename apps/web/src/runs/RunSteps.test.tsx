import { cleanup, fireEvent, render, screen } from '@testing-library/react'
import { afterEach, expect, it } from 'vitest'

import { RunSteps } from './RunSteps'

afterEach(cleanup)

it('keeps the failure and truncation visible when the output is folded', () => {
  const step = {
    createdAt: '2026-09-20T13:05:00Z',
    id: 'step-1',
    kind: 'command_completed',
    payload: { command: 'check imports', output: 'Invoice missing\n', exitCode: 1, truncated: true },
    summary: 'Checked the report',
  }
  render(<RunSteps hidden={0} steps={[step]} />)
  expect(screen.getByText('Failed with exit code 1')).toBeVisible()
  expect(screen.getByText('The output was cut short.')).toBeVisible()
  expect(screen.queryByText('Invoice missing')).toBeNull()
  const show = screen.getByRole('button', { name: 'Show output (1 line)', expanded: false })
  show.focus()
  fireEvent.click(show)
  expect(screen.getByRole('region', { name: 'Command output' })).toHaveTextContent('Invoice missing')
  expect(show).toHaveAttribute('aria-expanded', 'true')
  fireEvent.click(screen.getByRole('button', { name: 'Hide output' }))
  expect(screen.queryByText('Invoice missing')).toBeNull()
  expect(show).toHaveFocus()
})
