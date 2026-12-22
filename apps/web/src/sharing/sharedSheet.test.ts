import { describe, expect, it } from 'vitest'

import { cellText, columnName, gridOf } from './sharedSheet'

describe('a shared sheet', () => {
  it('names columns as a sheet does', () => {
    expect([1, 26, 27, 52, 53, 702, 703].map(columnName)).toEqual(['A', 'Z', 'AA', 'AZ', 'BA', 'ZZ', 'AAA'])
  })

  it('lays sparse cells out by row and column', () => {
    const grid = gridOf(
      {
        name: 'Costs',
        rows: 3,
        columns: 2,
        cells: [
          { row: 1, column: 1, text: 'Item', numeric: false },
          { row: 3, column: 2, text: '1,280', numeric: true },
        ],
      },
      500,
      50,
    )
    expect(grid.columns).toEqual(['A', 'B'])
    expect(grid.rows.map((row) => row.cells.map((cell) => cell?.text ?? ''))).toEqual([
      ['Item', ''],
      ['', ''],
      ['', '1,280'],
    ])
    expect(grid.cut).toBe(false)
  })

  it('groups a plain number and leaves a formatted one as the sheet wrote it', () => {
    expect(cellText({ row: 1, column: 1, text: '7010', numeric: true })).toBe((7010).toLocaleString())
    expect(cellText({ row: 1, column: 1, text: '$7,010.00', numeric: true })).toBe('$7,010.00')
    expect(cellText({ row: 1, column: 1, text: '2024', numeric: false })).toBe('2024')
  })

  it('draws only the start of a big tab and says so', () => {
    const grid = gridOf({ name: 'Big', rows: 9000, columns: 120, cells: [{ row: 9000, column: 120, text: 'far', numeric: false }] }, 500, 50)
    expect(grid.rows).toHaveLength(500)
    expect(grid.columns).toHaveLength(50)
    expect(grid.cut).toBe(true)
  })
})
