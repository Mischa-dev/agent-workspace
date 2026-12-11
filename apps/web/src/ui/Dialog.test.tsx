import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { useState } from 'react'
import { afterEach, expect, it } from 'vitest'

import { Dialog } from './overlays'

afterEach(cleanup)

function Review() {
  const [inspecting, setInspecting] = useState(false)
  const [editing, setEditing] = useState(false)
  return (
    <>
      <button onClick={() => setInspecting(true)} type="button">Read task</button>
      <Dialog detail onClose={() => setInspecting(false)} open={inspecting} title="Task">
        <button hidden type="button">Hidden on mobile</button>
        <button onClick={() => setEditing(true)} type="button">Edit</button>
        <Dialog onClose={() => setEditing(false)} open={editing} title="Edit task">
          <input aria-label="Title" />
        </Dialog>
      </Dialog>
    </>
  )
}

it('takes one Escape per layer, skips hidden controls and gives focus back to each opener', async () => {
  render(<Review />)
  const reader = screen.getByRole('button', { name: 'Read task' })
  reader.focus()
  fireEvent.click(reader)
  const detail = screen.getByRole('dialog', { name: 'Task' })
  expect(detail).toHaveFocus()
  fireEvent.keyDown(detail, { key: 'Tab' })
  const edit = screen.getByRole('button', { name: 'Edit' })
  expect(edit).toHaveFocus()
  fireEvent.click(edit)
  const title = screen.getByRole('textbox', { name: 'Title' })
  expect(title).toHaveFocus()
  expect(detail).toHaveAttribute('inert')
  fireEvent.keyDown(title, { key: 'Escape' })
  await waitFor(() => expect(edit).toHaveFocus())
  expect(detail).not.toHaveAttribute('inert')
  fireEvent.keyDown(edit, { key: 'Escape' })
  await waitFor(() => expect(reader).toHaveFocus())
  expect(screen.queryByRole('dialog')).toBeNull()
})
