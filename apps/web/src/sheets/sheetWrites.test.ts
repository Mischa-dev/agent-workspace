import { describe, expect, it } from 'vitest'

import type { SheetChange } from './api'
import { rebased } from './sheetWrites'

const block = (ifRevision: number): SheetChange => ({ type: 'block', tab: 't', row: 1, column: 1, rows: [['a', 'b']], ifRevision })
const cell = (ifRevision: number): SheetChange => ({ type: 'cell', tab: 't', row: 1, column: 1, input: 'a', ifRevision })
const seen = (revisions: Record<string, number>) => (_tab: string, row: number, column: number) => revisions[`${row}:${column}`] ?? 0

describe('rebased', () => {
  it('moves a block over this screen’s own writes to its cells', () => {
    // A1 was written by this screen at 11, straight after the block was made at 10.
    expect(rebased(block(10), seen({ '1:1': 11, '1:2': 4 }), new Set([11]))).toEqual(block(11))
    // Two of its own in a row.
    expect(rebased(block(10), seen({ '1:1': 12, '1:2': 11 }), new Set([11, 12]))).toEqual(block(12))
    // Nothing newer: as it was.
    expect(rebased(block(10), seen({ '1:1': 9 }), new Set([9]))).toEqual(block(10))
  })

  it('leaves a block as made when someone else wrote in between', () => {
    // B1 changed elsewhere at 11 (not read here yet); this screen wrote A1 at 12.
    // Moving the block to 12 would write over their B1 unseen.
    expect(rebased(block(10), seen({ '1:1': 12, '1:2': 4 }), new Set([12]))).toEqual(block(10))
    // A cell of the block that someone else changed, as this screen read it.
    expect(rebased(block(10), seen({ '1:1': 11, '1:2': 12 }), new Set([11]))).toEqual(block(10))
  })

  it('moves one cell to this screen’s last write to it, and no further', () => {
    expect(rebased(cell(10), seen({ '1:1': 12 }), new Set([12]))).toEqual(cell(12))
    expect(rebased(cell(10), seen({ '1:1': 12 }), new Set([11]))).toEqual(cell(10))
    const style: SheetChange = { type: 'cell', tab: 't', row: 1, column: 1, input: 'a' }
    expect(rebased(style, seen({ '1:1': 12 }), new Set([12]))).toBe(style)
  })
})
