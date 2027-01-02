import { describe, expect, it } from 'vitest'

import { clampShare, compareHref, designIn, leftSlotAfter, type Compared } from './compare'

const one: Compared = { artifactId: 'one', design: null }
const two: Compared = { artifactId: 'two', design: 3 }
const older: Compared = { artifactId: 'one', design: 1 }

describe('a comparison’s address', () => {
  it('names both, and a design only where one was chosen', () => {
    expect(compareHref('space', { left: one, right: two })).toBe('/w/-/s/space/artifacts/one/compare/two?otherDesign=3')
    expect(compareHref('space', { left: older, right: one })).toBe('/w/-/s/space/artifacts/one/compare/one?design=1')
    expect(compareHref('space', { left: one, right: { artifactId: 'two', design: null } })).toBe('/w/-/s/space/artifacts/one/compare/two')
    // One that was closed leaves room for another.
    expect(compareHref('space', { left: older, right: null })).toBe('/w/-/s/space/artifacts/one/compare?design=1')
  })

  it('takes a design only when it could be one', () => {
    expect(designIn('12')).toBe(12)
    for (const value of [null, '', '0', '-1', '1.5', '1e3', 'two']) expect(designIn(value)).toBeNull()
  })
})

describe('which frame is where', () => {
  it('trades the slots when the sides are swapped, so neither frame loads again', () => {
    expect(leftSlotAfter({ left: one, right: two }, { left: two, right: one }, 'a')).toBe('b')
    expect(leftSlotAfter({ left: two, right: one }, { left: one, right: two }, 'b')).toBe('a')
    // Two designs of one artifact are two different sides.
    expect(leftSlotAfter({ left: one, right: older }, { left: older, right: one }, 'a')).toBe('b')
  })

  it('keeps them when one side changes', () => {
    expect(leftSlotAfter({ left: one, right: two }, { left: older, right: two }, 'b')).toBe('b')
    expect(leftSlotAfter({ left: one, right: two }, { left: one, right: older }, 'a')).toBe('a')
    expect(leftSlotAfter({ left: one, right: one }, { left: one, right: one }, 'a')).toBe('a')
  })

  it('keeps the one that stays when the other is closed, and when it comes back', () => {
    expect(leftSlotAfter({ left: one, right: two }, { left: two, right: null }, 'a')).toBe('b')
    expect(leftSlotAfter({ left: one, right: two }, { left: one, right: null }, 'a')).toBe('a')
    expect(leftSlotAfter({ left: two, right: null }, { left: one, right: two }, 'b')).toBe('a')
    expect(leftSlotAfter({ left: two, right: null }, { left: two, right: one }, 'b')).toBe('b')
    // The same design twice: only what was closed says which one stays.
    expect(leftSlotAfter({ left: one, right: one }, { left: one, right: null }, 'a', 'a')).toBe('b')
    expect(leftSlotAfter({ left: one, right: one }, { left: one, right: null }, 'a', 'b')).toBe('a')
  })

  it('never lets either side close up', () => {
    expect([clampShare(2), clampShare(40.4), clampShare(99)]).toEqual([25, 40, 75])
  })
})
