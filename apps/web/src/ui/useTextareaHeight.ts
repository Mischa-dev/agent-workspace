import { useLayoutEffect, type RefObject } from 'react'

/** Fit an editor to its text, including when a sidebar, rotation or panel
 * edge rewraps an unchanged value. Pass null when the editor isn't mounted. */
export function useTextareaHeight(ref: RefObject<HTMLTextAreaElement | null>, value: string | null) {
  useLayoutEffect(() => {
    const element = ref.current
    if (!element || value === null) return
    const resize = () => {
      element.style.height = 'auto'
      const border = element.offsetHeight - element.clientHeight
      element.style.height = `${element.scrollHeight + border}px`
    }
    resize()
    if (typeof ResizeObserver === 'undefined') return
    let width = element.clientWidth
    const observer = new ResizeObserver(() => {
      if (!element.clientWidth || element.clientWidth === width) return
      width = element.clientWidth
      resize()
    })
    observer.observe(element)
    return () => observer.disconnect()
  }, [ref, value])
}
