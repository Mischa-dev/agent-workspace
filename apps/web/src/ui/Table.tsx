import { useLayoutEffect, useRef, useState, type CSSProperties, type KeyboardEvent, type MouseEvent, type ReactNode, type RefObject } from 'react'

import './pickers.css'

export type TableColumn = {
  id: string
  header: ReactNode
  /** A CSS grid track, such as `minmax(0, 1fr)` or `96px`. */
  width?: string
  align?: 'start' | 'end'
  /** Hidden when the table is narrow (on a phone, or beside a wide side panel), so the rest keep their room. */
  hideOnPhone?: boolean
  /** Give the title at least three touch targets of space on the smallest screens. */
  hideWhenTight?: boolean
  /** Keep a column name for screen readers, optionally just when the table narrows. */
  quietHeader?: boolean | 'narrow'
}

export type TableRow = {
  key: string
  /** 1-based position among all rows, for windowed tables. */
  index?: number
  cells?: Record<string, ReactNode>
  /** A row with one cell across the table, such as a group header. */
  full?: ReactNode
  selected?: boolean
  /** Rows that can't take focus, such as a loading row. */
  inert?: boolean
  className?: string
  label?: string
  height?: number
}

const track = (column: TableColumn) => column.width ?? 'minmax(0, 1fr)'

function tableSize(width: number) {
  return width < 328 ? 'tight' : width <= 640 ? 'narrow' : 'wide'
}

/** Whether the table itself is narrow, wherever it sits: the side panel and the sidebar take part of the window. */
function useTableSize(root: RefObject<HTMLElement | null>) {
  const [size, setSize] = useState(() => tableSize(typeof window !== 'undefined' ? window.innerWidth : 1024))
  useLayoutEffect(() => {
    const element = root.current
    if (!element || typeof ResizeObserver === 'undefined') return undefined
    const observer = new ResizeObserver(([entry]) => setSize(tableSize(entry.contentRect.width)))
    observer.observe(element)
    return () => observer.disconnect()
  }, [root])
  return size
}

const columnsStyle = (columns: TableColumn[]) => ({ '--aw-table-columns': columns.map(track).join(' ') }) as CSSProperties

/**
 * A data grid with a sticky header and keyboard row movement: Up and Down,
 * Home, End, Page Up and Page Down move between rows and Enter activates one.
 * Windowed tables pass the rows in view, their indices, the space above
 * and below, and the keys of all loaded rows for keyboard movement.
 */
export function Table({
  activeKey,
  ariaMultiselectable,
  className,
  columns,
  empty,
  bodyRef,
  label,
  onActivate,
  onActiveKeyChange,
  onMove,
  onRowClick,
  onRowKeyDown,
  rowCount,
  rowKeys,
  rows,
  spaceAfter = 0,
  spaceBefore = 0,
}: {
  activeKey?: string | null
  ariaMultiselectable?: boolean
  className?: string
  columns: TableColumn[]
  empty?: ReactNode
  /** The element that holds the rows, for windowing. */
  bodyRef?: RefObject<HTMLDivElement | null>
  label: string
  onActivate?: (key: string) => void
  /** Focus moved to another row. Windowed tables scroll it into view. */
  onActiveKeyChange?: (key: string) => void
  /** A movement key (not a click or Tab) landed on this row, to open it beside the table. */
  onMove?: (key: string) => void
  /** A click on the row itself, not on a control inside it. */
  onRowClick?: (event: MouseEvent<HTMLDivElement>, key: string) => void
  /** Keys the table doesn't handle itself, for shortcuts on the focused row. */
  onRowKeyDown?: (event: KeyboardEvent<HTMLDivElement>, key: string) => void
  rowCount?: number
  /** Keys in display order, including unmounted rows. Use null for inert rows. */
  rowKeys?: readonly (string | null)[]
  rows: TableRow[]
  spaceAfter?: number
  spaceBefore?: number
}) {
  const ownBody = useRef<HTMLDivElement>(null)
  const body = bodyRef ?? ownBody
  const root = useRef<HTMLDivElement>(null)
  const size = useTableSize(root)
  const narrow = size !== 'wide'
  const visible = columns.filter((column) => !(narrow && column.hideOnPhone) && !(size === 'tight' && column.hideWhenTight))
  const quiet = (column: TableColumn) => column.quietHeader === true || (narrow && column.quietHeader === 'narrow')
  const count = rowKeys?.length ?? rowCount
  const focusable = rows.filter((row) => !row.inert)
  // A windowed table may no longer render the last focused row after scrolling.
  const current = activeKey && focusable.some((row) => row.key === activeKey) ? activeKey : focusable[0]?.key ?? null

  const move = (event: KeyboardEvent<HTMLDivElement>, key: string) => {
    const steps: Record<string, number> = { ArrowDown: 1, ArrowUp: -1, PageDown: 10, PageUp: -10 }
    if (!Object.hasOwn(steps, event.key) && event.key !== 'Home' && event.key !== 'End') return false
    const keys = rowKeys ? rowKeys.filter((value) => value !== null) : focusable.map((row) => row.key)
    const position = keys.indexOf(key)
    const next = event.key === 'Home' ? 0 : event.key === 'End' ? keys.length - 1 : position + steps[event.key]
    event.preventDefault()
    const target = keys[Math.max(0, Math.min(next, keys.length - 1))]
    if (!target) return true
    const source = event.currentTarget
    onActiveKeyChange?.(target)
    onMove?.(target)
    // Scrolling to an unloaded part of the DOM may unmount the source.
    window.requestAnimationFrame(() => {
      if (document.activeElement !== source && document.activeElement !== document.body) return
      body.current?.querySelector<HTMLElement>(`[data-row-key="${CSS.escape(target)}"]`)?.focus()
    })
    return true
  }

  return (
    <div
      aria-label={label}
      aria-multiselectable={ariaMultiselectable || undefined}
      aria-rowcount={count !== undefined ? count + 1 : undefined}
      className={['aw-table', narrow ? 'is-narrow' : '', className].filter(Boolean).join(' ')}
      ref={root}
      role="grid"
      style={columnsStyle(visible)}
    >
      {/* Windowed rows read the sticky inset even when the header has no visible labels. */}
      <div className="aw-table__head" role="rowgroup">
        <div
          aria-rowindex={count !== undefined ? 1 : undefined}
          className={visible.every(quiet) ? 'visually-hidden' : 'aw-table__row aw-table__row--head'}
          role="row"
        >
          {visible.map((column) => (
            <div
              className={column.align === 'end' ? 'aw-table__cell is-end' : 'aw-table__cell'}
              key={column.id}
              role="columnheader"
            >
              {quiet(column) ? <span className="visually-hidden">{column.header}</span> : column.header}
            </div>
          ))}
        </div>
      </div>
      <div className="aw-table__body" ref={body} role="rowgroup">
        {spaceBefore ? <div aria-hidden="true" style={{ height: spaceBefore }} /> : null}
        {rows.map((row) => (
          <div
            aria-label={row.label}
            aria-rowindex={row.index !== undefined ? row.index + 1 : undefined}
            aria-selected={row.selected === undefined ? undefined : row.selected}
            className={['aw-table__row', row.full ? 'aw-table__row--full' : '', row.selected ? 'is-selected' : '', row.className].filter(Boolean).join(' ')}
            data-row-key={row.key}
            key={row.key}
            onClick={(event) => {
              if (!onRowClick || row.inert) return
              if ((event.target as HTMLElement).closest('a, button, input, select, textarea, label')) return
              onRowClick(event, row.key)
            }}
            onFocus={(event) => {
              if (event.target === event.currentTarget && row.key !== activeKey && !row.inert) onActiveKeyChange?.(row.key)
            }}
            onKeyDown={(event) => {
              if (event.target !== event.currentTarget || row.inert) return
              if (event.defaultPrevented || event.nativeEvent.isComposing || event.altKey || event.metaKey || event.ctrlKey) return
              if (move(event, row.key)) return
              if (event.key === 'Enter' && onActivate) {
                event.preventDefault()
                onActivate(row.key)
                return
              }
              onRowKeyDown?.(event, row.key)
            }}
            role="row"
            style={row.height ? { height: row.height } : undefined}
            tabIndex={row.inert ? undefined : row.key === current ? 0 : -1}
          >
            {row.full ? (
              <div className="aw-table__cell aw-table__cell--full" role="gridcell">
                {row.full}
              </div>
            ) : (
              visible.map((column) => (
                <div
                  className={column.align === 'end' ? 'aw-table__cell is-end' : 'aw-table__cell'}
                  key={column.id}
                  role="gridcell"
                >
                  {row.cells?.[column.id]}
                </div>
              ))
            )}
          </div>
        ))}
        {spaceAfter ? <div aria-hidden="true" style={{ height: spaceAfter }} /> : null}
        {rows.length === 0 && empty ? <div className="aw-table__empty">{empty}</div> : null}
      </div>
    </div>
  )
}
