import { useLayoutEffect, useState, type RefObject } from 'react'

import { popoverPosition, type Placement } from './popoverModel'

/** Menus, tooltips and pickers track their anchor, content and the visible viewport. */
export function useAnchoredPosition(
  anchor: HTMLElement | null,
  floating: RefObject<HTMLElement | null>,
  open: boolean,
  placement: Placement,
) {
  const [position, setPosition] = useState<{ top: number; left: number } | null>(null)
  useLayoutEffect(() => {
    const element = floating.current
    if (!open || !anchor || !element) return undefined
    const viewport = window.visualViewport
    const update = () => {
      const next = popoverPosition(
        anchor.getBoundingClientRect(),
        { width: element.offsetWidth, height: element.offsetHeight },
        placement,
        {
          top: viewport?.offsetTop,
          left: viewport?.offsetLeft,
          width: viewport?.width ?? window.innerWidth,
          height: viewport?.height ?? window.innerHeight,
        },
      )
      setPosition((previous) => previous?.top === next.top && previous.left === next.left ? previous : next)
    }
    update()
    const observer = typeof ResizeObserver === 'undefined' ? null : new ResizeObserver(update)
    observer?.observe(element)
    observer?.observe(anchor)
    viewport?.addEventListener('resize', update)
    viewport?.addEventListener('scroll', update)
    window.addEventListener('resize', update)
    window.addEventListener('scroll', update, true)
    return () => {
      observer?.disconnect()
      viewport?.removeEventListener('resize', update)
      viewport?.removeEventListener('scroll', update)
      window.removeEventListener('resize', update)
      window.removeEventListener('scroll', update, true)
    }
  }, [anchor, floating, open, placement])
  return open ? position : null
}
