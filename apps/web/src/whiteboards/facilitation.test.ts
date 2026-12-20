import { describe, expect, it } from 'vitest'

import { clockText, timerLeft, votersText, votesText } from './facilitation'

describe('a board’s timer and votes in words', () => {
  it('counts down from what the server said was left, by this screen’s own clock', () => {
    const readAt = 1_000_000
    expect(timerLeft(300, readAt, readAt)).toBe(300)
    expect(timerLeft(300, readAt, readAt + 1_500)).toBe(299)
    expect(timerLeft(2, readAt, readAt + 5_000)).toBe(-3)
  })

  it('writes the time left as a clock', () => {
    expect(clockText(245)).toBe('4:05')
    expect(clockText(59)).toBe('0:59')
    expect(clockText(3729)).toBe('1:02:09')
    expect(clockText(-4)).toBe('0:00')
  })

  it('says how many votes are left and how many have voted', () => {
    expect(votesText(3, 3)).toBe('You have 3 votes')
    expect(votesText(1, 1)).toBe('You have one vote')
    expect(votesText(1, 3)).toBe('You have one vote left')
    expect(votesText(2, 3)).toBe('You have 2 votes left')
    expect(votesText(0, 3)).toBe('You’ve used all your votes')
    expect(votersText(0)).toBe('Nobody has voted yet')
    expect(votersText(1)).toBe('One person has voted')
    expect(votersText(4)).toBe('4 people have voted')
  })
})
