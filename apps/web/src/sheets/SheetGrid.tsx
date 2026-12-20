import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type ClipboardEvent, type CSSProperties, type KeyboardEvent, type PointerEvent } from 'react'
import { createPortal } from 'react-dom'

import type { SheetCell, SheetTab } from './api'
import {
  DEFAULT_WIDTH,
  MAX_COLUMNS,
  MAX_ROWS,
  ROW_HEIGHT,
  bounds,
  cellKey,
  cellLook,
  cellName,
  clamp,
  columnName,
  contains,
  display,
  formatTable,
  parseTable,
  type Position,
  type Range,
  rangeName,
  type Selection,
  shownBlock,
  shownSelection,
} from './sheetModel'
import { copyAlong, fillEdits, fillTarget, shiftFormula, takesReference } from './sheetFill'
import { markTitle, ruleBook } from './sheetValidation'

/** Rows drawn past the edges of what's in view, so scrolling stays smooth. */
const OVERSCAN = 12

/** A cell's new input; `revision` is the sheet revision the editor opened at. */
export type GridEdit = { row: number; column: number; input: string; revision?: number }

/** What a filter view shows: its rows in order (after the frozen ones) and the columns it hides. */
export type GridShown = { rows: number[]; hiddenColumns: ReadonlySet<number> }

const STYLE_KEYS: Record<string, 'bold' | 'italic' | 'underline'> = { b: 'bold', i: 'italic', u: 'underline' }

/**
 * One edit of one cell, typed in the cell's own box or in the formula bar:
 * both show the same text, and `from` says which holds the caret.
 */
type Editing = {
  position: Position
  text: string
  revision: number
  from: 'cell' | 'bar'
  /** The reference a click last put in the text: the next click or a drag replaces it. */
  point: { at: number; length: number; anchor: Position; range: Range } | null
}

/**
 * What this screen last copied from a grid and the cells it came from: a
 * paste of the same text moves its formulas with them, as a copy inside a
 * spreadsheet does. A cut leaves none, since moved formulas keep pointing
 * where they did.
 */
let lastCopy: { text: string; rows: number[]; columns: number[] } | null = null

const sameText = (a: string, b: string) => a.replace(/\r\n?/g, '\n') === b.replace(/\r\n?/g, '\n')

/**
 * One tab as a grid: a header of column letters and row numbers that stay
 * put, the frozen rows under it, and only the rows in view drawn. Typing
 * starts an edit, in the cell or in the formula bar; Enter and Tab save it
 * and move on. While a formula waits for a reference, a click or a drag on
 * the grid writes one. The corner of the selection drags a fill, and copy
 * and paste carry blocks of cells to and from other spreadsheets.
 */
export function SheetGrid({
  barSlot,
  cells,
  commented,
  edited,
  editable,
  onEdits,
  onResize,
  onSelect,
  onStyle,
  pending,
  proposed,
  revision,
  selection,
  shown,
  size,
  tab,
}: {
  /** Where the formula bar goes: the grid draws its box there, bound to the cell being edited. */
  barSlot?: HTMLElement | null
  cells: Map<string, SheetCell>
  /** Cells a comment thread is about, by `row:column`: they get a corner mark. */
  commented?: ReadonlyMap<string, unknown>
  /** Cells someone changed recently, by `row:column`, with who and when: outlined. */
  edited?: ReadonlyMap<string, string>
  editable: boolean
  onEdits: (edits: GridEdit[]) => void
  onResize: (column: number, width: number | null) => void
  onSelect: (selection: Selection) => void
  /** Ctrl or Cmd with B, I or U: toggle that style on the selection. */
  onStyle?: (style: 'bold' | 'italic' | 'underline') => void
  /** Inputs sent and not saved yet, shown as typed. */
  pending: Map<string, string>
  /** Cells a waiting proposal would set, outlined. */
  proposed?: ReadonlyMap<string, unknown>
  /** The sheet's revision as shown: an edit holds the one it opened at. */
  revision: number
  selection: Selection
  /** A filter view's rows and hidden columns; all of them when left out. */
  shown?: GridShown | null
  size: { rows: number; columns: number }
  tab: SheetTab
}) {
  const scroller = useRef<HTMLDivElement>(null)
  const head = useRef<HTMLTableSectionElement>(null)
  const [view, setView] = useState({ top: 0, height: 600 })
  const [editing, setEditing] = useState<Editing | null>(null)
  const committed = useRef(false)
  const cellInput = useRef<HTMLInputElement>(null)
  const barInput = useRef<HTMLInputElement>(null)
  // Where the caret goes once a pointed reference is in the text.
  const caret = useRef<number | null>(null)
  // A press on the grid that writes a reference leaves the caret where it is.
  const keepFocus = useRef(false)
  const [dragging, setDragging] = useState(false)
  const [pointing, setPointing] = useState(false)
  // The cell the fill handle has been dragged to.
  const [filling, setFilling] = useState<Position | null>(null)
  const [resizing, setResizing] = useState<{
    column: number
    width: number
  } | null>(null)
  const frozen = Math.min(tab.frozenRows, size.rows)
  // Validation (C1.15): a list gives a cell choices, a checkbox a box, and a cell breaking a lenient rule a mark.
  const rules = useMemo(() => ruleBook(tab.validations ?? []), [tab.validations])
  const width = useCallback((column: number) => (resizing?.column === column ? resizing.width : (tab.columnWidths[column] ?? DEFAULT_WIDTH)), [resizing, tab.columnWidths])
  const hidden = shown?.hiddenColumns
  const columns = useMemo(() => Array.from({ length: size.columns }, (_, index) => index + 1).filter((column) => !hidden?.has(column)), [size.columns, hidden])
  // Body rows by position: in a view, its rows in its order; otherwise every row after the frozen ones.
  const order = shown?.rows ?? null
  const positions = useMemo(() => (order ? new Map(order.map((row, index) => [row, index])) : null), [order])
  const bodyCount = order ? order.length : Math.max(0, size.rows - frozen)
  const rowAt = useCallback((index: number) => (order ? order[index] : frozen + 1 + index), [order, frozen])
  const indexOf = useCallback((row: number) => (positions ? (positions.get(row) ?? -1) : row - frozen - 1), [positions, frozen])
  // Every row and column shown, in the sheet's own order: where a fill has one meaning.
  const plain = !order && !hidden

  // What's in view, kept as the grid scrolls and resizes.
  useLayoutEffect(() => {
    const element = scroller.current
    if (!element) return undefined
    let frame = 0
    const measure = () => {
      frame = 0
      setView({ top: element.scrollTop, height: element.clientHeight || 600 })
    }
    const onScroll = () => {
      if (!frame) frame = window.requestAnimationFrame(measure)
    }
    measure()
    element.addEventListener('scroll', onScroll, { passive: true })
    const observer = typeof ResizeObserver === 'function' ? new ResizeObserver(onScroll) : null
    observer?.observe(element)
    return () => {
      element.removeEventListener('scroll', onScroll)
      observer?.disconnect()
      if (frame) window.cancelAnimationFrame(frame)
    }
  }, [])

  const first = Math.max(0, Math.floor(view.top / ROW_HEIGHT) - OVERSCAN)
  const last = Math.min(bodyCount - 1, first + Math.ceil(view.height / ROW_HEIGHT) + OVERSCAN * 2)
  const body = useMemo(() => Array.from({ length: Math.max(0, last - first + 1) }, (_, index) => rowAt(first + index)), [first, last, rowAt])
  const frozenRows = useMemo(() => Array.from({ length: frozen }, (_, index) => index + 1), [frozen])

  // A sheet opens ready to type in: the grid takes the keys unless something
  // else already has them, so typing fills the cell that looks selected
  // instead of running the app's one-key shortcuts.
  useEffect(() => {
    if (document.activeElement === document.body) scroller.current?.focus({ preventScroll: true })
  }, [])

  // The focused cell stays in view.
  const focus = selection.focus
  useEffect(() => {
    const element = scroller.current
    if (!element) return
    const headHeight = head.current?.offsetHeight ?? ROW_HEIGHT
    const index = indexOf(focus.row)
    if (focus.row > frozen && index >= 0) {
      const top = index * ROW_HEIGHT
      const visible = element.clientHeight - headHeight
      if (top < element.scrollTop) element.scrollTop = top
      else if (top + ROW_HEIGHT > element.scrollTop + visible) element.scrollTop = top + ROW_HEIGHT - visible
    }
    let left = 0
    for (let column = 1; column < focus.column; column += 1) if (!hidden?.has(column)) left += width(column)
    const right = left + width(focus.column)
    const gutter = 48
    if (left < element.scrollLeft) element.scrollLeft = left
    else if (right + gutter > element.scrollLeft + element.clientWidth) element.scrollLeft = right + gutter - element.clientWidth
  }, [focus, frozen, width, indexOf, hidden])

  // Steps that keep to what's shown: a view's order of rows, past hidden columns.
  const stepRow = (row: number, delta: number) => {
    if (!order) return row + delta
    const index = indexOf(row)
    if (index < 0) return delta > 0 && row >= frozen ? (order[0] ?? row) : row + delta
    if (index + delta < 0) return frozen > 0 ? frozen : row
    return order[Math.min(index + delta, order.length - 1)] ?? row
  }
  const stepColumn = (column: number, delta: number) => {
    let next = column + delta
    while (hidden?.has(next) && next > 1 && next < size.columns) next += delta
    return hidden?.has(next) ? column : next
  }

  const move = (to: Position, extend = false) => {
    const next = clamp(to, {
      rows: MAX_ROWS,
      columns: Math.min(MAX_COLUMNS, size.columns),
    })
    onSelect(extend ? { anchor: selection.anchor, focus: next } : { anchor: next, focus: next })
  }

  const inputAt = (row: number, column: number) => pending.get(cellKey(row, column)) ?? cells.get(cellKey(row, column))?.input ?? ''

  const startEdit = (at: Position, text?: string, from: Editing['from'] = 'cell') => {
    if (!editable) return
    committed.current = false
    setEditing({ position: at, text: text ?? inputAt(at.row, at.column), revision, from, point: null })
  }

  const commit = (then?: Position, refocus = true) => {
    // Enter and Tab save, and the editor's blur that follows must not save again.
    if (!editing || committed.current) return
    committed.current = true
    const { position, text } = editing
    const before = inputAt(position.row, position.column)
    setEditing(null)
    setPointing(false)
    if (text !== before) onEdits([{ row: position.row, column: position.column, input: text, revision: editing.revision }])
    if (then) move(then)
    if (refocus) scroller.current?.focus()
  }

  const cancel = () => {
    committed.current = true
    setEditing(null)
    setPointing(false)
    scroller.current?.focus()
  }

  /** Enter, Tab and Escape in either box of an edit. */
  const onEditorKey = (event: KeyboardEvent<HTMLInputElement>) => {
    if (!editing) return
    const { row, column } = editing.position
    if (event.key === 'Enter') {
      event.preventDefault()
      commit({ row: stepRow(row, event.shiftKey ? -1 : 1), column })
    } else if (event.key === 'Tab') {
      event.preventDefault()
      commit({ row, column: stepColumn(column, event.shiftKey ? -1 : 1) })
    } else if (event.key === 'Escape') {
      event.preventDefault()
      cancel()
    }
  }

  // After a click wrote a reference, the caret sits just past it.
  useLayoutEffect(() => {
    if (caret.current === null || !editing) return
    const input = editing.from === 'bar' ? barInput.current : cellInput.current
    input?.setSelectionRange(caret.current, caret.current)
    caret.current = null
  }, [editing])

  /** Writes `range` into the formula being typed, in place of the reference the last click wrote, if the caret still follows it. */
  const point = (anchor: Position, range: Range, replace: boolean) => {
    if (!editing) return false
    const input = editing.from === 'bar' ? barInput.current : cellInput.current
    const start = input?.selectionStart ?? editing.text.length
    const end = input?.selectionEnd ?? start
    const last = editing.point
    const again = last !== null && start === end && start === last.at + last.length
    if (replace && !again) return false
    if (!again && !takesReference(editing.text, start)) return false
    const from = again ? last.at : start
    const until = again ? last.at + last.length : end
    const name = rangeName(range)
    caret.current = from + name.length
    setEditing({ ...editing, text: editing.text.slice(0, from) + name + editing.text.slice(until), point: { at: from, length: name.length, anchor, range } })
    return true
  }

  /** A checkbox cell flips between TRUE and FALSE. */
  const toggle = (row: number, column: number) => {
    if (!editable) return
    onEdits([{ row, column, input: /^true$/i.test(inputAt(row, column).trim()) ? 'FALSE' : 'TRUE', revision }])
  }

  /** The rows and columns the selection covers as shown. */
  const selected = () => shownSelection(selection.anchor, selection.focus, { frozen, order, columns: hidden ? columns : null })

  const clearSelection = () => {
    if (!editable) return
    // Only what's shown: a view's hidden rows and columns between keep their cells.
    const { rows, columns: across } = selected()
    const edits: GridEdit[] = []
    for (const row of rows) {
      for (const column of across) {
        if (cells.has(cellKey(row, column)) || pending.get(cellKey(row, column))) edits.push({ row, column, input: '' })
      }
    }
    if (edits.length) onEdits(edits)
  }

  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (editing) return
    const { row, column } = focus
    const extend = event.shiftKey
    const step: Record<string, Position> = {
      ArrowUp: { row: stepRow(row, -1), column },
      ArrowDown: { row: stepRow(row, 1), column },
      ArrowLeft: { row, column: stepColumn(column, -1) },
      ArrowRight: { row, column: stepColumn(column, 1) },
    }
    if (step[event.key]) {
      event.preventDefault()
      move(step[event.key], extend)
    } else if (event.key === 'Tab') {
      event.preventDefault()
      move({ row, column: stepColumn(column, extend ? -1 : 1) })
    } else if ((event.key === 'Enter' || event.key === ' ') && editable && rules.control(row, column)?.allow === 'checkbox') {
      event.preventDefault()
      toggle(row, column)
    } else if (event.key === 'Enter' || event.key === 'F2') {
      event.preventDefault()
      if (editable) startEdit(focus)
      else move({ row: stepRow(row, 1), column })
    } else if (event.key === 'Delete' || event.key === 'Backspace') {
      event.preventDefault()
      clearSelection()
    } else if (event.key === 'Escape') {
      onSelect({ anchor: focus, focus })
    } else if ((event.metaKey || event.ctrlKey) && !event.altKey && editable && onStyle && STYLE_KEYS[event.key.toLowerCase()]) {
      event.preventDefault()
      onStyle(STYLE_KEYS[event.key.toLowerCase()])
    } else if ((event.metaKey || event.ctrlKey) && !event.altKey && !event.shiftKey && editable && (event.key.toLowerCase() === 'd' || event.key.toLowerCase() === 'r')) {
      // Fill down and fill right. A view shows rows out of order, where "the row above" has no one meaning.
      event.preventDefault()
      if (!plain) return
      const edits = copyAlong(bounds(selection), event.key.toLowerCase() === 'd' ? 'down' : 'right', inputAt)
      if (edits.length) onEdits(edits)
    } else if (event.key.length === 1 && !event.metaKey && !event.ctrlKey && !event.altKey && editable) {
      event.preventDefault()
      startEdit(focus, event.key)
    }
  }

  const onCopy = (event: ClipboardEvent<HTMLDivElement>, cut = false) => {
    if (editing) return
    const shown = selected()
    const text = formatTable(shown.rows.map((row) => shown.columns.map((column) => inputAt(row, column))))
    event.clipboardData.setData('text/plain', text)
    event.preventDefault()
    lastCopy = cut ? null : { text, rows: shown.rows, columns: shown.columns }
    if (cut) clearSelection()
  }

  const shownFrom = (row: number, column: number, height: number, breadth: number) => shownBlock({ row, column }, height, breadth, { frozen, order, columns: hidden ? columns : null })

  const onPaste = (event: ClipboardEvent<HTMLDivElement>) => {
    if (editing || !editable) return
    const text = event.clipboardData.getData('text/plain')
    const rows = parseTable(text)
    if (!rows.length) return
    event.preventDefault()
    const box = bounds(selection)
    const top = order && indexOf(selection.focus.row) < indexOf(selection.anchor.row) ? selection.focus.row : order ? selection.anchor.row : box.top
    const height = rows.length
    const breadth = Math.max(...rows.map((line) => line.length))
    // Copied from a grid on this screen: each formula moves by as far as its cell did.
    const source = lastCopy && sameText(lastCopy.text, text) && lastCopy.rows.length === height && lastCopy.columns.length === breadth ? lastCopy : null
    const landing = (input: string, row: number, column: number, rowOffset: number, columnOffset: number) =>
      source ? shiftFormula(input, row - source.rows[rowOffset], column - source.columns[columnOffset]) : input
    const edits: GridEdit[] = []
    // A selection that holds what was copied a whole number of times takes it over and over: one cell pasted down a column.
    const over = selected()
    if (over.rows.length % height === 0 && over.columns.length % breadth === 0 && over.rows.length * over.columns.length > height * breadth) {
      over.rows.forEach((row, rowIndex) =>
        over.columns.forEach((column, columnIndex) => {
          const input = rows[rowIndex % height][columnIndex % breadth]
          if (input !== undefined) edits.push({ row, column, input: landing(input, row, column, rowIndex % height, columnIndex % breadth) })
        }),
      )
      onEdits(edits)
      return
    }
    const target = shownFrom(top, box.left, height, breadth)
    rows.forEach((line, rowOffset) =>
      line.forEach((input, columnOffset) => {
        const row = target.rows[rowOffset]
        const column = target.columns[columnOffset]
        if (row !== undefined && column !== undefined && row <= MAX_ROWS && column <= MAX_COLUMNS) edits.push({ row, column, input: landing(input, row, column, rowOffset, columnOffset) })
      }),
    )
    onEdits(edits)
    const lastRow = target.rows.filter((row): row is number => row !== undefined && row <= MAX_ROWS).at(-1) ?? top
    const lastColumn = target.columns.filter((column): column is number => column !== undefined && column <= MAX_COLUMNS).at(-1) ?? box.left
    onSelect({
      anchor: { row: top, column: box.left },
      focus: { row: lastRow, column: lastColumn },
    })
  }

  const onPointerDown = (event: PointerEvent<HTMLTableCellElement>, position: Position) => {
    if (event.button !== 0) return
    // A click in the cell's own editor moves the caret or selects text.
    if (event.target instanceof Element && event.target.closest('.aw-grid__editor')) return
    if (editing) {
      // A formula waiting for a reference takes the cell that was clicked, and a drag from here its range.
      const here = { top: position.row, bottom: position.row, left: position.column, right: position.column }
      if (point(position, here, false)) {
        keepFocus.current = true
        setPointing(true)
        return
      }
      commit()
    }
    move(position, event.shiftKey)
    setDragging(true)
  }

  const onPointerEnter = (position: Position) => {
    if (filling) setFilling(position)
    else if (pointing && editing?.point) {
      const { anchor } = editing.point
      point(
        anchor,
        {
          top: Math.min(anchor.row, position.row),
          bottom: Math.max(anchor.row, position.row),
          left: Math.min(anchor.column, position.column),
          right: Math.max(anchor.column, position.column),
        },
        true,
      )
    } else if (dragging) onSelect({ anchor: selection.anchor, focus: position })
  }

  // The fill handle sits on the corner of the selection.
  const box = bounds(selection)
  const fillTo = filling ? fillTarget(box, filling) : null
  const endDrag = () => {
    keepFocus.current = false
    setDragging(false)
    setPointing(false)
    if (!filling) return
    setFilling(null)
    if (!fillTo) return
    onEdits(fillEdits(box, fillTo, inputAt))
    onSelect({
      anchor: { row: Math.min(box.top, fillTo.top), column: Math.min(box.left, fillTo.left) },
      focus: { row: Math.max(box.bottom, fillTo.bottom), column: Math.max(box.right, fillTo.right) },
    })
  }
  const pointed = editing?.point?.range ?? null

  const startResize = (event: PointerEvent<HTMLSpanElement>, column: number) => {
    event.preventDefault()
    event.stopPropagation()
    const startX = event.clientX
    const startWidth = width(column)
    const target = event.currentTarget
    target.setPointerCapture(event.pointerId)
    const onMove = (moveEvent: globalThis.PointerEvent) =>
      setResizing({
        column,
        width: Math.min(800, Math.max(40, Math.round(startWidth + moveEvent.clientX - startX))),
      })
    const onUp = (upEvent: globalThis.PointerEvent) => {
      target.removeEventListener('pointermove', onMove)
      target.removeEventListener('pointerup', onUp)
      const next = Math.min(800, Math.max(40, Math.round(startWidth + upEvent.clientX - startX)))
      setResizing(null)
      if (next !== startWidth) onResize(column, next === DEFAULT_WIDTH ? null : next)
    }
    target.addEventListener('pointermove', onMove)
    target.addEventListener('pointerup', onUp)
  }

  // What's highlighted is what Delete and Cut clear: in a view's order of
  // rows, the rows between as shown, not by number.
  const highlighted = order || hidden ? selected() : null
  const highlightedRows = highlighted ? new Set(highlighted.rows) : null
  const highlightedColumns = highlighted ? new Set(highlighted.columns) : null
  const isSelected = (row: number, column: number) =>
    highlightedRows && highlightedColumns ? highlightedRows.has(row) && highlightedColumns.has(column) : contains(selection, row, column)

  const renderRow = (row: number) => (
    <tr key={row} style={{ height: ROW_HEIGHT }}>
      <th className="aw-grid__rowhead" scope="row">
        {row}
      </th>
      {columns.map((column) => {
        const key = cellKey(row, column)
        const cell = cells.get(key)
        const waiting = pending.get(key)
        const selected = isSelected(row, column)
        const focused = focus.row === row && focus.column === column
        const isEditing = editing && editing.position.row === row && editing.position.column === column
        const control = rules.control(row, column)
        const input = waiting ?? cell?.input ?? ''
        const broken = rules.broken(row, column, input)
        const handle = plain && editable && !editing && row === box.bottom && column === box.right
        const className = [
          'aw-grid__cell',
          cell?.kind === 'number' && waiting === undefined ? 'is-number' : '',
          cell?.kind === 'error' && waiting === undefined ? 'is-error' : '',
          waiting !== undefined ? 'is-pending' : '',
          selected ? 'is-selected' : '',
          focused ? 'is-focused' : '',
          commented?.has(cellKey(row, column)) ? 'has-comment' : '',
          proposed?.has(key) ? 'is-proposed' : '',
          edited?.has(key) ? 'is-edited' : '',
          (cell?.conditional ?? cell?.style)?.fill ? 'has-fill' : '',
          control?.allow === 'list' ? 'has-choices' : '',
          broken ? 'is-invalid' : '',
          pointed && row >= pointed.top && row <= pointed.bottom && column >= pointed.left && column <= pointed.right ? 'is-pointed' : '',
          fillTo && row >= fillTo.top && row <= fillTo.bottom && column >= fillTo.left && column <= fillTo.right ? 'is-filling' : '',
        ]
          .filter(Boolean)
          .join(' ')
        return (
          <td
            aria-selected={selected}
            className={className}
            key={column}
            onDoubleClick={(event) => {
              // A double-click in the cell's own editor selects a word.
              if (event.target instanceof Element && event.target.closest('.aw-grid__editor')) return
              // While a formula takes references, a second click is still a reference.
              if (editing?.point) return
              move({ row, column })
              startEdit({ row, column })
            }}
            onMouseDown={(event) => {
              if (keepFocus.current) event.preventDefault()
            }}
            onPointerDown={(event) => onPointerDown(event, { row, column })}
            onPointerEnter={() => onPointerEnter({ row, column })}
            style={cellLook(cell) as CSSProperties | undefined}
            title={broken ? markTitle(broken) : (edited?.get(key) ?? (cell?.input.startsWith('=') ? cell.input : (control?.hint ?? undefined)))}
          >
            {control?.allow === 'checkbox' && !isEditing ? (
              <input
                aria-label={cellName({ row, column })}
                checked={/^true$/i.test(input.trim())}
                className="aw-grid__check"
                disabled={!editable}
                onChange={() => toggle(row, column)}
                tabIndex={-1}
                type="checkbox"
              />
            ) : isEditing ? (
              <input
                aria-label={`Edit ${cellName({ row, column })}`}
                autoFocus={editing.from === 'cell'}
                className="aw-grid__editor"
                list={control?.allow === 'list' ? `aw-grid-choices-${row}-${column}` : undefined}
                onBlur={(event) => {
                  // Into the formula bar, the same edit carries on there.
                  if (event.relatedTarget instanceof Element && event.relatedTarget.hasAttribute('data-sheet-formula')) setEditing({ ...editing, from: 'bar' })
                  else commit(undefined, event.relatedTarget === null)
                }}
                onChange={(event) => setEditing({ ...editing, text: event.target.value, from: 'cell', point: null })}
                onKeyDown={onEditorKey}
                ref={cellInput}
                spellCheck={false}
                value={editing.text}
              />
            ) : (
              <span className="aw-grid__text">{waiting ?? display(cell)}</span>
            )}
            {isEditing && control?.allow === 'list' ? (
              <datalist id={`aw-grid-choices-${row}-${column}`}>
                {(control.choices ?? []).map((choice) => (
                  <option key={choice} value={choice} />
                ))}
              </datalist>
            ) : null}
            {handle ? (
              <span
                aria-hidden
                className="aw-grid__fill"
                onMouseDown={(event) => event.preventDefault()}
                onPointerDown={(event) => {
                  if (event.button !== 0) return
                  event.stopPropagation()
                  setFilling({ row, column })
                }}
              />
            ) : null}
          </td>
        )
      })}
    </tr>
  )

  const above = first * ROW_HEIGHT
  const below = Math.max(0, bodyCount - 1 - last) * ROW_HEIGHT

  return (
    <div
      aria-label={`${tab.name}, cell ${cellName(focus)}`}
      aria-multiselectable
      className={['aw-grid', dragging || pointing ? 'is-dragging' : '', filling ? 'is-filling' : ''].filter(Boolean).join(' ')}
      onCopy={(event) => onCopy(event)}
      onCut={(event) => onCopy(event, true)}
      onKeyDown={onKeyDown}
      onPaste={onPaste}
      onPointerLeave={() => {
        // Leaving the grid drops a fill that wasn't let go over it.
        keepFocus.current = false
        setDragging(false)
        setPointing(false)
        setFilling(null)
      }}
      onPointerUp={endDrag}
      ref={scroller}
      role="grid"
      tabIndex={0}
    >
      <table className="aw-grid__table">
        <colgroup>
          <col style={{ width: 48 }} />
          {columns.map((column) => (
            <col key={column} style={{ width: width(column) }} />
          ))}
        </colgroup>
        <thead className="aw-grid__head" ref={head}>
          <tr style={{ height: ROW_HEIGHT }}>
            <th aria-label="Rows and columns" className="aw-grid__corner" />
            {columns.map((column) => (
              <th
                className={[
                  'aw-grid__colhead',
                  column >= Math.min(selection.anchor.column, focus.column) && column <= Math.max(selection.anchor.column, focus.column) ? 'is-active' : '',
                ].join(' ')}
                key={column}
                scope="col"
              >
                {columnName(column)}
                {editable ? <span aria-hidden className="aw-grid__resize" onPointerDown={(event) => startResize(event, column)} /> : null}
              </th>
            ))}
          </tr>
          {frozenRows.map(renderRow)}
        </thead>
        <tbody>
          {above > 0 ? (
            <tr aria-hidden style={{ height: above }}>
              <td colSpan={columns.length + 1} />
            </tr>
          ) : null}
          {body.map(renderRow)}
          {below > 0 ? (
            <tr aria-hidden style={{ height: below }}>
              <td colSpan={columns.length + 1} />
            </tr>
          ) : null}
        </tbody>
      </table>
      {barSlot
        ? createPortal(
            <input
              aria-label={`Contents of ${cellName(editing?.position ?? focus)}`}
              className="aw-sheet__formula-input"
              data-sheet-formula
              onBlur={(event) => {
                if (!editing) return
                // Into the cell's own box, the same edit carries on there.
                if (event.relatedTarget instanceof Element && event.relatedTarget.classList.contains('aw-grid__editor')) setEditing({ ...editing, from: 'cell' })
                else commit(undefined, event.relatedTarget === null)
              }}
              onChange={(event) => {
                if (editing) setEditing({ ...editing, text: event.target.value, from: 'bar', point: null })
              }}
              onCopy={(event) => event.stopPropagation()}
              onCut={(event) => event.stopPropagation()}
              onFocus={() => {
                if (!editing) startEdit(focus, undefined, 'bar')
                else if (editing.from !== 'bar') setEditing({ ...editing, from: 'bar' })
              }}
              onKeyDown={(event) => {
                // The grid's own keys are for cells, not for text in this box.
                event.stopPropagation()
                onEditorKey(event)
              }}
              onPaste={(event) => event.stopPropagation()}
              readOnly={!editable}
              ref={barInput}
              spellCheck={false}
              value={editing ? editing.text : inputAt(focus.row, focus.column)}
            />,
            barSlot,
          )
        : null}
    </div>
  )
}
