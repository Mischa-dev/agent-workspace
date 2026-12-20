import type { Editor } from '@tiptap/core'
import { useEffect, useEffectEvent, useId, useLayoutEffect, useMemo, useRef, useState, useSyncExternalStore } from 'react'
import { createPortal } from 'react-dom'

import { Icon } from '../../ui'
import { slashMatches, type SlashController, type SlashItem } from './slash'

const GAP = 6
const EDGE = 8

/**
 * The menu "/" opens where the cursor is: type to narrow it, arrows and
 * Enter to choose, Escape to keep the "/" as text. The typing stays in the
 * page, so the menu never takes the keyboard's focus.
 */
export function SlashMenu({ controller, editor, items }: { controller: SlashController; editor: Editor; items: readonly SlashItem[] }) {
  const query = useSyncExternalStore(controller.subscribe, controller.getSnapshot)
  const usable = useMemo(() => (query ? items.filter((item) => item.enabled?.(editor) ?? true) : []), [editor, items, query])
  const found = useMemo(() => (query ? slashMatches(usable, query.query) : []), [query, usable])
  const [picked, setPicked] = useState<{ words: string; key: string } | null>(null)
  const active = Math.max(0, picked && query && picked.words === query.query ? found.findIndex((item) => item.key === picked.key) : 0)
  const list = useRef<HTMLDivElement>(null)
  const [place, setPlace] = useState<{ left: number; top: number } | null>(null)
  const id = useId()

  const choose = (item: SlashItem) => {
    const current = controller.getSnapshot()
    if (!current) return
    editor.chain().focus().deleteRange({ from: current.from, to: current.to }).run()
    item.run(editor)
  }

  // The editor asks whether anything matches, and hands over the menu's keys.
  const onKey = useEffectEvent((key: string) => {
    if (found.length === 0) return false
    if (key === 'ArrowDown' || key === 'ArrowUp') {
      const next = (active + (key === 'ArrowDown' ? 1 : found.length - 1)) % found.length
      setPicked({ words: query?.query ?? '', key: found[next].key })
      return true
    }
    choose(found[active])
    return true
  })
  useEffect(() => controller.attach((text) => slashMatches(items, text).length > 0, (key) => onKey(key)), [controller, items])

  // Under the "/", or above it where the window's end is near; kept there as the page scrolls.
  const from = query?.from ?? null
  const count = found.length
  useLayoutEffect(() => {
    if (from === null || count === 0) return
    const put = () => {
      const menu = list.current
      if (!menu || editor.isDestroyed) return
      let at: { left: number; top: number; bottom: number }
      try {
        at = editor.view.coordsAtPos(from)
      } catch {
        return
      }
      const { width, height } = menu.getBoundingClientRect()
      const below = at.bottom + GAP
      const top = below + height > window.innerHeight - EDGE && at.top - GAP - height >= EDGE ? at.top - GAP - height : below
      const left = Math.max(EDGE, Math.min(at.left, window.innerWidth - width - EDGE))
      setPlace((now) => (now && now.left === left && now.top === top ? now : { left, top }))
    }
    put()
    window.addEventListener('scroll', put, true)
    window.addEventListener('resize', put)
    return () => {
      window.removeEventListener('scroll', put, true)
      window.removeEventListener('resize', put)
    }
  }, [count, editor, from])

  // The highlighted choice stays in view as the arrows move it.
  useEffect(() => {
    list.current?.querySelector('[aria-selected="true"]')?.scrollIntoView({ block: 'nearest' })
  }, [active, count])

  if (!query || count === 0) return null
  return createPortal(
    <>
      <div
        aria-label="Insert"
        className="aw-menu aw-slash"
        id={id}
        // Choosing with the pointer keeps the cursor in the page.
        onMouseDown={(event) => event.preventDefault()}
        ref={list}
        role="listbox"
        style={place ? { left: place.left, top: place.top } : { left: 0, top: 0, visibility: 'hidden' }}
      >
        {found.map((item, index) => (
          <button
            aria-selected={index === active}
            className="aw-menu__item"
            key={item.key}
            onClick={() => choose(item)}
            onMouseMove={() => {
              if (index !== active) setPicked({ words: query.query, key: item.key })
            }}
            role="option"
            tabIndex={-1}
            type="button"
          >
            <Icon name={item.icon} size={16} />
            <span className="aw-menu__label">{item.label}</span>
          </button>
        ))}
      </div>
      <span aria-live="polite" className="aw-sr-only">
        {`${found[active].label}, ${active + 1} of ${count}`}
      </span>
    </>,
    document.body,
  )
}
