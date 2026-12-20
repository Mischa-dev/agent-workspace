import { describe, expect, it } from 'vitest'

import { copyAlong, fillAfter, fillEdits, fillTarget, shiftFormula, takesReference } from './sheetFill'

describe('shiftFormula', () => {
  it('moves each reference with the cell, and leaves what a $ holds', () => {
    expect(shiftFormula('=A1+B2', 1, 0)).toBe('=A2+B3')
    expect(shiftFormula('=A1+B2', 0, 2)).toBe('=C1+D2')
    expect(shiftFormula('=$A1*B$2+$C$3', 2, 2)).toBe('=$A3*D$2+$C$3')
    expect(shiftFormula('=SUM(A1:A10)/COUNT(B:B)', 0, 1)).toBe('=SUM(B1:B10)/COUNT(C:C)')
    expect(shiftFormula('=SUM(2:3)', 4, 9)).toBe('=SUM(6:7)')
  })

  it('leaves text, sheet names, function names and plain values alone', () => {
    expect(shiftFormula('="A1 is "&A1', 1, 0)).toBe('="A1 is "&A2')
    expect(shiftFormula('="say ""A1"""&B1', 1, 0)).toBe('="say ""A1"""&B2')
    expect(shiftFormula("='Q1 2026'!A1+Data!B2", 1, 1)).toBe("='Q1 2026'!B2+Data!C3")
    expect(shiftFormula('=LOG10(A1)+ATAN2(B1,C1)', 1, 0)).toBe('=LOG10(A2)+ATAN2(B2,C2)')
    expect(shiftFormula('=Q1!A1+Q2!B$1', 1, 0)).toBe('=Q1!A2+Q2!B$1')
    expect(shiftFormula('=Tax2026x+rate_1', 3, 3)).toBe('=Tax2026x+rate_1')
    expect(shiftFormula('=A1*1.5+2', 1, 0)).toBe('=A2*1.5+2')
    expect(shiftFormula('A1', 1, 0)).toBe('A1')
    expect(shiftFormula('=A1', 0, 0)).toBe('=A1')
  })

  it('says #REF! where a reference would leave the grid', () => {
    expect(shiftFormula('=A1+B5', -1, 0)).toBe('=#REF!+B4')
    expect(shiftFormula('=B2', 0, -3)).toBe('=#REF!')
    expect(shiftFormula('=A10000', 1, 0)).toBe('=#REF!')
  })
})

describe('fillAfter', () => {
  const down = { rows: 1, columns: 0 }

  it('carries on numbers that step evenly, and copies one alone', () => {
    expect(fillAfter(['1', '2'], 3, down)).toEqual(['3', '4', '5'])
    expect(fillAfter(['10', '20', '30'], 2, down)).toEqual(['40', '50'])
    expect(fillAfter(['0.5', '1.0'], 2, down)).toEqual(['1.5', '2.0'])
    expect(fillAfter(['5', '3'], 3, down)).toEqual(['1', '-1', '-3'])
    expect(fillAfter(['7'], 2, down)).toEqual(['7', '7'])
    expect(fillAfter(['1', '2', '4'], 3, down)).toEqual(['1', '2', '4'])
  })

  it('carries on dates and text that ends in a number', () => {
    expect(fillAfter(['2026-12-30'], 3, down)).toEqual(['2026-12-31', '2027-01-01', '2027-01-02'])
    expect(fillAfter(['2026-01-01', '2026-01-08'], 2, down)).toEqual(['2026-01-15', '2026-01-22'])
    expect(fillAfter(['Week 1'], 2, down)).toEqual(['Week 2', 'Week 3'])
    // One date or label alone goes back when the fill goes up or left.
    expect(fillAfter(['2026-12-20'], 2, { rows: -1, columns: 0 })).toEqual(['2026-12-19', '2026-12-18'])
    expect(fillAfter(['2026-12-20'], 1, { rows: 0, columns: -1 })).toEqual(['2026-12-19'])
    expect(fillAfter(['Week 3'], 2, { rows: -1, columns: 0 })).toEqual(['Week 2', 'Week 1'])
    expect(fillAfter(['Week 0'], 1, { rows: -1, columns: 0 })).toEqual(['Week 0'])
    expect(fillAfter(['Item 007', 'Item 009'], 2, down)).toEqual(['Item 011', 'Item 013'])
    expect(fillAfter(['Q3', 'Q2'], 3, down)).toEqual(['Q1', 'Q0', 'Q3'])
  })

  it('repeats anything else in order, and a formula follows its cell', () => {
    expect(fillAfter(['a', 'b'], 3, down)).toEqual(['a', 'b', 'a'])
    expect(fillAfter(['=A1*2'], 2, down)).toEqual(['=A2*2', '=A3*2'])
    expect(fillAfter(['=A1', 'x'], 4, down)).toEqual(['=A3', 'x', '=A5', 'x'])
    expect(fillAfter(['=A1'], 2, { rows: 0, columns: 1 })).toEqual(['=B1', '=C1'])
    expect(fillAfter(['=B5'], 2, { rows: -1, columns: 0 })).toEqual(['=B4', '=B3'])
    expect(fillAfter(['1', ''], 2, down)).toEqual(['1', ''])
    expect(fillAfter([], 2, down)).toEqual([])
  })
})

describe('takesReference', () => {
  it('is where a formula can take a cell', () => {
    expect(takesReference('=', 1)).toBe(true)
    expect(takesReference('=A1+', 4)).toBe(true)
    expect(takesReference('=SUM(', 5)).toBe(true)
    expect(takesReference('=SUM(A1, ', 9)).toBe(true)
    expect(takesReference('=A1', 3)).toBe(false)
    expect(takesReference('hello', 5)).toBe(false)
    expect(takesReference('=A1+B2', 4)).toBe(true)
  })
})

describe('filling from a block', () => {
  const sheet = new Map([
    ['1:1', '1'],
    ['2:1', '2'],
    ['1:2', '=A1*2'],
    ['2:2', '=A2*2'],
  ])
  const inputAt = (row: number, column: number) => sheet.get(`${row}:${column}`) ?? ''
  const box = { top: 1, bottom: 2, left: 1, right: 2 }

  it('goes the way the pointer went furthest, and nowhere while it is over the block', () => {
    expect(fillTarget(box, { row: 2, column: 2 })).toBeNull()
    expect(fillTarget(box, { row: 5, column: 3 })).toEqual({ top: 3, bottom: 5, left: 1, right: 2, along: { rows: 1, columns: 0 } })
    expect(fillTarget(box, { row: 3, column: 6 })).toEqual({ top: 1, bottom: 2, left: 3, right: 6, along: { rows: 0, columns: 1 } })
    expect(fillTarget({ top: 4, bottom: 5, left: 3, right: 3 }, { row: 2, column: 3 })).toEqual({ top: 2, bottom: 3, left: 3, right: 3, along: { rows: -1, columns: 0 } })
    expect(fillTarget({ top: 4, bottom: 5, left: 3, right: 3 }, { row: 4, column: 1 })).toEqual({ top: 4, bottom: 5, left: 1, right: 2, along: { rows: 0, columns: -1 } })
  })

  it('carries each column on by its own cells', () => {
    const target = fillTarget(box, { row: 4, column: 1 })
    expect(target && fillEdits(box, target, inputAt)).toEqual([
      { row: 3, column: 1, input: '3' },
      { row: 3, column: 2, input: '=A3*2' },
      { row: 4, column: 1, input: '4' },
      { row: 4, column: 2, input: '=A4*2' },
    ])
  })

  it('counts back when the fill goes up', () => {
    const numbers = (row: number) => (row === 5 ? '10' : row === 6 ? '20' : '')
    const from = { top: 5, bottom: 6, left: 1, right: 1 }
    const target = fillTarget(from, { row: 3, column: 1 })
    expect(target && fillEdits(from, target, numbers)).toEqual([
      { row: 3, column: 1, input: '-10' },
      { row: 4, column: 1, input: '0' },
    ])
  })

  it('copies the first row down, or the row above into a single row', () => {
    expect(copyAlong({ top: 1, bottom: 3, left: 1, right: 2 }, 'down', inputAt)).toEqual([
      { row: 2, column: 1, input: '1' },
      { row: 2, column: 2, input: '=A2*2' },
      { row: 3, column: 1, input: '1' },
      { row: 3, column: 2, input: '=A3*2' },
    ])
    expect(copyAlong({ top: 3, bottom: 3, left: 2, right: 2 }, 'down', inputAt)).toEqual([{ row: 3, column: 2, input: '=A3*2' }])
    expect(copyAlong({ top: 1, bottom: 1, left: 1, right: 1 }, 'down', inputAt)).toEqual([])
    expect(copyAlong({ top: 1, bottom: 1, left: 2, right: 3 }, 'right', inputAt)).toEqual([{ row: 1, column: 3, input: '=B1*2' }])
  })
})
