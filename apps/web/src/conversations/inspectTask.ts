import type { MouseEvent } from 'react'

import { CURRENT_WORKSPACE, spaceIdOf, workspaceSlugOf } from '../app/href'
import { thingAt } from '../modules/references/thingLinks'
import { parseTaskKey } from '../shell/shortcuts'

export type TaskTarget = { path: string } & (
  | { kind: 'key'; key: string }
  | { kind: 'task'; id: string; projectId: string | null }
)

/** Only resolved references in this timeline participate. A plain link
 * whose preview the reader cannot access doesn't offer a jump. */
export function latestTaskLink(scope: Element | null) {
  const links = scope?.querySelectorAll<HTMLAnchorElement>('.aw-msg a[data-linked-kind="task"]')
  return links?.item(links.length - 1) ?? null
}

export function jumpToTask(scope: Element | null) {
  const link = latestTaskLink(scope)
  if (!link) return
  link.focus({ preventScroll: true })
  link.scrollIntoView({ block: 'center', inline: 'nearest' })
}

/** Leave deep links, downloads, new tabs, other workspaces and modified clicks to the original link. */
export function taskTarget(event: MouseEvent<HTMLElement>, workspace: string, workspaceId?: string): { link: HTMLAnchorElement; target: TaskTarget } | null {
  if (event.defaultPrevented || event.button !== 0 || event.ctrlKey || event.metaKey || event.altKey || event.shiftKey) return null
  const link = event.target instanceof Element ? event.target.closest('a[href]') : null
  if (!(link instanceof HTMLAnchorElement) || !event.currentTarget.contains(link)) return null
  if (link.hasAttribute('download') || (link.target && link.target !== '_self')) return null
  if (link.origin !== window.location.origin || link.hash || link.search) return null
  const path = link.pathname
  const slug = workspaceSlugOf(path)
  if (slug && slug !== CURRENT_WORKSPACE && slug !== workspace && slug !== workspaceId) return null
  const key = parseTaskKey(path.slice(1))
  if (key) return { link, target: { kind: 'key', key: key.key, path } }
  const address = thingAt(path)
  if (address?.kind !== 'task') return null
  return { link, target: { kind: 'task', id: address.id, projectId: spaceIdOf(path), path } }
}
