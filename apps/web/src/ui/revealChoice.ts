/** Ref for the current option in a horizontally scrolling strip. Move
 * only the strip, so restoring a tab never scrolls a containing page or
 * opens a keyboard. Recheck after a resize or a font change. */
export function revealChoice(choice: HTMLElement | null, strip = choice?.parentElement) {
  if (!choice || !strip) return
  const reveal = () => {
    if (!strip.clientWidth || strip.scrollWidth <= strip.clientWidth) return
    const left = strip.getBoundingClientRect().left + strip.clientLeft
    const selected = choice.getBoundingClientRect()
    const before = selected.left - left
    const after = selected.right - left - strip.clientWidth
    if (before < 0 || selected.width >= strip.clientWidth) strip.scrollLeft += before
    else if (after > 0) strip.scrollLeft += after
  }
  reveal()
  if (typeof ResizeObserver === 'undefined') return
  const observer = new ResizeObserver(reveal)
  observer.observe(strip)
  observer.observe(choice)
  // A quick expand and collapse can reset scrollLeft between two frames
  // with the same observed width. Keep keyboard focus fully in view too.
  if (choice === document.activeElement) window.addEventListener('resize', reveal)
  return () => {
    observer.disconnect()
    window.removeEventListener('resize', reveal)
  }
}
