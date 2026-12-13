import { useEffect } from 'react'

const KEYBOARD_MIN_SHRINK = 120
const TEXT_INPUT_TYPES = new Set(['text', 'search', 'tel', 'url', 'email', 'password', 'number'])

function hasTextEntryFocus(element: Element | null) {
  if (!(element instanceof HTMLElement) || element.inputMode === 'none') return false
  if (element instanceof HTMLInputElement) return !element.disabled && !element.readOnly && TEXT_INPUT_TYPES.has(element.type)
  if (element instanceof HTMLTextAreaElement) return !element.disabled && !element.readOnly
  return element.isContentEditable
}

/**
 * iOS keeps the page full height when the keyboard opens and pans it up.
 * Follow its visible area so the header stays put and the composer sits on
 * the keyboard. Android resizes both viewports; remember the layout height
 * from before typing so the tabs step aside there too.
 */
export function useKeyboardViewport() {
  useEffect(() => {
    const viewport = window.visualViewport
    if (!viewport || typeof window.matchMedia !== 'function' || !window.matchMedia('(pointer: coarse)').matches) {
      return undefined
    }
    const root = document.documentElement
    const readLayout = () => ({ width: root.clientWidth, height: root.clientHeight, angle: window.screen.orientation?.angle })
    let baseline = readLayout()
    let frame = 0
    const clear = () => {
      root.style.removeProperty('--app-height')
      root.style.removeProperty('--app-top')
      root.style.removeProperty('--app-inset-bottom')
      delete root.dataset.keyboard
    }
    const update = () => {
      window.cancelAnimationFrame(frame)
      frame = window.requestAnimationFrame(() => {
        // While pinch-zoomed the visible area is a magnified window, not a smaller screen.
        if (Math.abs(viewport.scale - 1) > 0.01) {
          clear()
          return
        }
        const layout = readLayout()
        // Focus can reach Send before the keyboard has finished closing.
        // Keep the unoccluded baseline until the viewport recovers.
        const tracking = hasTextEntryFocus(document.activeElement) || root.dataset.keyboard === 'open'
        if (!tracking || layout.width !== baseline.width || layout.angle !== baseline.angle || layout.height > baseline.height) {
          baseline = layout
        }
        // iOS shrinks only the visual viewport. With interactive-widget=resizes-content
        // Android shrinks both, but only a large drop while editing counts as a keyboard.
        // Recalculate even with focus held: closing the Android keyboard need not blur the field.
        const keyboardOpen =
          layout.height - viewport.height > KEYBOARD_MIN_SHRINK || (tracking && baseline.height - layout.height > KEYBOARD_MIN_SHRINK)
        root.style.setProperty('--app-height', `${Math.round(viewport.height)}px`)
        root.style.setProperty('--app-top', `${Math.round(viewport.offsetTop)}px`)
        // The keyboard covers the home indicator, so its inset would only leave a gap.
        if (keyboardOpen) root.style.setProperty('--app-inset-bottom', '0px')
        else root.style.removeProperty('--app-inset-bottom')
        if (keyboardOpen) root.dataset.keyboard = 'open'
        else delete root.dataset.keyboard
      })
    }
    update()
    viewport.addEventListener('resize', update)
    viewport.addEventListener('scroll', update)
    window.addEventListener('resize', update)
    document.addEventListener('focusin', update)
    document.addEventListener('focusout', update)
    return () => {
      window.cancelAnimationFrame(frame)
      viewport.removeEventListener('resize', update)
      viewport.removeEventListener('scroll', update)
      window.removeEventListener('resize', update)
      document.removeEventListener('focusin', update)
      document.removeEventListener('focusout', update)
      clear()
    }
  }, [])
}
