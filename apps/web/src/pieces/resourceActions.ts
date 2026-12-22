import { useQuery } from '@tanstack/react-query'

import type { FileStore } from '../api/generated/operations'
import { opQuery } from '../api/ops'
import { thingHref } from '../app/thingHref'
import { toastError } from '../app/toastError'
import { showToast, type MenuEntry } from '../ui'

// One set of actions for anything kept in a space (AWD-340): a page, a
// sheet, a whiteboard and an artifact word the same action the same way,
// with the same icon, in the same order. A menu lists only the actions
// that work for that thing and that reader; nothing is shown disabled for
// the sake of the set.

type Item = Extract<MenuEntry, { label: string }>

/** A thing's permanent address with the site in front, for a clipboard or a message. */
export const thingUrl = (kind: string, id: string) => new URL(thingHref(kind, id), window.location.origin).toString()

/** Copies a thing's permanent address, which survives a rename and a move between spaces. */
export async function copyThingLink(kind: string, id: string) {
  try {
    await navigator.clipboard.writeText(thingUrl(kind, id))
    showToast({ tone: 'success', title: 'Link copied' })
  } catch (error) {
    toastError('The link wasn’t copied', error)
  }
}

/** The shared actions, each as a menu item. */
export const resourceItem = {
  copyLink: (kind: string, id: string): Item => ({ label: 'Copy link', icon: 'link', onSelect: () => void copyThingLink(kind, id) }),
  code: (onSelect: () => void): Item => ({ label: 'Repositories and pull requests', icon: 'branch', onSelect }),
  rename: (onSelect: () => void, label = 'Rename'): Item => ({ label, icon: 'pencil', onSelect }),
  history: (onSelect: () => void): Item => ({ label: 'History', icon: 'clock', onSelect }),
  outdated: (onSelect: () => void): Item => ({ label: 'Mark as out of date', icon: 'clock', onSelect }),
  stillRight: (onSelect: () => void): Item => ({ label: 'Still right', icon: 'check', onSelect }),
  copy: (onSelect: () => void): Item => ({ label: 'Make a copy', icon: 'copy', onSelect }),
  move: (onSelect: () => void): Item => ({ label: 'Move', icon: 'folder', onSelect }),
  moveSpace: (onSelect: () => void): Item => ({ label: 'Move to another space', icon: 'arrow-right', onSelect }),
  template: (onSelect: () => void): Item => ({ label: 'Save as template', icon: 'layers', onSelect }),
  share: (onSelect: () => void): Item => ({ label: 'Share', icon: 'users', onSelect }),
  /** A copy put into an outside store connected to the workspace. */
  sendCopy: (onSelect: () => void): Item => ({ label: 'Send a copy to a file source', icon: 'send', onSelect }),
  access: (onSelect: () => void): Item => ({ label: 'Who can see it', icon: 'lock', onSelect }),
  archive: (onSelect: () => void): Item => ({ label: 'Archive', icon: 'archive', onSelect }),
  restore: (onSelect: () => void): Item => ({ label: 'Restore', icon: 'undo', onSelect }),
}

/**
 * A thing's menu, in the order every such menu keeps: its link; the thing
 * itself (rename, history, what only its kind has); where it lives and who
 * sees it (copy, move, access); what leaves the app (downloads); and last
 * what puts it away. Empty groups leave no separator behind.
 */
export function resourceMenu(groups: { link?: (MenuEntry | null | false)[]; about?: (MenuEntry | null | false)[]; place?: (MenuEntry | null | false)[]; out?: (MenuEntry | null | false)[]; end?: (MenuEntry | null | false)[] }): MenuEntry[] {
  const menu: MenuEntry[] = []
  for (const group of [groups.link, groups.about, groups.place, groups.out, groups.end]) {
    const items = (group ?? []).filter((item): item is MenuEntry => Boolean(item))
    if (items.length === 0) continue
    if (menu.length) menu.push({ separator: true })
    menu.push(...items)
  }
  return menu
}

/**
 * The outside stores connected to the workspace as file sources, asked
 * only where an action would use one. They are here, with the actions
 * every kind of thing shares, so that a page showing those actions loads
 * nothing more to know whether a store exists.
 */
export function useFileStores(enabled = true) {
  return useQuery({ ...opQuery('file_store_list', {}), enabled, retry: false, staleTime: 5 * 60_000 })
}

/** The stores that answer now, and of those the ones that take new files. */
export function readyStores(stores: FileStore[] | undefined): FileStore[] {
  return (stores ?? []).filter((store) => !store.problem)
}

export function storesTakingFiles(stores: FileStore[] | undefined): FileStore[] {
  return readyStores(stores).filter((store) => store.takesFiles)
}
