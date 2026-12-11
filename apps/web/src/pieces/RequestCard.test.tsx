import { cleanup, render, screen } from '@testing-library/react'
import { afterEach, expect, it } from 'vitest'

import { RequestCard, type RequestCardData } from './RequestCard'

afterEach(cleanup)

const approval: RequestCardData = {
  id: 'retry-review',
  title: 'Move the import to Ready?',
  detail: 'Both passes produced the same totals.',
  kind: 'approval',
  status: 'open',
  options: [{ id: 'approve', label: 'Approve' }, { id: 'deny', label: 'Decline' }],
  allowText: false,
}

it('marks only an open request this reader can answer for attention', () => {
  const { rerender } = render(<RequestCard canAnswer={false} request={approval} />)
  const question = screen.getByRole('region', { name: approval.title })
  expect(question).toHaveTextContent('Both passes produced the same totals.')
  expect(question).not.toHaveAttribute('data-attention')
  expect(screen.queryByText('Needs you')).toBeNull()
  expect(screen.queryByRole('button')).toBeNull()

  rerender(<RequestCard canAnswer request={approval} />)
  expect(question).toHaveAttribute('data-attention')
  expect(screen.getByText('Needs you')).toBeVisible()
  expect(screen.getByRole('button', { name: 'Approve' })).toBeEnabled()

  rerender(<RequestCard canAnswer request={{ ...approval, status: 'answered', answer: { label: 'Approved' } }} />)
  expect(question).not.toHaveAttribute('data-attention')
  expect(question).toHaveTextContent('Answered: Approved')
  expect(screen.queryByRole('button')).toBeNull()
})
