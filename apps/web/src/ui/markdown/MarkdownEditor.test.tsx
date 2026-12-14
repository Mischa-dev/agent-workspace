import { cleanup, fireEvent, render, screen } from '@testing-library/react'
import { useState } from 'react'
import { MemoryRouter } from 'react-router-dom'
import { afterEach, describe, expect, it } from 'vitest'

import { MarkdownEditor } from './MarkdownEditor'

function Harness({ initial }: { initial: string }) {
  const [value, setValue] = useState(initial)
  return (
    <MemoryRouter>
      <MarkdownEditor label="Description" onChange={setValue} value={value} />
    </MemoryRouter>
  )
}

describe('MarkdownEditor', () => {
  afterEach(cleanup)

  it('keeps composition in the field and moves the Tab stop with keyboard focus', () => {
    render(<Harness initial="Delivery" />)
    const field = screen.getByRole('textbox', { name: 'Description' })
    fireEvent.keyDown(field, { key: 'b', ctrlKey: true, isComposing: true })
    expect(field).toHaveValue('Delivery')
    const bold = screen.getByRole('button', { name: 'Bold' })
    const italic = screen.getByRole('button', { name: 'Italic' })
    expect(bold.tabIndex).toBe(0)
    expect(italic.tabIndex).toBe(-1)
    fireEvent.keyDown(bold, { key: 'ArrowRight', isComposing: true })
    expect(italic).not.toHaveFocus()
    fireEvent.keyDown(bold, { key: 'ArrowRight' })
    expect(italic).toHaveFocus()
    expect(italic.tabIndex).toBe(0)
    expect(bold.tabIndex).toBe(-1)
  })

  it('formats the selection from the toolbar and shortcuts, and previews', () => {
    render(<Harness initial="ship it" />)
    const field = screen.getByRole('textbox', { name: 'Description' }) as HTMLTextAreaElement

    field.setSelectionRange(0, 4)
    fireEvent.click(screen.getByRole('button', { name: 'Bold' }))
    expect(field.value).toBe('**ship** it')
    expect(field.value.slice(field.selectionStart, field.selectionEnd)).toBe('ship')

    fireEvent.keyDown(field, { key: 'b', ctrlKey: true })
    expect(field.value).toBe('ship it')

    fireEvent.click(screen.getByRole('button', { name: 'Checklist' }))
    expect(field.value).toBe('- [ ] ship it')

    fireEvent.click(screen.getByRole('radio', { name: 'Preview' }))
    expect(screen.getByRole('checkbox', { name: 'Not done' })).toBeDisabled()
    expect(screen.queryByRole('toolbar')).toBeNull()
  })
})
