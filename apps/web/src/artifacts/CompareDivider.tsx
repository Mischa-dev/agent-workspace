import { useRef, useState, type KeyboardEvent, type PointerEvent } from 'react'

import { clampShare, EVEN_SHARE, MAX_SHARE, MIN_SHARE } from './compare'

/** The arrow keys move it this many percent, and four times as far with Shift. */
const KEY_STEP = 2

/**
 * The line between two designs: drag it, or focus it and use the arrow keys
 * (Home and End for the narrowest and widest, Enter or a double-click for
 * even halves). It keeps the pointer while it is dragged, and the page stops
 * the frames from taking it (`onDragging`).
 */
export function CompareDivider({
  controls,
  onDragging,
  onShare,
  share,
}: {
  /** The id of the left one. */
  controls: string
  onDragging: (dragging: boolean) => void
  onShare: (share: number) => void
  /** How much of the width the left one has, in percent. */
  share: number
}) {
  const pointer = useRef<number | null>(null)
  const [dragging, setDragging] = useState(false)
  const drag = (on: boolean) => {
    setDragging(on)
    onDragging(on)
  }
  const start = (event: PointerEvent<HTMLDivElement>) => {
    if (event.button !== 0 || pointer.current !== null) return
    pointer.current = event.pointerId
    event.currentTarget.setPointerCapture(event.pointerId)
    drag(true)
  }
  const move = (event: PointerEvent<HTMLDivElement>) => {
    const stage = event.currentTarget.parentElement?.getBoundingClientRect()
    if (pointer.current !== event.pointerId || !stage?.width) return
    onShare(clampShare(((event.clientX - stage.left) / stage.width) * 100))
  }
  const finish = (event: PointerEvent<HTMLDivElement>) => {
    if (pointer.current !== event.pointerId) return
    pointer.current = null
    drag(false)
  }
  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    const step = (event.shiftKey ? 4 : 1) * KEY_STEP
    let next: number
    if (event.key === 'ArrowRight') next = share + step
    else if (event.key === 'ArrowLeft') next = share - step
    else if (event.key === 'Home') next = MIN_SHARE
    else if (event.key === 'End') next = MAX_SHARE
    else if (event.key === 'Enter') next = EVEN_SHARE
    else return
    event.preventDefault()
    onShare(clampShare(next))
  }
  return (
    <div
      aria-controls={controls}
      aria-label="Width of the left one"
      aria-orientation="vertical"
      aria-valuemax={MAX_SHARE}
      aria-valuemin={MIN_SHARE}
      aria-valuenow={share}
      aria-valuetext={`${share}% left, ${100 - share}% right`}
      className={`aw-compare__divider${dragging ? ' is-dragging' : ''}`}
      onDoubleClick={() => onShare(EVEN_SHARE)}
      onKeyDown={onKeyDown}
      onLostPointerCapture={finish}
      onPointerCancel={finish}
      onPointerDown={start}
      onPointerMove={move}
      onPointerUp={finish}
      role="separator"
      tabIndex={0}
      title="Drag to resize, double-click for even halves"
    />
  )
}
