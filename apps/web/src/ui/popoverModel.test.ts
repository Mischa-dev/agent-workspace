import { describe, expect, it } from 'vitest'

import { popoverPosition } from './popoverModel'

describe('floating controls in the visible viewport', () => {
  const view = { top: 140, left: 12, width: 390, height: 380 }
  const size = { width: 240, height: 160 }

  it('opens above a control beside the keyboard and clamps both horizontal edges', () => {
    const right = new DOMRect(338, 430, 44, 44)
    expect(popoverPosition(right, size, 'bottom-start', view)).toEqual({ top: 264, left: 154 })
    const left = new DOMRect(24, 154, 44, 44)
    expect(popoverPosition(left, size, 'top', view)).toEqual({ top: 204, left: 20 })
  })

  it('flips a side menu to the left and keeps it above the bottom edge', () => {
    const corner = new DOMRect(348, 460, 40, 40)
    expect(popoverPosition(corner, size, 'right-start', view)).toEqual({ top: 352, left: 102 })
  })
})
