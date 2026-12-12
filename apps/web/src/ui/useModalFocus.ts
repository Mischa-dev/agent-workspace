import { useEffect, useRef, type RefObject } from 'react'

import { canFocus, inOwnControl, tabStops } from './focusRule'

function initialControl(dialog: HTMLElement) {
  const preferred = Array.from(dialog.querySelectorAll<HTMLElement>('[data-autofocus]')).find(canFocus)
  if (preferred) return preferred
  const controls = tabStops(dialog)
  return controls.find((control) => control.matches('.aw-dialog__body :is(input, textarea, select)')) ??
    controls.find((control) => control.matches('.aw-dialog__foot .aw-btn:not(.aw-btn--danger)')) ??
    controls[0] ?? dialog
}

/** Dialogs and full-screen media can open over each other. Only the top
 * layer takes keys. Closing it gives focus back without scrolling its parent. */
export function useModalFocus({
  open,
  onClose,
  returnFocus,
  detail = false,
}: {
  open: boolean
  onClose: () => void
  returnFocus?: RefObject<HTMLElement | null>
  detail?: boolean
}) {
  const panel = useRef<HTMLDivElement>(null)
  const returnRef = useRef(returnFocus)
  const closeRef = useRef(onClose)
  useEffect(() => {
    closeRef.current = onClose
    returnRef.current = returnFocus
  }, [onClose, returnFocus])

  useEffect(() => {
    if (!open || !panel.current) return undefined
    const restore = document.activeElement as HTMLElement | null
    // A pointer press needn't focus the button it clicked. Find the previous
    // surface in portal order even when the browser left focus on the body.
    const dialogs = Array.from(document.querySelectorAll<HTMLElement>('[data-focus-layer]'))
    const root = dialogs[dialogs.indexOf(panel.current) - 1] ?? document.querySelector<HTMLElement>('#root')
    const rootWasInert = root?.hasAttribute('inert') ?? false
    root?.setAttribute('inert', '')
    const first = detail ? panel.current : initialControl(panel.current)
    first.focus({ preventScroll: true })
    const onKey = (event: KeyboardEvent) => {
      const dialog = panel.current
      // A picker or another dialog above us owns this key. A single Escape
      // must never dismiss the task along with the editor it opened.
      if (!dialog || event.defaultPrevented || event.isComposing || dialog.closest('[inert]')) return
      if (event.target instanceof Element && event.target.closest('.aw-popover, .aw-k-sheet, [role="menu"]')) return
      if (event.key === 'Escape') {
        if (detail && inOwnControl(event.target)) return
        event.preventDefault()
        closeRef.current()
        return
      }
      if (event.key !== 'Tab') return
      const controls = tabStops(dialog)
      if (!controls.length) {
        event.preventDefault()
        dialog.focus()
        return
      }
      const firstControl = controls[0]
      const lastControl = controls[controls.length - 1]
      const outside = document.activeElement === dialog || !dialog.contains(document.activeElement)
      if (event.shiftKey && (document.activeElement === firstControl || outside)) {
        event.preventDefault()
        lastControl.focus()
      } else if (!event.shiftKey && (document.activeElement === lastControl || outside)) {
        event.preventDefault()
        firstControl.focus()
      }
    }
    document.addEventListener('keydown', onKey)
    return () => {
      document.removeEventListener('keydown', onKey)
      if (!rootWasInert) root?.removeAttribute('inert')
      const target = returnRef.current?.current ?? restore
      // The parent can take focus as soon as it stops being inert. Waiting
      // for a frame leaves the next keystroke on the document instead.
      if (target?.isConnected && document.activeElement === document.body && canFocus(target)) target.focus({ preventScroll: true })
    }
  }, [detail, open])

  return panel
}
