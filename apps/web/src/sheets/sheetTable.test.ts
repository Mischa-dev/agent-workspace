import { describe, expect, it } from 'vitest'

import { columnRule, guessType, outside, suggestedName, tableChanges, tableColumns } from './sheetTable'

describe('a table on a sheet', () => {
  it('reads a column’s type from its cells', () => {
    expect(guessType(['12', '1,200.50', '$5', '10%', ''])).toEqual({ type: 'number', choices: [] })
    expect(guessType(['2026-12-20', '2027-01-03'])).toEqual({ type: 'date', choices: [] })
    expect(guessType(['TRUE', 'false'])).toEqual({ type: 'checkbox', choices: [] })
    expect(guessType(['Open', 'Done', 'open', 'Done', 'Open', 'Done'])).toEqual({ type: 'list', choices: ['Open', 'Done'] })
    expect(guessType(['Rent', 'Power', 'Water'])).toEqual({ type: 'text', choices: [] })
    // A formula says nothing of what is typed there, and an empty column is text.
    expect(guessType(['=A1*2', '4'])).toEqual({ type: 'number', choices: [] })
    expect(guessType(['', ''])).toEqual({ type: 'text', choices: [] })
  })

  const sheet = new Map([
    ['1:1', 'Item'], ['1:2', 'Cost'], ['1:3', 'Paid'],
    ['2:1', 'Rent'], ['2:2', '1200'], ['2:3', 'TRUE'],
    ['3:1', 'Power'], ['3:2', '80'], ['3:3', 'FALSE'],
  ])
  const inputAt = (row: number, column: number) => sheet.get(`${row}:${column}`) ?? ''
  const range = { top: 1, bottom: 20, left: 1, right: 3 }

  it('names each column by its header', () => {
    expect(tableColumns(range, inputAt)).toEqual([
      { column: 1, header: 'Item', type: 'text', choices: [] },
      { column: 2, header: 'Cost', type: 'number', choices: [] },
      { column: 3, header: 'Paid', type: 'checkbox', choices: [] },
    ])
  })

  it('holds each typed column to its type under the header, and leaves other rules alone', () => {
    const columns = tableColumns(range, inputAt)
    const elsewhere = { range: 'F2:F9', allow: 'number' as const }
    const replaced = { range: 'B2:B9', allow: 'date' as const }
    expect(tableChanges({ id: 'tab', frozenRows: 0, validations: [elsewhere, replaced] }, range, columns, true)).toEqual([
      { type: 'format', tab: 'tab', rows: [1, 1], columns: [1, 3], look: { bold: true } },
      { type: 'freezeRows', tab: 'tab', rows: 1 },
      {
        type: 'validations',
        tab: 'tab',
        rules: [elsewhere, { range: 'B2:B20', allow: 'number', hint: 'Cost is a number.' }, { range: 'C2:C20', allow: 'checkbox' }],
      },
    ])
    // A table that starts lower freezes nothing, and one of text columns writes no rules.
    expect(tableChanges({ id: 'tab', frozenRows: 0 }, { top: 4, bottom: 9, left: 1, right: 1 }, [{ column: 1, header: 'Item', type: 'text', choices: [] }], true)).toEqual([
      { type: 'format', tab: 'tab', rows: [4, 4], columns: [1, 1], look: { bold: true } },
    ])
  })

  it('cuts a rule that reaches past the table, so no cell answers to two', () => {
    const columns = tableColumns(range, inputAt)
    // A number rule down column B past the table, and one across row 5 through it.
    const longer = { range: 'B2:B100', allow: 'number' as const, hint: 'A number.' }
    const across = { range: 'A5:F5', allow: 'date' as const, strict: false }
    const changes = tableChanges({ id: 'tab', frozenRows: 1, validations: [longer, across] }, range, columns, true)
    expect(changes[1]).toEqual({
      type: 'validations',
      tab: 'tab',
      rules: [
        { ...longer, range: 'B21:B100' },
        { ...across, range: 'D5:F5' },
        { range: 'B2:B20', allow: 'number', hint: 'Cost is a number.' },
        { range: 'C2:C20', allow: 'checkbox' },
      ],
    })
    // A rule over a text column of the table is taken off it too.
    const text = [{ column: 1, header: 'Item', type: 'text' as const, choices: [] }]
    expect(tableChanges({ id: 'tab', frozenRows: 1, validations: [{ range: 'A1:A30', allow: 'number' }] }, { top: 1, bottom: 20, left: 1, right: 1 }, text, true)[1]).toEqual({
      type: 'validations',
      tab: 'tab',
      rules: [
        { range: 'A1:A1', allow: 'number' },
        { range: 'A21:A30', allow: 'number' },
      ],
    })
  })

  it('leaves what a block keeps outside a hole', () => {
    const block = { top: 2, bottom: 9, left: 2, right: 5 }
    expect(outside(block, { top: 20, bottom: 30, left: 1, right: 9 })).toEqual([block])
    expect(outside(block, { top: 1, bottom: 30, left: 1, right: 9 })).toEqual([])
    expect(outside(block, { top: 4, bottom: 6, left: 3, right: 4 })).toEqual([
      { top: 2, bottom: 3, left: 2, right: 5 },
      { top: 7, bottom: 9, left: 2, right: 5 },
      { top: 4, bottom: 6, left: 2, right: 2 },
      { top: 4, bottom: 6, left: 5, right: 5 },
    ])
  })

  it('makes a lenient rule when asked, and none for a list without choices', () => {
    expect(columnRule(range, { column: 2, header: '', type: 'date', choices: [] }, false)).toEqual({
      range: 'B2:B20',
      strict: false,
      allow: 'date',
      hint: 'This column is a date, such as 2026-12-20.',
    })
    expect(columnRule(range, { column: 1, header: 'Status', type: 'list', choices: [] }, true)).toBeNull()
  })

  it('suggests a name nothing else has', () => {
    expect(suggestedName('Q1 costs', [])).toBe('Q1_costs')
    expect(suggestedName('Costs', ['costs', 'Costs_2'])).toBe('Costs_3')
    expect(suggestedName('2026', [])).toBe('Table')
  })
})
