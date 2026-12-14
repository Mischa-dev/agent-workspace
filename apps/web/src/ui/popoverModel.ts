export type PopoverPlacement = 'bottom-start' | 'bottom-end' | 'top-start' | 'right-start'
export type Placement = PopoverPlacement | 'top' | 'bottom' | 'right'
type Size = { width: number; height: number }

const GAP = 6
const EDGE = 8

/** Fixed coordinates live in the layout viewport. The keyboard may pan the
 * smaller visible rectangle away from its origin, in either direction. */
export function popoverPosition(anchor: DOMRect, size: Size, placement: Placement, viewport: Size & { top?: number; left?: number }) {
  const x = viewport.left ?? 0
  const y = viewport.top ?? 0
  const end = x + viewport.width - EDGE
  const bottom = y + viewport.height - EDGE
  const above = anchor.top - size.height - GAP
  const below = anchor.bottom + GAP
  let top = placement.startsWith('top') ? above : below
  let left = anchor.left
  if (placement === 'bottom-end') left = anchor.right - size.width
  if (placement === 'top' || placement === 'bottom') left += (anchor.width - size.width) / 2
  if (placement === 'right' || placement === 'right-start') {
    left = anchor.right + GAP
    if (left + size.width > end && anchor.left - size.width - GAP >= x + EDGE) left = anchor.left - size.width - GAP
    top = placement === 'right' ? anchor.top + (anchor.height - size.height) / 2 : anchor.top
  } else if (placement.startsWith('bottom') && below + size.height > bottom && above >= y + EDGE) {
    top = above
  } else if (placement.startsWith('top') && above < y + EDGE) {
    top = below
  }
  return {
    top: Math.max(y + EDGE, Math.min(top, bottom - size.height)),
    left: Math.max(x + EDGE, Math.min(left, end - size.width)),
  }
}

