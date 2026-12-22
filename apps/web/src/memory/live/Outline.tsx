import type { Editor } from '@tiptap/core'
import { useEffect, useId, useMemo, useState } from 'react'

import { Icon } from '../../ui'
import { headingsOf, showBlock, type OutlineHeading } from './blocks'

const same = (a: OutlineHeading[], b: OutlineHeading[]) =>
  a.length === b.length && a.every((heading, index) => heading.text === b[index].text && heading.level === b[index].level && heading.position === b[index].position)

/** How far under the window's top a heading counts as the one being read. */
const READING_LINE = 140

/**
 * The page's headings as a list to jump by. Beside the page where the
 * window has room, and folded above it where it doesn't. A page with fewer
 * than two headings has no outline.
 */
export function Outline({ editor, title }: { editor: Editor; title: string }) {
  const [every, setHeadings] = useState(() => headingsOf(editor.state.doc))
  // A page that opens with its own title again has said it: the list starts after it.
  const headings = useMemo(() => (every[0]?.text === title.trim() ? every.slice(1) : every), [every, title])
  const [reading, setReading] = useState(0)
  const [open, setOpen] = useState(() => window.matchMedia('(min-width: 1280px)').matches)
  const id = useId()

  useEffect(() => {
    const read = () => {
      const next = headingsOf(editor.state.doc)
      setHeadings((now) => (same(now, next) ? now : next))
    }
    editor.on('update', read)
    return () => {
      editor.off('update', read)
    }
  }, [editor])

  // The heading being read: the last one above a line near the window's top.
  useEffect(() => {
    if (headings.length < 2) return
    let frame = 0
    const measure = () => {
      frame = 0
      let current = 0
      headings.forEach((heading, index) => {
        const dom = editor.isDestroyed ? null : editor.view.nodeDOM(heading.position)
        if (dom instanceof HTMLElement && dom.getBoundingClientRect().top <= READING_LINE) current = index
      })
      setReading(current)
    }
    const onScroll = () => {
      if (!frame) frame = window.requestAnimationFrame(measure)
    }
    onScroll()
    window.addEventListener('scroll', onScroll, true)
    window.addEventListener('resize', onScroll)
    return () => {
      if (frame) window.cancelAnimationFrame(frame)
      window.removeEventListener('scroll', onScroll, true)
      window.removeEventListener('resize', onScroll)
    }
  }, [editor, headings])

  if (headings.length < 2) return null
  const top = Math.min(...headings.map((heading) => heading.level))
  return (
    <nav aria-label="On this page" className="aw-live__outline">
      {/* One piece that stays in view beside the page: its title and its list never slide over each other. */}
      <div className="aw-live__outline-stick">
        <button aria-controls={id} aria-expanded={open} className="aw-live__outline-toggle" onClick={() => setOpen((now) => !now)} type="button">
          <Icon name={open ? 'chevron-down' : 'chevron-right'} size={14} />
          On this page
        </button>
        <ol className="aw-live__outline-list" hidden={!open} id={id}>
          {headings.map((heading, index) => (
            <li key={`${heading.position}:${heading.text}`}>
              <button
                aria-current={index === reading ? 'location' : undefined}
                className="aw-live__outline-item"
                onClick={() => showBlock(editor, heading.position)}
                style={{ paddingInlineStart: `calc(var(--space-2) + ${heading.level - top} * var(--space-3))` }}
                type="button"
              >
                {heading.text}
              </button>
            </li>
          ))}
        </ol>
      </div>
    </nav>
  )
}
