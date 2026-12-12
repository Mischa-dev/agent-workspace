import { cleanup, fireEvent, render, screen } from '@testing-library/react'
import { afterEach, expect, it } from 'vitest'

import { experienceFrom, normalizeEffective } from '../experience/layout'
import { readListState } from '../work-items/listModel'
import { TaskViewOptions } from './TaskViewOptions'

afterEach(cleanup)

it('keeps a saved grouping readable without offering hidden fields for a new grouping', () => {
  const experience = experienceFrom(normalizeEffective({ hidden: ['task.labels', 'task.priority'] }))
  let state = readListState(new URLSearchParams('view=board&columnsBy=label&lanes=assignee'))
  const options = () => (
    <TaskViewOptions customFields={[]} experience={experience} state={state} update={(change) => { state = change(state) }} />
  )
  const { rerender } = render(options())
  const columns = screen.getByRole('combobox', { name: 'Columns' })
  expect(columns).toHaveValue('label')
  expect(screen.queryByRole('option', { name: /priority/i })).toBeNull()

  // Reusing the lane field for columns clears the redundant grouping.
  fireEvent.change(columns, { target: { value: 'assignee' } })
  rerender(options())
  expect(columns).toHaveValue('assignee')
  expect(screen.getByRole('combobox', { name: 'Swimlanes' })).toHaveValue('none')
  expect(screen.queryByRole('option', { name: 'Columns by label' })).toBeNull()
})
