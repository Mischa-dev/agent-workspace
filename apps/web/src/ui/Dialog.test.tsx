import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { StrictMode, useState } from 'react'
import { afterEach, expect, it } from 'vitest'

import { CommandMenu } from './commandMenu'
import { Dialog } from './overlays'
import { Popover } from './Popover'

afterEach(cleanup)

function Search() {
  const [open, setOpen] = useState(false)
  return (
    <>
      <input aria-label="Search" onKeyDown={(event) => {
        if (event.ctrlKey && event.key === 'k') setOpen(true)
      }} />
      {open ? <CommandMenu items={[]} label="Commands" onClose={() => setOpen(false)} /> : null}
    </>
  )
}

it('restores the original search field when Strict Mode replays the menu effects', () => {
  render(<StrictMode><Search /></StrictMode>)
  const search = screen.getByRole('textbox', { name: 'Search' })
  search.focus()
  fireEvent.keyDown(search, { key: 'k', ctrlKey: true })
  const menu = screen.getByRole('combobox', { name: 'Commands' })
  expect(menu).toHaveFocus()
  fireEvent.keyDown(menu, { key: 'Escape' })
  expect(search).toHaveFocus()
})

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
          <div hidden><input aria-label="Hidden title" data-autofocus /></div>
          <input aria-label="Unavailable title" disabled />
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
  fireEvent.keyDown(title, { key: 'Escape', isComposing: true })
  expect(title).toHaveFocus()
  expect(detail).toHaveAttribute('inert')
  fireEvent.keyDown(title, { key: 'Escape' })
  await waitFor(() => expect(edit).toHaveFocus())
  expect(detail).not.toHaveAttribute('inert')
  fireEvent.keyDown(edit, { key: 'Escape' })
  await waitFor(() => expect(reader).toHaveFocus())
  expect(screen.queryByRole('dialog')).toBeNull()
})

function Picker() {
  const [anchor, setAnchor] = useState<HTMLButtonElement | null>(null)
  return (
    <Dialog onClose={() => undefined} open title="Assign task">
      <button onClick={(event) => setAnchor(event.currentTarget)} type="button">Pick someone</button>
      <Popover anchor={anchor} label="People" onClose={() => setAnchor(null)} open={Boolean(anchor)}>
        <input aria-label="Hidden input" hidden />
        <input aria-label="Find someone" />
        <button type="button">Clear</button>
      </Popover>
    </Dialog>
  )
}

it('keeps composition in a picker and wraps past its last control inside the parent dialog', async () => {
  render(<Picker />)
  fireEvent.click(screen.getByRole('button', { name: 'Pick someone' }))
  const field = screen.getByRole('textbox', { name: 'Find someone' })
  await waitFor(() => expect(field).toHaveFocus())
  fireEvent.keyDown(field, { key: 'Escape', isComposing: true })
  expect(field).toHaveFocus()
  expect(fireEvent.keyDown(field, { key: 'Tab' })).toBe(true)
  const last = screen.getByRole('button', { name: 'Clear' })
  last.focus()
  fireEvent.keyDown(last, { key: 'Tab' })
  expect(screen.queryByRole('dialog', { name: 'People' })).toBeNull()
  expect(screen.getByRole('button', { name: 'Close' })).toHaveFocus()
})
