import { useEffect, useLayoutEffect, useRef, useState, type RefObject } from 'react'

import { SelectField } from './controls'

type Column = { key: string; label: string; count: number }

/** Jump horizontally without changing the vertical reading position. Columns can
 * be narrower than the viewport, and the gap between them counts too. */
export function useBoardColumnPicker({ columns, scroller, startAtContent = false, inHeading = false }: {
  columns: readonly Column[] | null
  scroller: RefObject<HTMLElement | null>
  startAtContent?: boolean
  inHeading?: boolean
}) {
  const select = useRef<HTMLSelectElement>(null)
  const opened = useRef(false)
  const restore = useRef(false)
  const [selected, setSelected] = useState<string | null>(null)
  const active = columns?.find((column) => column.key === selected) ?? columns?.[0]
  const activeKey = columns && columns.length > 1 ? active?.key : undefined

  // In a heading the native select follows the current column. Only carry
  // focus along when it was on that control, never when browsing cards.
  useLayoutEffect(() => {
    if (restore.current && document.activeElement === document.body) select.current?.focus({ preventScroll: true })
    restore.current = false
  }, [activeKey])

  // Wait until the scroller and the column headings are both mounted.
  useEffect(() => {
    const board = scroller.current
    const input = select.current
    if (!board || !input || !columns) {
      opened.current = false
      return
    }
    const markers = [...board.querySelectorAll<HTMLElement>('[data-board-column]')]
    const distance = (element: HTMLElement) => element.getBoundingClientRect().left - board.getBoundingClientRect().left
    const jump = (key: string) => {
      const marker = markers.find((element) => element.dataset.boardColumn === key)
      if (marker) board.scrollTo({ left: board.scrollLeft + distance(marker), behavior: 'instant' })
    }
    const choose = () => {
      jump(input.value)
      // Two choices can share the same stop, in which case there is no scroll event.
      sync()
    }
    const sync = () => {
      const left = board.getBoundingClientRect().left
      const end = board.scrollWidth - board.clientWidth
      let closest = Infinity
      let key = input.value
      for (const marker of markers) {
        // The last columns can be fully visible without ever reaching the
        // left edge. Compare reachable stops and keep the chosen one on ties.
        const stop = Math.min(end, board.scrollLeft + marker.getBoundingClientRect().left - left)
        const delta = Math.abs(stop - board.scrollLeft)
        if (delta > closest) break
        if (delta === closest && marker.dataset.boardColumn !== input.value) continue
        closest = delta
        key = marker.dataset.boardColumn ?? ''
      }
      if (input.value !== key) input.value = key
      if (inHeading && key !== activeKey) {
        restore.current = document.activeElement === input
        setSelected(key)
      }
    }
    if (!opened.current && startAtContent && board.scrollLeft === 0) {
      const first = columns.find((column) => column.count > 0)
      if (first) {
        input.value = first.key
        jump(first.key)
      }
    }
    opened.current = true
    sync()
    input.addEventListener('change', choose)
    board.addEventListener('scroll', sync, { passive: true })
    const observer = typeof ResizeObserver === 'undefined' ? null : new ResizeObserver(sync)
    observer?.observe(board)
    return () => {
      observer?.disconnect()
      input.removeEventListener('change', choose)
      board.removeEventListener('scroll', sync)
    }
  }, [activeKey, columns, inHeading, scroller, startAtContent])

  if (!columns || activeKey === undefined) return null
  const field = (
    <SelectField
      aria-label={inHeading ? 'Column' : undefined}
      className="aw-columnpicker"
      compact
      defaultValue={activeKey}
      label={inHeading ? undefined : 'Column'}
      ref={select}
    >
      {columns.map((column) => (
        <option key={column.key} value={column.key}>{column.label || 'No value'} ({column.count})</option>
      ))}
    </SelectField>
  )
  return { key: activeKey, field }
}
