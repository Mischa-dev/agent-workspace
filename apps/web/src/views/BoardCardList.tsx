import { startTransition, useEffect, useState, type ReactNode } from 'react'

/**
 * A board page can be hundreds of cards, each with controls and labels to
 * measure. Draw at least a screenful per visible column before mounting the rest.
 * Keep the real cards and their natural heights for scrolling, focus and
 * drag geometry. The full page is already loaded, including all shortcuts.
 */
export function BoardCardList({ children, column, immediate }: { children: ReactNode[]; column: number; immediate: boolean }) {
  const [limit, setLimit] = useState(() => {
    if (immediate || typeof window === 'undefined') return null
    // The desktop grid starts at 240px per column. On phones two
    // columns cover the screen, including the edge of the next column.
    if (column >= Math.max(2, Math.ceil(window.innerWidth / 240))) return 0
    // Even a compact card has a title, a control row and vertical padding.
    const first = Math.ceil(window.innerHeight / 64)
    return children.length > first * 2 ? first : null
  })
  // Once someone starts interacting, never put the later cards away again.
  if (immediate && limit !== null) setLimit(null)
  useEffect(() => {
    if (limit === null) return
    // Allow a paint before the rest of the page. Input can interrupt this work.
    let frame = requestAnimationFrame(() => {
      frame = requestAnimationFrame(() => startTransition(() => setLimit(null)))
    })
    return () => cancelAnimationFrame(frame)
  }, [limit])
  return (
    <ol aria-busy={limit !== null || undefined} className="aw-tboard__cards">
      {limit === null ? children : children.slice(0, limit)}
    </ol>
  )
}
