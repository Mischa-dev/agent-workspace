import { describe, expect, it } from 'vitest'

import type { SheetBody, SheetCell } from './api'
import { asBlocks, cards, cellLook, cellMap, columnName, columnNumber, display, formatTable, inkOn, parseRange, parseTable, patched, rangeName, shownBlock, shownSelection, sourceColumns, viewRows } from './sheetModel'
import { replaced } from './sheetViews'

const body = (): SheetBody => ({
  sheet: {
    id: 's',
    name: 'Budget',
    description: '',
    tabs: ['Sheet1'],
    cells: 3,
    revision: 4,
    archived: false,
    updatedAt: '',
  },
  tabs: [
    {
      id: 't',
      name: 'Sheet1',
      position: 0,
      structureRevision: 1,
      frozenRows: 1,
      columnWidths: {},
      conditionalFormats: [],
      validations: [],
      rows: 2,
      columns: 2,
    },
  ],
  tab: 't',
  cells: [
    {
      row: 1,
      column: 1,
      input: 'Item',
      kind: 'text',
      value: 'Item',
      revision: 1,
    },
    {
      row: 1,
      column: 2,
      input: 'Cost',
      kind: 'text',
      value: 'Cost',
      revision: 1,
    },
    { row: 2, column: 2, input: '=1+1', kind: 'number', value: 2, revision: 2 },
  ],
  canEdit: true,
  canSuggest: false,
  ranges: [],
  charts: [],
})

describe('sheet model', () => {
  it('names columns as spreadsheets do', () => {
    expect([1, 26, 27, 52, 200].map(columnName)).toEqual(['A', 'Z', 'AA', 'AZ', 'GR'])
  })

  it('reads pasted cells, quoted ones too, and writes them back', () => {
    const rows = parseTable('a\tb\r\n"two\nlines"\t"say ""hi"""\n')
    expect(rows).toEqual([
      ['a', 'b'],
      ['two\nlines', 'say "hi"'],
    ])
    expect(parseTable(formatTable(rows))).toEqual(rows)
    expect(parseTable('one')).toEqual([['one']])
    // A column whose last cell is empty keeps that cell.
    expect(parseTable(formatTable([['new'], ['']]))).toEqual([['new'], ['']])
  })

  it('shows values, not formulas', () => {
    expect(display(body().cells[2])).toBe('2')
    expect(
      display({
        row: 1,
        column: 1,
        input: '=1/0',
        kind: 'error',
        value: '#DIV/0!',
        revision: 1,
      }),
    ).toBe('#DIV/0!')
    expect(
      display({
        row: 1,
        column: 1,
        input: 'TRUE',
        kind: 'boolean',
        value: true,
        revision: 1,
      }),
    ).toBe('TRUE')
  })

  it('shows a formatted value as its format writes it, and draws a style', () => {
    const rate = { row: 2, column: 1, input: '0.1', kind: 'number' as const, value: 0.1, revision: 1, format: '0%', display: '10%' }
    expect(display(rate)).toBe('10%')
    expect(cellLook({ ...rate, style: { bold: true, fill: '#FFF3B0', align: 'center' } })).toEqual({
      fontWeight: '600',
      textAlign: 'center',
      '--aw-cell-fill': '#FFF3B0',
      '--aw-cell-ink': '#1A1A1A',
    })
    expect(inkOn('#202020')).toBe('#FFFFFF')
    expect(cellLook(rate)).toBeUndefined()
    // A cleared cell that keeps its fill stays in the grid, empty.
    const next = patched(body(), {
      revision: 5,
      previousRevision: 4,
      tabsChanged: false,
      truncated: false,
      changed: [{ tab: 'Sheet1', row: 1, column: 1, input: null, kind: 'empty', value: null, style: { fill: '#FFF3B0' } }],
    })
    const kept = next?.cells.find((cell) => cell.row === 1 && cell.column === 1)
    expect(kept?.input).toBe('')
    expect(kept?.style?.fill).toBe('#FFF3B0')
  })

  it('puts a write’s cells in place, and asks for a refetch when rows moved', () => {
    const next = patched(body(), {
      revision: 5,
      previousRevision: 4,
      tabsChanged: false,
      truncated: false,
      changed: [
        {
          tab: 'Sheet1',
          row: 3,
          column: 1,
          input: 'Rent',
          kind: 'text',
          value: 'Rent',
        },
        {
          tab: 'Sheet1',
          row: 2,
          column: 2,
          input: null,
          kind: 'empty',
          value: null,
        },
      ],
    })
    expect(next?.sheet.revision).toBe(5)
    expect(next?.cells.map((cell) => `${cell.row}:${cell.column}`).sort()).toEqual(['1:1', '1:2', '3:1'])
    expect(next?.tabs[0].rows).toBe(3)
    // Revision 5 was someone else's: this screen reads the sheet again.
    expect(patched(body(), { revision: 6, previousRevision: 5, tabsChanged: false, truncated: false, changed: [] })).toBeNull()
    // A write that changed nothing, made after someone else's revision 5.
    expect(patched(body(), { revision: 5, previousRevision: 5, tabsChanged: false, truncated: false, changed: [] })).toBeNull()
    expect(
      patched(body(), {
        revision: 5,
        previousRevision: 4,
        tabsChanged: true,
        truncated: false,
        changed: [],
      }),
    ).toBeNull()
  })

  it('turns rows into cards named by the header row', () => {
    expect(cards(body(), 1)).toEqual([{ row: 2, fields: [{ column: 2, label: 'Cost', text: '2' }] }])
  })

  it('reads a range either way round, and refuses what is off the grid', () => {
    expect(parseRange('d9:b2')).toEqual({ top: 2, bottom: 9, left: 2, right: 4 })
    expect(rangeName(parseRange('C4')!)).toBe('C4')
    expect(rangeName(parseRange(' AA1:B3 ')!)).toBe('B1:AA3')
    expect(parseRange('GS1')).toBeNull()
    expect(parseRange('A0')).toBeNull()
    expect(parseRange('Sheet1!A1')).toBeNull()
  })
})

describe('filter views', () => {
  const cell = (row: number, column: number, value: string | number): SheetCell => ({
    row,
    column,
    input: String(value),
    kind: typeof value === 'number' ? 'number' : 'text',
    value,
    revision: 1,
  })
  const cells = cellMap([
    cell(1, 1, 'Name'),
    cell(1, 2, 'Score'),
    cell(2, 1, 'Cy'),
    cell(2, 2, 3),
    cell(3, 1, 'Ana'),
    cell(3, 2, 7),
    cell(4, 1, 'Di'),
    cell(5, 1, 'Bo'),
    cell(5, 2, 11),
  ])

  it('filters and sorts rows without touching the data', () => {
    expect(viewRows(cells, { filters: [{ column: 'B', op: 'atLeast', value: 5 }], sort: [{ column: 'B', descending: true }], hiddenColumns: [] }, 2, 5)).toEqual([5, 3])
    expect(viewRows(cells, { filters: [], sort: [{ column: 'B' }], hiddenColumns: [] }, 2, 5)).toEqual([2, 3, 5, 4])
    expect(viewRows(cells, { filters: [{ column: 'A', op: 'contains', value: 'a' }], sort: [], hiddenColumns: [] }, 2, 5)).toEqual([3])
    expect(viewRows(cells, { filters: [{ column: 'B', op: 'empty' }], sort: [], hiddenColumns: [] }, 2, 5)).toEqual([4])
    expect(columnNumber('AA')).toBe(27)
  })
})

describe('replacing what was found', () => {
  it('replaces every match, ignoring case unless asked', () => {
    expect(replaced('Rent and rent', 'rent', 'Lease', { matchCase: false, wholeCell: false })).toBe('Lease and Lease')
    expect(replaced('Rent and rent', 'rent', 'lease', { matchCase: true, wholeCell: false })).toBe('Rent and lease')
    expect(replaced('a.b', '.', '$&', { matchCase: false, wholeCell: false })).toBe('a$&b')
    expect(replaced('Rent', 'rent', 'Lease', { matchCase: false, wholeCell: true })).toBe('Lease')
  })
})

describe('shownBlock', () => {
  it('pastes onto the rows and columns a view shows, in its order', () => {
    const shown = { frozen: 1, order: [7, 3, 9], columns: [1, 3, 4] }
    expect(shownBlock({ row: 1, column: 1 }, 3, 2, shown)).toEqual({ rows: [1, 7, 3], columns: [1, 3] })
    expect(shownBlock({ row: 3, column: 3 }, 3, 2, shown)).toEqual({ rows: [3, 9, undefined], columns: [3, 4] })
  })

  it('goes straight down and across without a view', () => {
    expect(shownBlock({ row: 2, column: 2 }, 2, 2, { frozen: 0, order: null, columns: null })).toEqual({ rows: [2, 3], columns: [2, 3] })
  })
})

describe('shownSelection', () => {
  it('covers only the rows and columns a view shows between the corners', () => {
    const shown = { frozen: 1, order: [2, 5, 9], columns: [1, 3, 4] }
    // Rows 2 and 5 sit next to each other in the view: 3 and 4 are hidden.
    expect(shownSelection({ row: 5, column: 4 }, { row: 2, column: 1 }, shown)).toEqual({ rows: [2, 5], columns: [1, 3, 4] })
  })

  it('is the plain rectangle without a view', () => {
    expect(shownSelection({ row: 3, column: 2 }, { row: 2, column: 3 }, { frozen: 0, order: null, columns: null })).toEqual({ rows: [2, 3], columns: [2, 3] })
  })
})

describe('asBlocks', () => {
  it('reads a filled rectangle as one block, whatever order its cells came in', () => {
    const edits = [
      { row: 3, column: 3, input: 'd' },
      { row: 2, column: 2, input: 'a' },
      { row: 2, column: 3, input: 'b' },
      { row: 3, column: 2, input: 'c' },
    ]
    expect(asBlocks(edits)).toEqual([
      {
        row: 2,
        column: 2,
        rows: [
          ['a', 'b'],
          ['c', 'd'],
        ],
        revision: undefined,
      },
    ])
  })

  it('leaves one cell, scattered cells, a cell named twice and mixed revisions as they are', () => {
    expect(asBlocks([{ row: 1, column: 1, input: 'a' }])).toBeNull()
    expect(
      asBlocks([
        { row: 1, column: 1, input: 'a' },
        { row: 2, column: 2, input: 'b' },
      ]),
    ).toBeNull()
    expect(
      asBlocks([
        { row: 1, column: 1, input: 'a' },
        { row: 1, column: 1, input: 'b' },
      ]),
    ).toBeNull()
    expect(
      asBlocks([
        { row: 1, column: 1, input: 'a', revision: 4 },
        { row: 1, column: 2, input: 'b', revision: 5 },
      ]),
    ).toBeNull()
  })

  it('cuts a rectangle bigger than one write between rows', () => {
    const edits = Array.from({ length: 300 * 200 }, (_, index) => ({ row: 1 + Math.floor(index / 200), column: 1 + (index % 200), input: 'x' }))
    const blocks = asBlocks(edits)
    expect(blocks?.map((block) => [block.row, block.rows.length])).toEqual([
      [1, 250],
      [251, 50],
    ])
  })
})

describe('sourceColumns', () => {
  const tab = { id: 't1', name: 'Costs 2026' }
  const header = ['Region', '', 'Amount', 'amount']
  const textAt = (row: number, column: number) => (row === 3 ? (header[column - 2] ?? '') : 'x')
  const ranges = [
    { name: 'Sales', tabId: 't1', range: 'B3:E40' },
    { name: 'Other', tabId: 't2', range: 'A1:B2' },
  ]

  it('names each column by its header, or its letter where the header is empty or said twice', () => {
    const columns = [
      { name: 'Region', label: 'Region' },
      { name: 'C', label: 'Column C' },
      { name: 'D', label: 'Amount (column D)' },
      { name: 'E', label: 'amount (column E)' },
    ]
    expect(sourceColumns('sales', tab, ranges, textAt)).toEqual(columns)
    expect(sourceColumns("'Costs 2026'!B3:E9", tab, ranges, textAt)).toEqual(columns)
    expect(sourceColumns('B3:C9', tab, ranges, textAt)).toEqual(columns.slice(0, 2))
  })

  it('reads nothing of another tab or of a name the sheet does not have', () => {
    expect(sourceColumns('Other', tab, ranges, textAt)).toBeNull()
    expect(sourceColumns('Plan!A1:B2', tab, ranges, textAt)).toBeNull()
    expect(sourceColumns('Nowhere', tab, ranges, textAt)).toBeNull()
  })
})
