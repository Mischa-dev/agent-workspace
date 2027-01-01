import { createContext, startTransition, useContext, useEffect, useState, type ReactNode } from 'react'

const Opening = createContext<{ columns: number; rows: number } | null>(null)

/**
 * Mount this with the first board data. Only the first paint can defer cards.
 * Regrouping replaces the columns inside the same scroller, so shortening
 * those lists even briefly would clamp its scroll position.
 */
export function BoardGrid({ children, immediate, lanes }: { children: ReactNode; immediate: boolean; lanes: boolean }) {
  const [opening, setOpening] = useState(() => {
    if (immediate || lanes || typeof window === 'undefined') return null
    // Desktop columns start at 240px. On phones include the next column's edge.
    return { columns: Math.max(2, Math.ceil(window.innerWidth / 240)), rows: Math.ceil(window.innerHeight / 64) }
  })
  if ((immediate || lanes) && opening !== null) setOpening(null)
  useEffect(() => {
    if (opening === null) return
    // Allow a paint before the rest of the page. Input can interrupt this work.
    let frame = requestAnimationFrame(() => {
      frame = requestAnimationFrame(() => startTransition(() => setOpening(null)))
    })
    return () => cancelAnimationFrame(frame)
  }, [opening])
  return (
    <Opening.Provider value={opening}>
      <div className={lanes ? 'aw-tboard__grid' : 'aw-tboard__grid aw-tboard__grid--fill'}>{children}</div>
    </Opening.Provider>
  )
}

/** Keep the first nonempty column's keyboard tab stop even if it is offscreen. */
export function BoardCardList({ children, column, first }: { children: ReactNode[]; column: number; first?: boolean }) {
  const opening = useContext(Opening)
  let count = children.length
  if (opening) {
    if (column >= opening.columns && !first) count = 0
    else if (count > opening.rows * 2) count = opening.rows
  }
  const busy = count < children.length
  return (
    <ol aria-busy={busy || undefined} className="aw-tboard__cards">
      {busy ? children.slice(0, count) : children}
    </ol>
  )
}
