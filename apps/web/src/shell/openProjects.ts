import { useCallback, useSyncExternalStore } from 'react'

// Which projects are unfolded in the sidebar, kept in this browser. Losing it
// costs a click, so storage failures are ignored.
const KEY = 'aw.sidebar.open-projects'
const listeners = new Set<() => void>()

function stored() {
  try {
    return window.localStorage.getItem(KEY) ?? '{}'
  } catch {
    return '{}'
  }
}

function parsed(raw: string): Record<string, boolean> {
  try {
    const value: unknown = JSON.parse(raw)
    return value && typeof value === 'object' && !Array.isArray(value) ? (value as Record<string, boolean>) : {}
  } catch {
    return {}
  }
}

function subscribe(changed: () => void) {
  listeners.add(changed)
  return () => void listeners.delete(changed)
}

/**
 * Whether each project is unfolded: as you last left it, else open while you
 * are in it, or when it is one of the few that are open to begin with.
 */
export function useOpenProjects(currentId: string | null, atFirst: readonly string[] = []) {
  const raw = useSyncExternalStore(subscribe, stored, () => '{}')
  const choices = parsed(raw)
  const isOpen = (id: string) => choices[id] ?? (id === currentId || atFirst.includes(id))
  const setOpen = useCallback((id: string, open: boolean) => {
    try {
      window.localStorage.setItem(KEY, JSON.stringify({ ...parsed(stored()), [id]: open }))
    } catch {
      return
    }
    for (const listener of listeners) listener()
  }, [])
  return { isOpen, setOpen }
}
