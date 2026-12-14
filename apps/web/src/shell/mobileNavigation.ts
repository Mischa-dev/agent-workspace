import { createContext, useContext, useSyncExternalStore } from 'react'

/** Phone widths, where the rail and sidebar become one drawer. Matches shell.css. */
export const MOBILE_QUERY = '(max-width: 860px)'

/** A temporary Back entry, including one a panel kept through a router
 * replace. A second sheet over that panel has its own marker on top. */
export function sheetMarker(state: unknown) {
  const entry = state as { awSheet?: unknown; usr?: { conversationSheet?: unknown } } | null
  const marker = entry?.awSheet ?? entry?.usr?.conversationSheet
  return typeof marker === 'string' ? marker : undefined
}

// Four columns leave less than a readable conversation at small laptop and tablet widths.
const PANEL_QUERY = '(max-width: 1119px)'

export function isMobileWidth() {
  return typeof window.matchMedia === 'function' && window.matchMedia(MOBILE_QUERY).matches
}

function subscribeTo(media: string) {
  return (onChange: () => void) => {
    if (typeof window.matchMedia !== 'function') return () => undefined
    const query = window.matchMedia(media)
    query.addEventListener?.('change', onChange)
    return () => query.removeEventListener?.('change', onChange)
  }
}

const subscribeWidth = subscribeTo(MOBILE_QUERY)
const subscribePanel = subscribeTo(PANEL_QUERY)

export function isPanelOverlay() {
  return typeof window.matchMedia === 'function' && window.matchMedia(PANEL_QUERY).matches
}

export function usePanelOverlay() {
  return useSyncExternalStore(subscribePanel, isPanelOverlay, () => false)
}

/** Whether the window is phone width now, following it as it changes. */
export function useMobileWidth() {
  return useSyncExternalStore(subscribeWidth, isMobileWidth, () => false)
}

type ShellHeader = {
  /** Opens the navigation drawer, returning focus to `trigger` when it closes. */
  openNavigation: (trigger: HTMLElement | null) => void
  navigationOpen: boolean
}

export const ShellHeaderContext = createContext<ShellHeader | null>(null)

/** Lets a conversation header carry the phone menu button, since it replaces the shell's own bar there. */
export function useShellHeader() {
  return useContext(ShellHeaderContext)
}
