import type { Editor } from '@tiptap/core'
import { GripVertical } from 'lucide-react'
import { useEffect, useEffectEvent, useRef, useState, type RefObject } from 'react'

import { Icon, Menu } from '../../ui'
import { blockMenu, type BlockMenuOptions } from './blockMenu'
import { blockAtIndex, dragBlock, topBlockAt } from './blocks'

type Held = { index: number; top: number }

/**
 * The handle beside the block under the pointer: press it for the block's
 * menu, or drag it to move the block. It is for a pointer that hovers; the
 * toolbar's block menu does the same for the block the cursor is in.
 */
export function BlockHandle({ canvas, editor, options }: { canvas: RefObject<HTMLDivElement | null>; editor: Editor; options: BlockMenuOptions }) {
  const [held, setHeld] = useState<Held | null>(null)
  // The menu takes the button's own ref, so the button is found through its box.
  const box = useRef<HTMLDivElement>(null)
  const menuOpen = () => box.current?.querySelector('button')?.getAttribute('aria-expanded') === 'true'

  const over = useEffectEvent((event: MouseEvent) => {
    // The handle stays with its block while its menu is open.
    if (menuOpen()) return
    const root = editor.view.dom
    let element = event.target instanceof Element ? event.target : null
    if (!element || !root.contains(element) || element === root) return
    while (element.parentElement && element.parentElement !== root) element = element.parentElement
    let position: number
    try {
      position = editor.view.posAtDOM(element, 0)
    } catch {
      return
    }
    const block = topBlockAt(editor.state.doc, position)
    const frame = canvas.current
    if (!block || !frame) return
    const top = element.getBoundingClientRect().top - frame.getBoundingClientRect().top
    setHeld((now) => (now && now.index === block.index && Math.abs(now.top - top) < 1 ? now : { index: block.index, top }))
  })
  const away = useEffectEvent(() => {
    if (!menuOpen()) setHeld(null)
  })
  useEffect(() => {
    const frame = canvas.current
    if (!frame) return
    const onMove = (event: MouseEvent) => over(event)
    const onLeave = () => away()
    frame.addEventListener('mousemove', onMove)
    frame.addEventListener('mouseleave', onLeave)
    return () => {
      frame.removeEventListener('mousemove', onMove)
      frame.removeEventListener('mouseleave', onLeave)
    }
  }, [canvas])
  // The page changes under the handle (someone types above it): it stays with its place in the page.
  const settle = useEffectEvent(() => {
    if (menuOpen()) return
    setHeld((now) => {
      const frame = canvas.current
      const block = now ? blockAtIndex(editor.state.doc, now.index) : null
      const dom = block ? editor.view.nodeDOM(block.position) : null
      if (!now || !frame || !(dom instanceof Element)) return null
      const top = dom.getBoundingClientRect().top - frame.getBoundingClientRect().top
      return Math.abs(now.top - top) < 1 ? now : { index: now.index, top }
    })
  })
  useEffect(() => {
    const changed = () => settle()
    editor.on('update', changed)
    return () => {
      editor.off('update', changed)
    }
  }, [editor])

  if (!held) return null
  const block = blockAtIndex(editor.state.doc, held.index)
  if (!block) return null
  return (
    <div className="aw-live__handle" ref={box} style={{ top: held.top }}>
      <Menu
        items={blockMenu(editor, held.index, options)}
        label="Block"
        trigger={
          <button
            aria-label="Block actions. Drag to move the block."
            className="aw-live__grip"
            draggable
            onDragEnd={() => setHeld(null)}
            onDragStart={(event) => {
              dragBlock(editor, block.position, event.dataTransfer)
            }}
            type="button"
          >
            <Icon name={GripVertical} size={16} />
          </button>
        }
      />
    </div>
  )
}
