/**
 * The one "focus belongs elsewhere" rule. A key pressed in a field, menu,
 * listbox, dialog or popover is that control's, not the page's: a list
 * doesn't move and a side panel doesn't close. Shared by `useListKeys`,
 * `SidePanel`, `Sheet` and the grid keys.
 */
export function inOwnControl(target: EventTarget | null) {
  if (!(target instanceof HTMLElement)) return false
  if (target.isContentEditable) return true
  return Boolean(target.closest('input, textarea, select, [role="menu"], [role="listbox"], .aw-popover'))
}

/** A dialog or popover is open above the page: it has the keys. */
export function overlayOpen() {
  return Boolean(document.querySelector('[data-focus-layer], .aw-dialog-layer, .aw-popover, .aw-k-sheet-layer, [role="menu"]'))
}

/** Programmatic focus may include a heading or a menu item with tabindex=-1. */
export function canFocus(element: HTMLElement) {
  if (element.closest('[inert], [hidden], [aria-hidden="true"]') || element.matches(':disabled, input[type="hidden"]')) return false
  if (element.checkVisibility) return element.checkVisibility({ visibilityProperty: true })
  if (getComputedStyle(element).visibility === 'hidden') return false
  for (let parent: HTMLElement | null = element; parent; parent = parent.parentElement) {
    if (getComputedStyle(parent).display === 'none') return false
  }
  return true
}

export function canTabTo(element: HTMLElement) {
  return (element.tabIndex >= 0 || (element.isContentEditable && !element.hasAttribute('tabindex'))) && canFocus(element)
}

/** Drawers, sheets and dialogs use the same controls for both directions of Tab. */
export function tabStops(root: HTMLElement) {
  const candidates = 'a[href], button, input, select, textarea, summary, [tabindex], [contenteditable="true"]'
  return Array.from(root.querySelectorAll<HTMLElement>(candidates)).filter(canTabTo)
}

/** Leave a portal in the trigger's tab order. Its parent dialog cannot
 * wrap a Tab originating in the portal, so handle the two ends here. */
export function resumeTab(anchor: HTMLElement, event: Pick<KeyboardEvent, 'shiftKey' | 'preventDefault'>) {
  const modal = anchor.closest<HTMLElement>('[aria-modal="true"]')
  if (modal) {
    const stops = tabStops(modal)
    const first = stops[0]
    const last = stops.at(-1)
    if (anchor === (event.shiftKey ? first : last)) {
      event.preventDefault()
      const target = event.shiftKey ? last : first
      target?.focus()
      return
    }
  }
  anchor.focus({ preventScroll: true })
}

/** For page-wide keys (a list's j and k): a side panel and dialogs keep theirs too. */
export function belongsElsewhere(target: EventTarget | null) {
  if (inOwnControl(target)) return true
  return target instanceof HTMLElement && Boolean(target.closest('[role="dialog"], #context-region, .aw-k-sidepanel'))
}
