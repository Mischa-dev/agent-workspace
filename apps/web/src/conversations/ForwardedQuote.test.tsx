import { cleanup, render, screen } from '@testing-library/react'
import { MemoryRouter } from 'react-router-dom'
import { afterEach, describe, expect, it } from 'vitest'

import { ForwardedQuote } from './ForwardedQuote'
import { readForwarded } from './quotedMessage'

afterEach(cleanup)

const id = '019fb8b0-0000-7000-8000-0000000000f1'

function view(value: unknown) {
  return render(
    <MemoryRouter>
      <ForwardedQuote value={value} />
    </MemoryRouter>,
  )
}

describe('ForwardedQuote (AWD-323)', () => {
  it('shows a copy its forwarder shared, marked as shared and with no link back', () => {
    view({
      messageId: id,
      available: false,
      shared: true,
      authorName: 'Wren',
      place: '#launch',
      text: 'Ship the beta on Friday.',
      createdAt: '2026-12-15T10:00:00.000Z',
      href: '/w/-/s/x/channels/y#message-1',
    })
    expect(screen.getByText('Ship the beta on Friday.')).toBeTruthy()
    expect(screen.getByText('Wren')).toBeTruthy()
    expect(screen.getByText('in #launch')).toBeTruthy()
    expect(screen.getByText(/You can’t open the original/)).toBeTruthy()
    expect(screen.queryByRole('link')).toBeNull()
  })

  it('says a forward that shared nothing came from somewhere you can’t see', () => {
    view({ messageId: id, available: false, text: 'never shown' })
    expect(screen.getByText(/Its text wasn’t shared/)).toBeTruthy()
    expect(screen.queryByText('never shown')).toBeNull()
  })

  it('says a withdrawn copy is gone', () => {
    view({ messageId: id, available: false, shared: true, removed: true, authorName: 'Wren', place: 'a DM' })
    expect(screen.getByText('The original was removed.')).toBeTruthy()
  })

  it('keeps a link only for an original you can see', () => {
    const live = readForwarded({ messageId: id, available: true, shared: true, text: 'Hi', href: '/messages/dm#message-1' })
    expect(live?.href).toBe('/messages/dm#message-1')
    const copy = readForwarded({ messageId: id, available: false, shared: true, text: 'Hi', href: '/messages/dm#message-1' })
    expect(copy?.href).toBeNull()
    expect(copy?.text).toBe('Hi')
  })
})
