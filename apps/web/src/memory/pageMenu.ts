import { resourceItem, resourceMenu } from '../pieces/resourceActions'
import type { MenuEntry } from '../ui'
import { pageDownloadItems } from './pageDownloads'

/**
 * A page's menu, from the shared set (AWD-340): the link first, then the
 * page itself, where it lives, and what leaves the app. Each action is
 * given only when it works for this page and this reader.
 */
export function pageMenu({
  pageId,
  details,
  outdated,
  copy,
  template,
  move,
  code,
  send,
  downloads,
}: {
  pageId: string
  details: (() => void) | null
  /** Says the page is no longer right, where nobody has yet. */
  outdated: (() => void) | null
  copy: (() => void) | null
  template: (() => void) | null
  move: (() => void) | null
  /** The repositories and pull requests the page is about. */
  code: (() => void) | null
  /** A copy to an outside store connected to the workspace. */
  send: (() => void) | null
  downloads: boolean
}): MenuEntry[] {
  return resourceMenu({
    link: [resourceItem.copyLink('page', pageId)],
    about: [details && resourceItem.rename(details, 'Edit details'), code && resourceItem.code(code), outdated && resourceItem.outdated(outdated)],
    place: [copy && resourceItem.copy(copy), template && resourceItem.template(template), move && resourceItem.moveSpace(move)],
    out: [...(downloads ? pageDownloadItems(pageId) : []), send && resourceItem.sendCopy(send)],
  })
}
