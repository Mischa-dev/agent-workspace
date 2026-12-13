import { cleanup, fireEvent, render, screen } from '@testing-library/react'
import { MemoryRouter, useLocation, useNavigate } from 'react-router-dom'
import { afterEach, expect, it } from 'vitest'

import { sheetMarker } from '../shell/mobileNavigation'
import { useConversationPanel } from './useConversationPanel'

afterEach(cleanup)

function Conversation() {
  const { contextHistory, showPanel } = useConversationPanel()
  const { pathname, search, state } = useLocation()
  const navigate = useNavigate()
  return (
    <>
      <output aria-label="Address">{pathname}{search}</output>
      <output aria-label="Panel">{contextHistory}</output>
      <output aria-label="Back entry">{sheetMarker({ usr: state })}</output>
      <button onClick={() => showPanel('threads', 'all')} type="button">Threads</button>
      <button onClick={() => showPanel('thread', 't1')} type="button">Read thread</button>
      <button onClick={() => showPanel('thread', null)} type="button">Close</button>
      <button onClick={() => navigate(-1)} type="button">Back</button>
    </>
  )
}

const click = (name: string) => fireEvent.click(screen.getByRole('button', { name }))
const address = () => screen.getByLabelText('Address')

it('keeps one entry from list to thread and avoids reopening on Back after Close', () => {
  render(
    <MemoryRouter initialEntries={['/list', '/conversation?tab=notes']}>
      <Conversation />
    </MemoryRouter>,
  )
  click('Close')
  click('Threads')
  expect(screen.getByLabelText('Panel')).toHaveTextContent('route')
  click('Read thread')
  expect(address()).toHaveTextContent('/conversation?tab=notes&thread=t1')
  expect(address()).not.toHaveTextContent('threads=all')
  click('Close')
  expect(address()).toHaveTextContent(/^\/conversation\?tab=notes$/)
  click('Back')
  expect(address()).toHaveTextContent('/list')
})

it('closes a pasted link in place without leaving the conversation or discarding its other parameters', () => {
  render(
    <MemoryRouter initialEntries={['/list', '/conversation?thread=t1&tab=notes']}>
      <Conversation />
    </MemoryRouter>,
  )
  expect(screen.getByLabelText('Panel')).toHaveTextContent('temporary')
  click('Close')
  expect(address()).toHaveTextContent(/^\/conversation\?tab=notes$/)
  click('Back')
  expect(address()).toHaveTextContent('/list')
})

it('keeps the Back handler through the router render that restores a pasted panel on desktop', () => {
  render(
    <MemoryRouter initialEntries={[
      '/conversation?tab=notes&threads=all',
      { pathname: '/conversation', search: '?tab=notes&thread=t1', state: { conversationSheet: 'list' } },
    ]}>
      <Conversation />
    </MemoryRouter>,
  )
  click('Back')
  expect(address()).toHaveTextContent('/conversation?tab=notes&threads=all')
  expect(screen.getByLabelText('Panel')).toHaveTextContent('replaced')
  click('Close')
  expect(address()).toHaveTextContent(/^\/conversation\?tab=notes$/)
  expect(screen.getByLabelText('Panel')).toBeEmptyDOMElement()
})

it('keeps the shell in charge when a pasted list becomes a thread on a phone', () => {
  const original: unknown = window.history.state
  try {
    render(
      <MemoryRouter initialEntries={['/list', '/conversation?threads=all&tab=notes']}>
        <Conversation />
      </MemoryRouter>,
    )
    window.history.replaceState({ awSheet: 'list' }, '')
    click('Read thread')
    expect(screen.getByLabelText('Panel')).toHaveTextContent('replaced')
    expect(screen.getByLabelText('Back entry')).toHaveTextContent('list')
    expect(sheetMarker({ awSheet: 'inner', usr: { conversationSheet: 'list' } })).toBe('inner')

    // The shell calls Close on the original entry after a browser Back.
    window.history.replaceState(null, '')
    click('Close')
    expect(address()).toHaveTextContent(/^\/conversation\?tab=notes$/)
    expect(screen.getByLabelText('Back entry')).toBeEmptyDOMElement()
    click('Back')
    expect(address()).toHaveTextContent('/list')
  } finally {
    window.history.replaceState(original, '')
  }
})
