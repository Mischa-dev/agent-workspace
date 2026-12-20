import { MAX_COLUMNS, MAX_ROWS, columnName, type Position, type Range } from './sheetModel'

/** A → 1, AA → 27. */
function columnNumber(name: string) {
  let number = 0
  for (const letter of name.toUpperCase()) number = number * 26 + (letter.charCodeAt(0) - 64)
  return number
}

const NAME_PART = /[A-Za-z0-9_.]/

/** One reference moved by `rows` and `columns`, or null when it falls off the grid. A `$` keeps its part where it is. */
function moved(anchorColumn: string, column: string, anchorRow: string, row: string, rows: number, columns: number) {
  const nextColumn = anchorColumn ? columnNumber(column) : columnNumber(column) + columns
  const nextRow = anchorRow ? Number(row) : Number(row) + rows
  if (nextColumn < 1 || nextColumn > MAX_COLUMNS || nextRow < 1 || nextRow > MAX_ROWS) return null
  return `${anchorColumn}${columnName(nextColumn)}${anchorRow}${nextRow}`
}

const CELL = /^(\$?)([A-Za-z]{1,3})(\$?)([0-9]{1,5})/
const WHOLE_COLUMNS = /^(\$?)([A-Za-z]{1,3}):(\$?)([A-Za-z]{1,3})(?![A-Za-z0-9_.(!])/
const WHOLE_ROWS = /^(\$?)([0-9]{1,5}):(\$?)([0-9]{1,5})(?![A-Za-z0-9_.(!])/

/**
 * A formula as it reads `rows` down and `columns` right of where it was
 * written: each reference follows, except the parts a `$` holds. Text in
 * quotes, sheet names and function names are left alone, and a reference
 * that would leave the grid becomes `#REF!`. Anything that isn't a formula
 * comes back as it is.
 */
export function shiftFormula(input: string, rows: number, columns: number): string {
  if (!input.startsWith('=') || (rows === 0 && columns === 0)) return input
  let out = ''
  let index = 0
  while (index < input.length) {
    const character = input[index]
    // Text in a formula, and a quoted sheet name: copied through to the closing quote.
    if (character === '"' || character === "'") {
      let end = index + 1
      while (end < input.length) {
        if (input[end] === character && input[end + 1] === character) end += 2
        else if (input[end] === character) break
        else end += 1
      }
      out += input.slice(index, end + 1)
      index = end + 1
      continue
    }
    const startsName = index === 0 || !NAME_PART.test(input[index - 1])
    if (startsName) {
      const rest = input.slice(index)
      const columnsOnly = WHOLE_COLUMNS.exec(rest)
      if (columnsOnly) {
        const first = columnsOnly[1] ? columnNumber(columnsOnly[2]) : columnNumber(columnsOnly[2]) + columns
        const last = columnsOnly[3] ? columnNumber(columnsOnly[4]) : columnNumber(columnsOnly[4]) + columns
        out += first < 1 || last < 1 || first > MAX_COLUMNS || last > MAX_COLUMNS ? '#REF!' : `${columnsOnly[1]}${columnName(first)}:${columnsOnly[3]}${columnName(last)}`
        index += columnsOnly[0].length
        continue
      }
      const rowsOnly = WHOLE_ROWS.exec(rest)
      // A number before a colon is only a range of rows at the start of a reference, never inside a number.
      if (rowsOnly && (index === 0 || !/[0-9.]/.test(input[index - 1]))) {
        const first = rowsOnly[1] ? Number(rowsOnly[2]) : Number(rowsOnly[2]) + rows
        const last = rowsOnly[3] ? Number(rowsOnly[4]) : Number(rowsOnly[4]) + rows
        out += first < 1 || last < 1 || first > MAX_ROWS || last > MAX_ROWS ? '#REF!' : `${rowsOnly[1]}${first}:${rowsOnly[3]}${last}`
        index += rowsOnly[0].length
        continue
      }
      const cell = CELL.exec(rest)
      if (cell) {
        const after = rest[cell[0].length]
        // LOG10( is a function, Tax2024x a name and Q1!A1 starts with a tab's name: not cells.
        const isReference = after === undefined || !(NAME_PART.test(after) || after === '(' || after === '!')
        if (isReference && columnNumber(cell[2]) <= 16_384) {
          out += moved(cell[1], cell[2], cell[3], cell[4], rows, columns) ?? '#REF!'
          index += cell[0].length
          continue
        }
      }
    }
    // A name or number is taken whole, so no part of it reads as a cell.
    if (NAME_PART.test(character)) {
      let end = index + 1
      while (end < input.length && NAME_PART.test(input[end])) end += 1
      out += input.slice(index, end)
      index = end
      continue
    }
    out += character
    index += 1
  }
  return out
}

const PLAIN_NUMBER = /^-?(?:\d+\.?\d*|\.\d+)$/
const ENDS_IN_NUMBER = /^(.*?)(\d+)$/s
const ISO_DATE = /^(\d{4})-(\d{2})-(\d{2})$/

function decimals(text: string) {
  const at = text.indexOf('.')
  return at < 0 ? 0 : text.length - at - 1
}

function dayNumber(text: string) {
  const match = ISO_DATE.exec(text)
  if (!match) return null
  const time = Date.UTC(Number(match[1]), Number(match[2]) - 1, Number(match[3]))
  const date = new Date(time)
  // 2026-02-31 isn't a day.
  if (date.getUTCMonth() !== Number(match[2]) - 1 || date.getUTCDate() !== Number(match[3])) return null
  return Math.round(time / 86_400_000)
}

function dayText(day: number) {
  return new Date(day * 86_400_000).toISOString().slice(0, 10)
}

/** The step every neighbour pair shares, or null when they differ. */
function constantStep(values: number[]) {
  if (values.length < 2) return null
  const step = values[1] - values[0]
  for (let index = 2; index < values.length; index += 1) {
    if (Math.abs(values[index] - values[index - 1] - step) > 1e-9) return null
  }
  return step
}

/**
 * What a fill writes after `source`, a run of inputs along the fill, for
 * the next `count` cells:
 *
 * - numbers that step evenly carry on (1, 2 → 3, 4; 10, 20 → 30); one
 *   number alone is copied;
 * - dates (2026-12-20) carry on by their step, or by a day from one date
 *   (a day back when the fill goes up or left);
 * - text that ends in a number counts on (Week 1 → Week 2, and back to
 *   Week 1 going up or left), keeping any zeros in front (Item 007 →
 *   Item 008);
 * - anything else repeats in order, and a formula moves with the cell it
 *   lands in.
 *
 * `along` says which way one step of the fill goes, so a repeated formula
 * follows: `{ rows: 1, columns: 0 }` fills down.
 */
export function fillAfter(source: string[], count: number, along: { rows: number; columns: number }): string[] {
  const size = source.length
  if (!size || count <= 0) return []
  const filled = source.every((input) => input.trim() !== '')
  // One date or numbered label alone counts on by one the way the fill goes: back when filling up or left.
  const alone = along.rows < 0 || along.columns < 0 ? -1 : 1
  if (filled && size >= 2 && source.every((input) => PLAIN_NUMBER.test(input.trim()))) {
    const values = source.map((input) => Number(input.trim()))
    const step = constantStep(values)
    if (step !== null) {
      const places = Math.max(...source.map((input) => decimals(input.trim())))
      return Array.from({ length: count }, (_, index) => {
        const value = values[size - 1] + step * (index + 1)
        return places ? value.toFixed(places) : String(Math.round(value))
      })
    }
  }
  if (filled) {
    const days = source.map((input) => dayNumber(input.trim()))
    if (days.every((day): day is number => day !== null)) {
      const step = size === 1 ? alone : constantStep(days)
      if (step !== null) return Array.from({ length: count }, (_, index) => dayText(days[size - 1] + step * (index + 1)))
    }
    const numbered = source.map((input) => (input.startsWith('=') || PLAIN_NUMBER.test(input.trim()) ? null : ENDS_IN_NUMBER.exec(input)))
    if (numbered.every((match): match is RegExpExecArray => match !== null) && numbered.every((match) => match[1] === numbered[0][1] && match[1] !== '')) {
      const values = numbered.map((match) => Number(match[2]))
      const step = size === 1 ? alone : constantStep(values)
      if (step !== null) {
        const width = numbered[size - 1][2].startsWith('0') ? numbered[size - 1][2].length : 0
        return Array.from({ length: count }, (_, index) => {
          const value = values[size - 1] + step * (index + 1)
          // Counting below zero has no text to give: it repeats instead.
          return value < 0 ? source[index % size] : `${numbered[0][1]}${String(value).padStart(width, '0')}`
        })
      }
    }
  }
  return Array.from({ length: count }, (_, index) => {
    const from = index % size
    const steps = size + index - from
    return shiftFormula(source[from], along.rows * steps, along.columns * steps)
  })
}

/** Whether a reference can go where the caret is: at the start of a formula, or after an operator, comma or opening bracket. */
export function takesReference(text: string, caret: number) {
  if (!text.startsWith('=')) return false
  const before = text.slice(0, caret).trimEnd()
  return /[=+\-*/^&,(:<>;]$/.test(before)
}

/** A cell and what a fill writes in it. */
export type FillEdit = { row: number; column: number; input: string }

/** Where a fill goes: the cells past the block, and which way one step of it runs. */
export type FillTarget = Range & { along: { rows: number; columns: number } }

/**
 * The cells a drag of the fill handle to `to` fills from the block `box`:
 * straight down, up, right or left of it, whichever way the pointer went
 * furthest. Null while the pointer is still over the block.
 */
export function fillTarget(box: Range, to: Position): FillTarget | null {
  const row = Math.min(Math.max(to.row, 1), MAX_ROWS)
  const column = Math.min(Math.max(to.column, 1), MAX_COLUMNS)
  const down = Math.max(0, row - box.bottom)
  const up = Math.max(0, box.top - row)
  const right = Math.max(0, column - box.right)
  const left = Math.max(0, box.left - column)
  if (!down && !up && !right && !left) return null
  if (Math.max(down, up) >= Math.max(right, left)) {
    return down
      ? { top: box.bottom + 1, bottom: row, left: box.left, right: box.right, along: { rows: 1, columns: 0 } }
      : { top: row, bottom: box.top - 1, left: box.left, right: box.right, along: { rows: -1, columns: 0 } }
  }
  return right
    ? { top: box.top, bottom: box.bottom, left: box.right + 1, right: column, along: { rows: 0, columns: 1 } }
    : { top: box.top, bottom: box.bottom, left: column, right: box.left - 1, along: { rows: 0, columns: -1 } }
}

/** What a fill from `box` writes in `target`, row by row: each column (or row) carries on from its own cells. */
export function fillEdits(box: Range, target: FillTarget, inputAt: (row: number, column: number) => string): FillEdit[] {
  const edits: FillEdit[] = []
  const { along } = target
  if (along.rows) {
    const count = target.bottom - target.top + 1
    for (let column = box.left; column <= box.right; column += 1) {
      const source: string[] = []
      for (let row = box.top; row <= box.bottom; row += 1) source.push(inputAt(row, column))
      if (along.rows < 0) source.reverse()
      fillAfter(source, count, along).forEach((input, index) => edits.push({ row: along.rows > 0 ? target.top + index : target.bottom - index, column, input }))
    }
  } else {
    const count = target.right - target.left + 1
    for (let row = box.top; row <= box.bottom; row += 1) {
      const source: string[] = []
      for (let column = box.left; column <= box.right; column += 1) source.push(inputAt(row, column))
      if (along.columns < 0) source.reverse()
      fillAfter(source, count, along).forEach((input, index) => edits.push({ row, column: along.columns > 0 ? target.left + index : target.right - index, input }))
    }
  }
  return edits.sort((a, b) => a.row - b.row || a.column - b.column)
}

/**
 * What "fill down" or "fill right" writes for a selection: the first row
 * (or column) of the block copied over the rest of it, or, for a single row
 * (or column), the cells just above (or left) copied into it. A copy, never
 * a series; formulas move with their cells.
 */
export function copyAlong(box: Range, way: 'down' | 'right', inputAt: (row: number, column: number) => string): FillEdit[] {
  const edits: FillEdit[] = []
  if (way === 'down') {
    const single = box.top === box.bottom
    const from = single ? box.top - 1 : box.top
    if (from < 1) return edits
    for (let row = single ? box.top : box.top + 1; row <= box.bottom; row += 1) {
      for (let column = box.left; column <= box.right; column += 1) edits.push({ row, column, input: shiftFormula(inputAt(from, column), row - from, 0) })
    }
    return edits
  }
  const single = box.left === box.right
  const from = single ? box.left - 1 : box.left
  if (from < 1) return edits
  for (let row = box.top; row <= box.bottom; row += 1) {
    for (let column = single ? box.left : box.left + 1; column <= box.right; column += 1) edits.push({ row, column, input: shiftFormula(inputAt(row, from), 0, column - from) })
  }
  return edits
}
