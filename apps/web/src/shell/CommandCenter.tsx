import { lazy, Suspense, useEffect, useMemo, useRef } from 'react'
import { useNavigate } from 'react-router-dom'

import { useWorkspaceHref } from '../app/workspace'
import { MARK_READ_EVENT } from '../conversations/markReadEvent'
import { useHomeExperience, useProjectExperience } from '../experience/layout'
import { moduleShortcuts } from '../modules/registry'
import { useProjects } from '../projects/hooks'
import { projectSettingsHref } from '../settings/paths'
import { createTaskHref } from '../work-items/links'
import { closeCommandMenu, openCommandMenu, openMarkAllRead, openShortcutSheet, useCommandState } from './commandStore'
import { loadShellLazy } from './loadShellLazy'
import { createShortcutMatcher, type ShellAction, type ShortcutAction } from './shortcuts'
import { shortcutOn } from './shortcutModules'
import { projectPath, useRouteProject } from './useRouteProject'

const loadPalette = () => import('./CommandPalette')

/** ⌥↑ and ⌥↓, loaded on first use to keep them out of the first page load. */
function moveInSidebar(direction: 1 | -1, unreadOnly: boolean) {
  void loadShellLazy().then((module) => module.moveInSidebar(direction, unreadOnly))
}
const CommandPalette = lazy(() => loadPalette().then((module) => ({ default: module.CommandPalette })))

/**
 * Cmd+K from anywhere, and the global keyboard shortcuts. The menu and the
 * shortcut sheet (CommandPalette) load on first open and are prefetched once
 * the browser is idle, so they stay out of the first page load.
 */
export function CommandCenter() {
  const navigate = useNavigate()
  const state = useCommandState()
  const projectsQuery = useProjects()
  const projects = useMemo(
    () => (projectsQuery.data?.projects ?? []).filter((project) => !project.archivedAt),
    [projectsQuery.data?.projects],
  )
  const current = useRouteProject(projects)
  const currentRef = useRef(current)
  // AWD-75: shortcuts of modules that are off where they act do nothing, nor
  // while those settings load (shortcutOn). This hides in the app; the
  // server checks access on its own.
  const projectExperience = useProjectExperience(current?.id)
  const homeExperience = useHomeExperience()
  const experiences = { project: current ? projectExperience : null, home: homeExperience }
  const experienceRef = useRef(experiences)
  // The keys open the workspace's pages in the workspace the person is in.
  const href = useWorkspaceHref()
  const hrefRef = useRef(href)
  useEffect(() => {
    currentRef.current = current
    experienceRef.current = experiences
    hrefRef.current = href
  })

  useEffect(() => {
    const prefetch = () => void loadPalette().catch(() => undefined)
    if (typeof window.requestIdleCallback === 'function') {
      const handle = window.requestIdleCallback(prefetch, { timeout: 5000 })
      return () => window.cancelIdleCallback(handle)
    }
    const timer = window.setTimeout(prefetch, 2000)
    return () => window.clearTimeout(timer)
  }, [])

  useEffect(() => {
    const press = createShortcutMatcher()
    const go = (to: string) => navigate(to)
    const inProject = (rest: string) => {
      const project = currentRef.current
      if (project) go(projectPath(project.id, rest))
      else openCommandMenu()
    }
    const handlers: Record<Exclude<ShellAction, 'mark-read'>, () => void> = {
      'command-menu': () => openCommandMenu(),
      'shortcut-sheet': openShortcutSheet,
      'create-task': () => {
        const project = currentRef.current
        // Keeps the open tasks view (filters, board, open task) behind the dialog.
        if (project) go(createTaskHref(project.id, window.location))
        else openCommandMenu('Create task in')
      },
      search: () => go(hrefRef.current('/search')),
      'mark-all-read': openMarkAllRead,
      'all-unreads': () => go(hrefRef.current('/inbox?view=unread')),
      'all-threads': () => go(hrefRef.current('/threads')),
      'previous-conversation': () => moveInSidebar(-1, false),
      'next-conversation': () => moveInSidebar(1, false),
      'previous-unread': () => moveInSidebar(-1, true),
      'next-unread': () => moveInSidebar(1, true),
      'go-home': () => go(hrefRef.current('/home')),
      'go-settings': () => {
        const project = currentRef.current
        go(project ? projectSettingsHref(project.id) : '/settings')
      },
      'go-appearance': () => go('/settings/account/appearance'),
    }
    // W1.13: a module's G keys open its registered pages.
    const registered = new Map(moduleShortcuts().map((shortcut) => [shortcut.action as string, shortcut]))
    const run = (action: Exclude<ShortcutAction, 'mark-read'>) => {
      const shortcut = registered.get(action)
      if (shortcut) {
        if (shortcut.inProject) inProject(shortcut.path)
        else go(hrefRef.current(shortcut.path))
        return
      }
      if (action in handlers) handlers[action as keyof typeof handlers]()
    }
    const onKey = (event: KeyboardEvent) => {
      if (event.defaultPrevented) return
      const action = press(event)
      if (!action) return
      const { project, home } = experienceRef.current
      if (!shortcutOn(action, project, home)) return
      // Leave Escape for the page (e.g. cancel a board move) unless an open
      // conversation has something to mark read.
      if (action === 'mark-read') {
        if (!window.dispatchEvent(new Event(MARK_READ_EVENT, { cancelable: true }))) event.preventDefault()
        return
      }
      event.preventDefault()
      // One sheet: it lists the task list and board keys too, so a page's own
      // "?" listener (on window, after this one) doesn't open a second.
      if (action === 'shortcut-sheet') event.stopPropagation()
      if (action === 'command-menu' && document.querySelector('.aw-cmdk')) {
        closeCommandMenu()
        return
      }
      run(action)
    }
    document.addEventListener('keydown', onKey)
    return () => document.removeEventListener('keydown', onKey)
  }, [navigate])

  return state.open ? (
    <Suspense fallback={null}>
      <CommandPalette />
    </Suspense>
  ) : null
}
