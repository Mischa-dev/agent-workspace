import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'

import { Dialog } from '../ui'
import { Attachments } from './Attachments'
import { normalizeFiles } from './model'

// Browser Back is covered by the phone flow. Keep this test on the two
// stacked dialogs and the original keyboard target.
vi.mock('../shell/BackCloses', () => ({ default: () => null }))

afterEach(cleanup)

it('views a second picture above a task and returns to the picture that opened it', async () => {
  const files = normalizeFiles(['before.png', 'after.png'].map((name, index) => ({
    id: `019fb8b0-0000-7000-8000-00000000000${index}`, name, contentType: 'image/png', width: 200, height: 150,
  })))
  const closeTask = vi.fn()
  render(
    <Dialog detail onClose={closeTask} open title="Task">
      <Attachments files={files} />
    </Dialog>,
  )
  const task = screen.getByRole('dialog', { name: 'Task' })
  const opener = screen.getByRole('button', { name: 'Open before.png' })
  fireEvent.click(opener)
  const viewer = screen.getByRole('dialog', { name: 'before.png' })
  const close = within(viewer).getByRole('button', { name: 'Close' })
  expect(close).toHaveFocus()
  expect(task).toHaveAttribute('inert')
  fireEvent.keyDown(close, { key: 'ArrowRight' })
  expect(viewer).toHaveAccessibleName('after.png')
  expect(within(viewer).getByRole('link', { name: 'Download after.png' })).toHaveAttribute('download', 'after.png')
  expect(close).toHaveFocus()
  fireEvent.keyDown(close, { key: 'Escape' })
  await waitFor(() => expect(opener).toHaveFocus())
  expect(task).not.toHaveAttribute('inert')
  expect(closeTask).not.toHaveBeenCalled()
})
