import { useEffect, useRef, type RefObject } from 'react'

import { SelectField } from './controls'

type Column = { key: string; label: string; count: number }

/** Jump horizontally without changing the vertical reading position. Columns can
 * be narrower than the viewport, and the gap between them counts too. */
export function BoardColumnPicker({ columns, scroller, startAtContent = false }: {
  columns: readonly Column[]
  scroller: RefObject<HTMLElement | null>
  startAtContent?: boolean
}) {
  const select = useRef<HTMLSelectElement>(null)
  const opened = useRef(false)
  // The board follows the picker in tab order. Its ref is attached after
  // the picker's layout effects on the first commit at a narrow width.
  useEffect(() => {
    const board = scroller.current
    const input = select.current
    if (!board || !input) return
    const markers = [...board.querySelectorAll<HTMLElement>('[data-board-column]')]
    const distance = (element: HTMLElement) => element.getBoundingClientRect().left - board.getBoundingClientRect().left
    const jump = (key: string) => {
      const marker = markers.find((element) => element.dataset.boardColumn === key)
      if (marker) board.scrollTo({ left: board.scrollLeft + distance(marker), behavior: 'instant' })
    }
    const choose = () => jump(input.value)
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
  }, [columns, scroller, startAtContent])

  return (
    <SelectField className="aw-columnpicker" compact label="Column" ref={select}>
      {columns.map((column) => (
        <option key={column.key} value={column.key}>{column.label || 'No value'} ({column.count})</option>
      ))}
    </SelectField>
  )
}
