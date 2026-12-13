import { useEffect, useState, type RefObject } from 'react'

import { Icon } from '../ui'
import { jumpToTask, latestTaskLink } from './inspectTask'

/** The last keyboard stop before the composer. Show it to everyone when a
 * linked task is above the viewport. Never use the link text to infer that
 * the reader needs to act or query the server again for its title. */
export function TaskJump({ label, list, quiet }: { label: string; list: RefObject<HTMLElement | null>; quiet: boolean }) {
  const [earlier, setEarlier] = useState('')

  useEffect(() => {
    const root = list.current
    if (!root || typeof IntersectionObserver === 'undefined') return
    let link = latestTaskLink(root)
    const update = () => {
      const above = link && root.clientHeight && link.getBoundingClientRect().bottom <= root.getBoundingClientRect().top
      setEarlier(above && link ? link.getAttribute('aria-label') || link.textContent?.trim() || '' : '')
    }
    const visible = new IntersectionObserver(update, { root })
    if (link) visible.observe(link)
    const find = () => {
      const latest = latestTaskLink(root)
      if (latest === link) return
      visible.disconnect()
      link = latest
      if (link) visible.observe(link)
      update()
    }
    // Cards arrive after their messages. Ignore unrelated changes such as
    // typing indicators and streamed output. Observe just the latest link.
    const changes = new MutationObserver((records) => {
      if (link && !root.contains(link)) return find()
      for (const change of records) {
        if (change.attributeName === 'data-linked-kind') return find()
        if (link?.contains(change.target)) update()
        for (const node of change.addedNodes) {
          if (node instanceof Element && (node.matches('a[data-linked-kind="task"]') || node.querySelector('a[data-linked-kind="task"]'))) return find()
        }
      }
    })
    changes.observe(root, { childList: true, subtree: true, characterData: true, attributeFilter: ['data-linked-kind', 'aria-label'] })
    // A jump from below to above can skip an intersection altogether.
    root.addEventListener('scrollend', update)
    return () => {
      changes.disconnect()
      visible.disconnect()
      root.removeEventListener('scrollend', update)
    }
  }, [list])

  const show = Boolean(earlier && !quiet)
  return (
    <button
      aria-label={show ? `${label} · ${earlier}` : label}
      className={show ? 'aw-taskjump is-earlier' : 'aw-skip-link aw-taskjump'}
      onClick={() => jumpToTask(list.current)}
      title={label}
      type="button"
    >
      {show ? (
        <>
          <Icon name="work" size={15} />
          <span>{earlier}</span>
          <Icon name="arrow-up" size={15} />
        </>
      ) : label}
    </button>
  )
}
