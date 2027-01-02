import { useLayoutEffect, type RefObject } from 'react'

/** Fit an editor to its text, including when a sidebar, rotation or panel
 * edge rewraps an unchanged value, or a look's own typeface arrives after the
 * first paint. Pass null when the editor isn't mounted. */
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
    const fonts = document.fonts as FontFaceSet | undefined
    fonts?.addEventListener('loadingdone', resize)
    const forgetFonts = () => fonts?.removeEventListener('loadingdone', resize)
    if (typeof ResizeObserver === 'undefined') return forgetFonts
    let width = element.clientWidth
    let frame: number | undefined
    const observer = new ResizeObserver(() => {
      if (frame !== undefined || !element.clientWidth || element.clientWidth === width) return
      // The textarea and the form around it can both be observed. Changing
      // height during delivery would invalidate an ancestor already measured.
      frame = window.requestAnimationFrame(() => {
        frame = undefined
        if (!element.clientWidth || element.clientWidth === width) return
        resize()
        width = element.clientWidth
      })
    })
    observer.observe(element)
    return () => {
      forgetFonts()
      if (frame !== undefined) window.cancelAnimationFrame(frame)
      observer.disconnect()
    }
  }, [ref, value])
}
