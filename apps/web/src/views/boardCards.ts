import { useCallback, useLayoutEffect, useRef } from 'react'

/** A card can appear in multiple columns. Only the last separator precedes its id. */
export const dragIdFor = (columnKey: string, cardId: string) => `${columnKey}|${cardId}`

export function splitDragId(dragId: string) {
  const at = dragId.lastIndexOf('|')
  return { columnKey: dragId.slice(0, at), cardId: dragId.slice(at + 1) }
}

// Every card shares the same handlers. Keep their identity stable so that
// a focus or selection change doesn't redraw the whole board. Only publish
// committed state, including the latest selection, permissions and drag.
export function useCardHandler<Args extends unknown[]>(handler: (...args: Args) => void) {
  const latest = useRef(handler)
  useLayoutEffect(() => {
    latest.current = handler
  }, [handler])
  return useCallback((...args: Args) => latest.current(...args), [])
}
