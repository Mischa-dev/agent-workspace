import { describe, expect, it } from 'vitest'

import { framesOf, sameFrames, stepFrame } from './frames'

const frame = (id: string, x: number, y: number, name: string | null = null, extra: Record<string, unknown> = {}) => ({
  id,
  type: 'frame',
  x,
  y,
  width: 400,
  height: 300,
  name,
  ...extra,
})

describe('a board’s frames', () => {
  it('reads row by row, left to right, though a row drawn by hand is never level', () => {
    const frames = framesOf([
      frame('c', 0, 420, 'Next'),
      frame('b', 500, 0, 'Now'),
      // A little lower than its neighbour, and still first in its row.
      frame('a', 0, 40, 'Before'),
      { id: 'note', type: 'rectangle', x: -900, y: -900, width: 10, height: 10 },
    ])
    expect(frames.map((entry) => entry.name)).toEqual(['Before', 'Now', 'Next'])
  })

  it('leaves out a removed frame and numbers the ones without a name', () => {
    const frames = framesOf([frame('a', 0, 0), frame('gone', 0, 0, 'Old', { isDeleted: true }), frame('b', 500, 0, '  '), frame('c', 1000, 0, 'Named')])
    expect(frames.map((entry) => entry.name)).toEqual(['Frame', 'Frame 2', 'Named'])
  })

  it('says when the list would draw the same', () => {
    const before = framesOf([frame('a', 0, 0, 'One')])
    expect(sameFrames(before, framesOf([frame('a', 0, 0, 'One')]))).toBe(true)
    expect(sameFrames(before, framesOf([frame('a', 0, 0, 'Renamed')]))).toBe(false)
    expect(sameFrames(before, framesOf([frame('a', 10, 0, 'One')]))).toBe(false)
  })

  it('steps to the next and the one before, and stops at either end', () => {
    const frames = framesOf([frame('a', 0, 0, 'One'), frame('b', 500, 0, 'Two'), frame('c', 1000, 0, 'Three')])
    expect(stepFrame(frames, 'a', 1)?.id).toBe('b')
    expect(stepFrame(frames, 'c', 1)?.id).toBe('c')
    expect(stepFrame(frames, 'a', -1)?.id).toBe('a')
    // The frame being shown was removed: carry on from the nearest end.
    expect(stepFrame(frames, 'gone', 1)?.id).toBe('a')
    expect(stepFrame([], 'a', 1)).toBeNull()
  })
})
