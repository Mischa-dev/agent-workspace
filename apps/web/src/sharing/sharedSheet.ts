// A shared sheet's cells laid out as rows and columns to draw.

export type SharedCell = { row: number; column: number; text: string; numeric: boolean }
export type SharedTab = { name: string; rows: number; columns: number; cells: SharedCell[] }

const PLAIN_NUMBER = /^-?\d+(\.\d+)?$/
const grouped = new Intl.NumberFormat(undefined, { maximumFractionDigits: 10 })

/** A cell's words: a number the sheet gave no format of its own is grouped as the grid shows it (7010 reads 7,010). */
export function cellText(cell: SharedCell): string {
  return cell.numeric && PLAIN_NUMBER.test(cell.text) ? grouped.format(Number(cell.text)) : cell.text
}

/** A column's letters: 1 is A, 27 is AA. */
export function columnName(column: number): string {
  let name = ''
  for (let left = column; left > 0; left = Math.floor((left - 1) / 26)) name = String.fromCharCode(65 + ((left - 1) % 26)) + name
  return name
}

/**
 * The tab's first `mostRows` rows and `mostColumns` columns, each row a cell
 * or nothing per column; `cut` when the tab holds more than that.
 */
export function gridOf(tab: SharedTab, mostRows: number, mostColumns: number) {
  const rowCount = Math.min(tab.rows, mostRows)
  const columnCount = Math.min(tab.columns, mostColumns)
  const rows = Array.from({ length: rowCount }, (_, index) => ({ number: index + 1, cells: new Array<SharedCell | null>(columnCount).fill(null) }))
  for (const cell of tab.cells) {
    if (cell.row >= 1 && cell.row <= rowCount && cell.column >= 1 && cell.column <= columnCount) rows[cell.row - 1].cells[cell.column - 1] = cell
  }
  return {
    columns: Array.from({ length: columnCount }, (_, index) => columnName(index + 1)),
    rows,
    cut: tab.rows > rowCount || tab.columns > columnCount,
  }
}
