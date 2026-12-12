import { render, screen } from '@testing-library/react'
import { describe, expect, it } from 'vitest'

import type { ReplyRequest } from '../conversations/types'
import { joinsChoice, roomReplyLines, type Room } from './room'
import { RoomLine } from './RoomLine'

const room = (over: Partial<Room>): Room => ({ answers: 6, members: [], mood: 'normal', open: false, wakes: 8, ...over })
const noop = () => Promise.resolve()

describe('a casual group', () => {
  it('keeps "only when named" apart from every other choice', () => {
    expect(joinsChoice(0)).toBe(0)
    expect(joinsChoice(1)).toBe(20)
    expect(joinsChoice(50)).toBe(50)
    expect(joinsChoice(100)).toBe(85)
  })

  it('shows under a message only who is writing', () => {
    const request = (status: ReplyRequest['status']) => ({ id: status, status }) as ReplyRequest
    const lines = roomReplyLines(['pending', 'claimed', 'passed', 'expired', 'cancelled', 'released'].map((status) => request(status as ReplyRequest['status'])))
    expect(lines.map((line) => line.status)).toEqual(['claimed'])
  })

  it('offers Stop while a round is going and a way to ask for more after it', () => {
    const { rerender } = render(<RoomLine onMore={noop} onStop={noop} room={room({ open: true })} waiting={false} />)
    expect(screen.getByRole('button', { name: 'Stop' })).toBeTruthy()
    rerender(<RoomLine onMore={noop} onStop={noop} room={room({ lastRound: 'answered' })} waiting={false} />)
    expect(screen.getByRole('button', { name: 'Anyone else?' })).toBeTruthy()
    expect(screen.queryByText(/Nobody/)).toBeNull()
  })

  it('says when nobody picked a message up instead of implying they stayed quiet', () => {
    const { rerender } = render(<RoomLine onMore={noop} onStop={noop} room={room({ lastRound: 'unreached' })} waiting={false} />)
    expect(screen.getByText('Nobody picked this up. They may not be connected.')).toBeTruthy()
    expect(screen.getByRole('button', { name: 'Ask again' })).toBeTruthy()
    rerender(<RoomLine onMore={noop} onStop={noop} room={room({ lastRound: 'passed' })} waiting={false} />)
    expect(screen.getByText('Nobody had anything to add.')).toBeTruthy()
  })

  it('shows nothing with the setting off, or before anyone has written', () => {
    const { container, rerender } = render(<RoomLine onMore={noop} onStop={noop} room={room({ mood: 'off', lastRound: 'answered' })} waiting={false} />)
    expect(container.textContent).toBe('')
    rerender(<RoomLine onMore={noop} onStop={noop} room={room({})} waiting={false} />)
    expect(container.textContent).toBe('')
  })
})
