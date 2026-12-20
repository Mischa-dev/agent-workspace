// A table on a sheet (AWD-340): a block with a header row, a name, and a
// type for each column. It is made of what a sheet already keeps: a named
// range (so charts, summaries, pages and agents read it by name), a bold
// frozen header, and a validation rule per typed column, which the grid
// shows as a dropdown or a checkbox and the server holds every writer to.
import type { SheetChange, ValidationRule } from './api'
import { cellName, parseRange, type Range } from './sheetModel'

export type ColumnType = 'text' | 'number' | 'date' | 'checkbox' | 'list'

export type TableColumn = {
  column: number
  header: string
  type: ColumnType
  /** A list's choices. */
  choices: string[]
}

export const COLUMN_TYPES: [ColumnType, string][] = [
  ['text', 'Text'],
  ['number', 'A number'],
  ['date', 'A date'],
  ['checkbox', 'A checkbox'],
  ['list', 'One of a list'],
]

const NUMBER = /^[+-]?[$€£]?(\d[\d,]*\.?\d*|\.\d+)%?$/
const DATE = /^\d{4}-\d{2}-\d{2}$/

/**
 * A column's type as its cells suggest: every filled cell a number, a date
 * or TRUE/FALSE makes it that; a few values said over and over make a list
 * of them; anything else is text. Formulas and empty cells don't count.
 */
export function guessType(inputs: readonly string[]): { type: ColumnType; choices: string[] } {
  const values = inputs.map((input) => input.trim()).filter((input) => input !== '' && !input.startsWith('='))
  if (!values.length) return { type: 'text', choices: [] }
  if (values.every((value) => /^(true|false)$/i.test(value))) return { type: 'checkbox', choices: [] }
  if (values.every((value) => NUMBER.test(value))) return { type: 'number', choices: [] }
  if (values.every((value) => DATE.test(value))) return { type: 'date', choices: [] }
  const distinct: string[] = []
  for (const value of values) if (!distinct.some((seen) => seen.toLowerCase() === value.toLowerCase())) distinct.push(value)
  if (values.length >= 4 && distinct.length <= 8 && distinct.length * 2 <= values.length) return { type: 'list', choices: distinct }
  return { type: 'text', choices: [] }
}

/** The columns of a block whose first row is its header, each with the type its cells suggest. */
export function tableColumns(range: Range, inputAt: (row: number, column: number) => string): TableColumn[] {
  const columns: TableColumn[] = []
  for (let column = range.left; column <= range.right; column += 1) {
    const inputs: string[] = []
    for (let row = range.top + 1; row <= range.bottom; row += 1) inputs.push(inputAt(row, column))
    columns.push({ column, header: inputAt(range.top, column).trim(), ...guessType(inputs) })
  }
  return columns
}

const rangeName = (cells: Range) => `${cellName({ row: cells.top, column: cells.left })}:${cellName({ row: cells.bottom, column: cells.right })}`

/**
 * What is left of `cells` outside `hole`: the block itself when they don't
 * meet, nothing when the hole covers it, and otherwise up to four blocks
 * (above the hole, below it, and to each side of it).
 */
export function outside(cells: Range, hole: Range): Range[] {
  const top = Math.max(cells.top, hole.top)
  const bottom = Math.min(cells.bottom, hole.bottom)
  const left = Math.max(cells.left, hole.left)
  const right = Math.min(cells.right, hole.right)
  if (top > bottom || left > right) return [cells]
  const parts: Range[] = []
  if (cells.top < top) parts.push({ ...cells, bottom: top - 1 })
  if (cells.bottom > bottom) parts.push({ ...cells, top: bottom + 1 })
  if (cells.left < left) parts.push({ top, bottom, left: cells.left, right: left - 1 })
  if (cells.right > right) parts.push({ top, bottom, left: right + 1, right: cells.right })
  return parts
}

/** The rule that holds a column's cells, under the header, to its type; none for text. */
export function columnRule(range: Range, column: TableColumn, strict: boolean): ValidationRule | null {
  if (column.type === 'text' || range.bottom <= range.top) return null
  const cells = `${cellName({ row: range.top + 1, column: column.column })}:${cellName({ row: range.bottom, column: column.column })}`
  const name = column.header || 'This column'
  const base = { range: cells, ...(strict ? {} : { strict: false }) }
  if (column.type === 'list') return column.choices.length ? { ...base, allow: 'list', choices: column.choices } : null
  if (column.type === 'checkbox') return { ...base, allow: 'checkbox' }
  if (column.type === 'number') return { ...base, allow: 'number', hint: `${name} is a number.` }
  return { ...base, allow: 'date', hint: `${name} is a date, such as 2026-12-20.` }
}

/**
 * The changes that make `range` a table on `tab`: its header row bold (and
 * frozen, when it is the sheet's first row and nothing is frozen yet), and
 * a rule for each typed column in place of any the block's cells had. A
 * rule that reaches past the block keeps the cells it has outside it, so
 * no cell of the table is held to two rules and none elsewhere loses its
 * own.
 */
export function tableChanges(
  tab: { id: string; frozenRows: number; validations?: ValidationRule[] },
  range: Range,
  columns: readonly TableColumn[],
  strict: boolean,
): SheetChange[] {
  const body = { ...range, top: range.top + 1 }
  const before = tab.validations ?? []
  let cut = false
  const kept = before.flatMap((rule) => {
    const cells = parseRange(rule.range)
    if (!cells) return [rule]
    const left = outside(cells, body)
    if (left.length === 1 && left[0] === cells) return [rule]
    cut = true
    return left.map((part) => ({ ...rule, range: rangeName(part) }))
  })
  const rules = columns.flatMap((column) => columnRule(range, column, strict) ?? [])
  const changes: SheetChange[] = [{ type: 'format', tab: tab.id, rows: [range.top, range.top], columns: [range.left, range.right], look: { bold: true } }]
  if (range.top === 1 && tab.frozenRows === 0) changes.push({ type: 'freezeRows', tab: tab.id, rows: 1 })
  if (rules.length || cut) changes.push({ type: 'validations', tab: tab.id, rules: [...kept, ...rules] })
  return changes
}

/** A name a range can take from a header or a tab: a letter first, then letters, digits and `_`. */
export function suggestedName(text: string, taken: readonly string[]) {
  const words = text.replace(/[^A-Za-z0-9]+/g, '_').replace(/^_+|_+$/g, '')
  const base = /^[A-Za-z]/.test(words) ? words.slice(0, 40) : 'Table'
  const used = new Set(taken.map((name) => name.toLowerCase()))
  if (!used.has(base.toLowerCase())) return base
  for (let number = 2; ; number += 1) if (!used.has(`${base}_${number}`.toLowerCase())) return `${base}_${number}`
}
