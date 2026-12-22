import { useState } from 'react'

const KEY = 'aw.sidebar.slim'

function remembered() {
  try {
    return window.localStorage.getItem(KEY) === '1'
  } catch {
    return false
  }
}

/**
 * Whether the sidebar shows only its places, as icons: as you last chose in
 * this browser, and always at first beside a canvas, which needs the room.
 */
export function useSlimSidebar(canvas: boolean) {
  const [chosen, setChosen] = useState(remembered)
  const [onCanvas, setOnCanvas] = useState(true)
  const slim = canvas ? onCanvas : chosen
  const toggle = () => {
    if (canvas) return setOnCanvas(!onCanvas)
    setChosen(!chosen)
    try {
      window.localStorage.setItem(KEY, chosen ? '0' : '1')
    } catch {
      // Kept for this visit only.
    }
  }
  return { slim, toggle }
}
