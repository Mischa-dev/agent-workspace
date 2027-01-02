import { useSyncExternalStore } from 'react'

import { useCoarsePointer } from './useCoarsePointer'

/** A row a finger can press, whatever the look. */
const TOUCH_ROW = 44
const STANDARD_ROW = 36

function themedRow() {
  const height = Number.parseFloat(getComputedStyle(document.documentElement).getPropertyValue('--row-default'))
  return height >= 20 ? height : STANDARD_ROW
}

/** A look changes on <html>, and its sheet may land after that. */
function whenLookChanges(onChange: () => void) {
  const watcher = new MutationObserver(onChange)
  watcher.observe(document.documentElement, { attributes: true, attributeFilter: ['data-theme', 'style'] })
  document.head.addEventListener('load', onChange, true)
  return () => {
    watcher.disconnect()
    document.head.removeEventListener('load', onChange, true)
  }
}

/**
 * How tall a data row is, in pixels: the theme's `--row-default`, which
 * `.aw-table__row` draws with. A windowed list places its rows by this, so
 * the two have to be the same number.
 */
export function useRowHeight() {
  const coarse = useCoarsePointer()
  const themed = useSyncExternalStore(whenLookChanges, themedRow)
  return coarse ? TOUCH_ROW : themed
}
