import { Suspense, lazy, useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from 'react'
import { Link, useLocation } from 'react-router-dom'

import { useWorkspace } from '../app/workspace'
import { legacyPathOf, workspaceSettingsPageHref } from '../app/href'
import type { RouteHandle } from '../app/routes'
import type { SessionUser } from '../auth/session'
import type { Project } from '../projects/types'
import { useOptionalRealtime } from '../realtime/realtimeContext'
import { useTheme } from '../theme/themeContext'
import { syncThemeColor } from '../theme/themeColor'
import { Banner, Icon } from '../ui'
import { canTabTo, inOwnControl, overlayOpen, tabStops } from '../ui/focusRule'
import { loadShellLazy } from './loadShellLazy'
import { MenuButton } from './MenuButton'
import { MOBILE_QUERY, ShellHeaderContext, isMobileWidth, useMobileWidth, usePanelOverlay } from './mobileNavigation'
import { PLACE_LABELS, placeOf } from './places'
import { PlaceTabs } from './PlaceTabs'
import { useSlimSidebar } from './slimSidebar'
import { useKeyboardViewport } from './useKeyboardViewport'
import { useSwipe } from './useSwipe'

// Asked for as soon as the app starts, beside the session, so the sidebar is
// here by the time there is someone to draw it for.
const sidebarModule = import('./Sidebar')
const Sidebar = lazy(() => sidebarModule.then((module) => ({ default: module.Sidebar })))
const PullToRefresh = lazy(() => loadShellLazy().then((module) => ({ default: module.PullToRefresh })))
const BackCloses = lazy(() => loadShellLazy().then((module) => ({ default: module.BackCloses })))
const PhoneTabs = lazy(() => loadShellLazy().then((module) => ({ default: module.PhoneTabs })))
// Everything on one screen: a bar across the top and tiles beside the page.
const DeskBar = lazy(() => import('./DeskBar'))
const DeskTiles = lazy(() => import('./DeskTiles'))
const LookExtras = lazy(() => import('./LookExtras'))
const ResizeEdge = lazy(() => loadShellLazy().then((module) => ({ default: module.ResizeEdge })))

/** A home-screen app on a touch screen, where there's no reload button. */
function isInstalledTouchApp() {
  if (typeof window.matchMedia !== 'function') return false
  const standalone = window.matchMedia('(display-mode: standalone)').matches || (navigator as Navigator & { standalone?: boolean }).standalone === true
  return standalone && window.matchMedia('(pointer: coarse)').matches
}

function setInert(element: HTMLElement | null, inert: boolean) {
  if (inert) {
    element?.setAttribute('inert', '')
  } else {
    element?.removeAttribute('inert')
  }
}

/** What a page tells the shell about itself: everything but its content and the person. */
export type ShellPresence = Omit<ShellFrameProps, 'canvas' | 'children' | 'user' | 'space'>

export type ShellFrameProps = {
  children: ReactNode
  /** The details panel (thread details, group members). */
  context?: ReactNode
  /**
   * Changes when the person asks to see something in the panel, such as a
   * thread. On narrow screens the panel is a drawer, so it opens then.
   */
  contextKey?: string
  /** A real parent route, or a pasted address whose temporary entry may have changed tabs. */
  contextHistory?: 'route' | 'temporary' | 'replaced'
  mainClassName?: string
  /**
   * A screen opened from a list (one DM, one thread). On a phone it has a back
   * arrow in its header and no tab bar; every other screen keeps the tab bar.
   */
  nested?: boolean
  /**
   * Called when the person closes the details drawer on a narrow screen, so the
   * page can forget the panel and its own toggle opens it again in one tap.
   */
  onContextDismiss?: () => void
  project?: Project | null
  selectedChannelId?: string
  /** The space the route belongs to (its handle). */
  space?: RouteHandle['space']
  /** The page is a canvas (a whiteboard), so the sidebar starts out slim beside it. */
  canvas?: boolean
  thread?: { id: string; name: string } | null
  user: SessionUser
}

/**
 * The phone navigation drawer. The frame outlives each page (W1.11), so it
 * holds the drawer itself: any navigation closes it, except right after a
 * project was unfolded in it, so the next tap can pick a channel.
 */
function useNavigationDrawer() {
  const location = useLocation()
  const [state, setState] = useState({ open: false, keep: false, key: location.key })
  if (state.key !== location.key) setState({ open: state.open && state.keep, keep: false, key: location.key })
  const setOpen = useCallback((open: boolean) => setState((current) => ({ ...current, open, keep: open && current.keep })), [])
  const keepOpenOnNextNavigation = useCallback(() => setState((current) => ({ ...current, keep: true })), [])
  return { open: state.open, setOpen, keepOpenOnNextNavigation }
}

/**
 * The app frame: the one sidebar, the conversation or page, and an optional
 * details panel. On narrow screens the sidebar becomes a drawer, and the
 * details panel one on the right.
 */
export function ShellFrame({
  canvas = false,
  children,
  context,
  contextHistory,
  contextKey,
  mainClassName,
  nested = false,
  onContextDismiss,
  project = null,
  selectedChannelId,
  thread = null,
  user,
  space,
}: ShellFrameProps) {
  useKeyboardViewport()
  const location = useLocation()
  const workspace = useWorkspace()
  const navigation = useNavigationDrawer()
  const navOpen = navigation.open
  const setNavOpen = navigation.setOpen
  const panelOverlay = usePanelOverlay()
  const [contextOpenState, setContextOpen] = useState(false)
  // A panel closed from inside (a thread's close button) closes its drawer too.
  const contextOpen = panelOverlay && contextOpenState && Boolean(context)
  // After a tab switch on a pasted link, dropping the temporary entry
  // would restore the old tab. Keep it while docking until the panel closes.
  const keepEntry = contextHistory === 'replaced' && Boolean(context)
  const shellRef = useRef<HTMLDivElement>(null)
  const mainRef = useRef<HTMLElement>(null)
  const navTriggerRef = useRef<HTMLElement | null>(null)
  const contextCloseButtonRef = useRef<HTMLButtonElement>(null)
  const closeButtonRef = useRef<HTMLButtonElement>(null)
  const contextTriggerRef = useRef<HTMLElement | null>(null)
  const anyDrawerOpen = navOpen || contextOpen
  // Conversations bring their own header, which carries the menu button on phones.
  const conversationLayout = mainClassName === 'aw-main--conversation'
  const [installedTouchApp] = useState(isInstalledTouchApp)

  // The persistent shell (W1.11) outlives each page: a new page starts with
  // its details drawer closed, as a freshly drawn frame did.
  const [framedPath, setFramedPath] = useState(location.pathname)
  if (framedPath !== location.pathname) {
    setFramedPath(location.pathname)
    if (contextOpenState) setContextOpen(false)
  }

  // When the page asks to show something new in the panel (a thread), open
  // the drawer on narrow screens. Adjusting state while rendering, not in an
  // effect, avoids a second render pass.
  const [shownContextKey, setShownContextKey] = useState<string | undefined>(undefined)
  const drawerKey = panelOverlay ? contextKey : undefined
  if (drawerKey !== shownContextKey) {
    setShownContextKey(drawerKey)
    if (drawerKey) {
      if (navOpen) setNavOpen(false)
      setContextOpen(true)
    } else setContextOpen(false)
  }
  const realtime = useOptionalRealtime()
  const sidebar = useSlimSidebar(canvas)
  const place = placeOf(legacyPathOf(location.pathname))

  const closeDrawers = useCallback(() => {
    setNavOpen(false)
    setContextOpen(false)
  }, [setNavOpen])

  const dismiss = useCallback(() => {
    const trigger = navOpen ? navTriggerRef.current : null
    if ((contextOpen || keepEntry) && onContextDismiss) {
      onContextDismiss()
      // Keep listening for Back until a routed panel leaves the address.
      if (contextHistory) return
    }
    closeDrawers()
    if (trigger) window.requestAnimationFrame(() => trigger.focus({ preventScroll: true }))
  }, [closeDrawers, contextHistory, contextOpen, keepEntry, navOpen, onContextDismiss])

  const openNavigation = useCallback(
    (trigger: HTMLElement | null) => {
      navTriggerRef.current = trigger
      setContextOpen(false)
      setNavOpen(true)
    },
    [setNavOpen],
  )

  const phone = useMobileWidth()
  const { look } = useTheme()
  const desk = look.shell === 'desk' && !phone
  const vivid = look.color === 'vivid'

  const shellHeader = useMemo(() => ({ openNavigation, navigationOpen: navOpen }), [navOpen, openNavigation])

  // Keep the opener across resizes between a drawer and a docked thread.
  // The main column is already inert at mount, so remember its last focus before that.
  const rememberOpener = Boolean(context && (contextOpen || contextHistory))
  useEffect(() => {
    if (!rememberOpener) return undefined
    const trigger = contextTriggerRef.current
    return () => {
      window.requestAnimationFrame(() => {
        if (trigger?.isConnected && document.activeElement === document.body && canTabTo(trigger)) {
          trigger.focus({ preventScroll: true })
        }
      })
    }
  }, [rememberOpener])

  // Navigation is a column again before there is room to dock details.
  useEffect(() => {
    if (!navOpen || typeof window.matchMedia !== 'function') return undefined
    const query = window.matchMedia(MOBILE_QUERY)
    const onChange = () => {
      if (!query.matches) setNavOpen(false)
    }
    query.addEventListener?.('change', onChange)
    return () => query.removeEventListener?.('change', onChange)
  }, [navOpen, setNavOpen])

  useEffect(() => {
    const root = document.documentElement
    root.dataset.chrome = conversationLayout ? 'conversation' : 'page'
    syncThemeColor()
  }, [conversationLayout])

  useEffect(() => {
    if (!anyDrawerOpen) return
    const drawers = Array.from(
      shellRef.current?.querySelectorAll<HTMLElement>(navOpen ? '#project-sidebar' : '#context-region') ?? [],
    )

    const handleDrawerKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.isComposing || overlayOpen()) return
      if (event.target instanceof Element && event.target.closest('.aw-k-sheet, [role="menu"]')) return
      if (event.key === 'Escape') {
        if (inOwnControl(event.target)) return
        event.preventDefault()
        dismiss()
        return
      }

      if (event.key !== 'Tab') return
      const drawerControls = drawers.flatMap(tabStops)
      const close = closeButtonRef.current
      const focusable = navOpen && close && canTabTo(close) ? [...drawerControls, close] : drawerControls
      if (!focusable.length) return

      const currentIndex = focusable.indexOf(document.activeElement as HTMLElement)
      const nextIndex = event.shiftKey
        ? currentIndex <= 0
          ? focusable.length - 1
          : currentIndex - 1
        : currentIndex < 0 || currentIndex === focusable.length - 1
          ? 0
          : currentIndex + 1

      event.preventDefault()
      focusable[nextIndex]?.focus()
    }
    document.addEventListener('keydown', handleDrawerKeyDown)
    return () => document.removeEventListener('keydown', handleDrawerKeyDown)
  }, [anyDrawerOpen, dismiss, navOpen])

  useEffect(() => {
    const sidebar = shellRef.current?.querySelector<HTMLElement>('#project-sidebar') ?? null
    const contextRegion = shellRef.current?.querySelector<HTMLElement>('#context-region') ?? null
    const contextDrawer = contextRegion?.querySelector<HTMLElement>('.context-drawer') ?? null

    setInert(sidebar, anyDrawerOpen && !navOpen)
    setInert(contextRegion, anyDrawerOpen && !contextOpen)
    setInert(contextDrawer, anyDrawerOpen && !contextOpen)

    return () => {
      setInert(sidebar, false)
      setInert(contextRegion, false)
      setInert(contextDrawer, false)
    }
  }, [anyDrawerOpen, contextOpen, navOpen])

  useEffect(() => {
    if (!navOpen && !contextOpen) return
    const focusTimer = window.setTimeout(() => {
      if (overlayOpen()) return
      if (navOpen) {
        // Start where you are: the current channel or conversation, else the first destination.
        const target =
          document.querySelector<HTMLElement>('#project-sidebar [aria-current="page"]') ??
          document.querySelector<HTMLElement>('#project-sidebar a')
        target?.focus()
      } else if (contextOpen) {
        const region = shellRef.current?.querySelector<HTMLElement>('#context-region')
        if (!region || region.contains(document.activeElement)) return
        // The panel's own Back or Close replaces the shell button. Its first
        // other action can change a thread's outcome or edit a task.
        const close = region.querySelector<HTMLElement>('.aw-panelclose') ?? contextCloseButtonRef.current
        const target = close && canTabTo(close) ? close : tabStops(region)[0] ?? region
        target.focus({ preventScroll: true })
      }
    }, 50)
    return () => window.clearTimeout(focusTimer)
  }, [contextOpen, navOpen])

  useSwipe(shellRef, {
    onSwipeLeft: () => {
      if (overlayOpen()) return
      if (navOpen) dismiss()
    },
    onSwipeRight: (target) => {
      if (overlayOpen()) return
      if (contextOpen) dismiss()
      else if (!navOpen && isMobileWidth() && target.closest('#main-workspace')) openNavigation(null)
    },
  })

  return (
    <ShellHeaderContext.Provider value={shellHeader}>
      <div
        className="aw-shell"
        data-drawer={navOpen ? 'nav' : contextOpen ? 'context' : undefined}
        data-desk={desk || undefined}
        data-has-context={Boolean(context)}
        data-sidebar={sidebar.slim && !desk ? 'slim' : 'open'}
        ref={shellRef}
      >
        {vivid || look.chat === 'bubbles' || look.motion === 'lively' ? (
          <Suspense fallback={null}>
            <LookExtras path={legacyPathOf(location.pathname)} shell={shellRef} vivid={vivid} />
          </Suspense>
        ) : null}
        <a className="aw-skip-link" href="#main-workspace" inert={anyDrawerOpen}>
          Skip to main workspace
        </a>
        {desk ? (
          <Suspense fallback={<div className="aw-deskbar" />}>
            <DeskBar user={user} />
          </Suspense>
        ) : null}
        <Suspense fallback={<nav aria-busy="true" aria-label="Sidebar" className="aw-sidebar" />}>
          <Sidebar
            desk={desk}
            mobileOpen={navOpen}
            onKeepOpen={navigation.keepOpenOnNextNavigation}
            onNavigate={closeDrawers}
            onToggleSlim={sidebar.toggle}
            project={project}
            selectedChannelId={selectedChannelId}
            slim={sidebar.slim && !phone && !desk}
            thread={thread}
            user={user}
          />
        </Suspense>
        {(desk || !sidebar.slim) && !contextOpen ? (
          <Suspense fallback={null}>
            <ResizeEdge edge="sidebar" />
          </Suspense>
        ) : null}
        <main
          className={`aw-main ${mainClassName ?? 'aw-main--page'}`}
          data-region="content"
          id="main-workspace"
          inert={anyDrawerOpen}
          onFocusCapture={(event) => {
            if (event.currentTarget.contains(event.target)) contextTriggerRef.current = event.target
          }}
          ref={mainRef}
          tabIndex={-1}
        >
          {installedTouchApp ? (
            <Suspense fallback={null}>
              {/* Conversations scroll up for older messages, so pulling there means that. */}
              <PullToRefresh enabled={!conversationLayout && !anyDrawerOpen} target={mainRef} />
            </Suspense>
          ) : null}
          {conversationLayout || canvas ? null : (
            <div className="aw-mobilebar">
              {/* The bar names where you are (the space); the page's own header names the page. */}
              <MenuButton project={project?.kind === 'personal' ? null : project} label={project ? project.name : space === 'settings' ? 'Settings' : ((place && PLACE_LABELS[place]) ?? workspace?.name ?? 'Agent Workspace')} />
            </div>
          )}
          {realtime?.connection === 'retrying' && (
            <Banner className="aw-shell__banner" tone="offline">
              Live updates paused. Reconnecting…
            </Banner>
          )}
          {/* Settings › General says the same with the date, so the shell stays quiet there (AWD-198). */}
          {space !== 'settings' && workspace?.lifecycle === 'suspended' ? (
            <Banner className="aw-shell__banner" title="This workspace is suspended." tone="warning">
              You can read everything, but nothing can be changed until the server’s operators resume it.{' '}
              <Link to={workspaceSettingsPageHref('general', workspace.slug)}>Details</Link>
            </Banner>
          ) : null}
          {space !== 'settings' && workspace?.lifecycle === 'deleting' ? (
            <Banner className="aw-shell__banner" title="This workspace is being deleted." tone="danger">
              Nothing in it can be changed. An owner can keep it from{' '}
              <Link to={workspaceSettingsPageHref('general', workspace.slug)}>Settings</Link>.
            </Banner>
          ) : null}
          {conversationLayout ? null : <PlaceTabs />}
          {children}
        </main>
        {desk && !context && !canvas && space !== 'settings' && place !== 'home' ? (
          <Suspense fallback={null}>
            <DeskTiles viewerId={user.actorId} />
          </Suspense>
        ) : null}
        {phone && !nested ? (
          <Suspense fallback={null}>
            <PhoneTabs inProject={Boolean(project)} />
          </Suspense>
        ) : null}
        {/* Back closes an open drawer or details sheet first. */}
        {panelOverlay || keepEntry ? (
          <Suspense fallback={null}>
            <BackCloses alsoOnDesktop close={dismiss} open={navOpen || keepEntry || (contextOpen && contextHistory !== 'route')} />
          </Suspense>
        ) : null}
        {context && !panelOverlay ? (
          <Suspense fallback={null}>
            <ResizeEdge edge="panel" />
          </Suspense>
        ) : null}
        {context && (
          <div
            aria-label={contextOpen ? 'Details' : undefined}
            aria-modal={contextOpen || undefined}
            className="aw-panel"
            data-mobile-open={contextOpen}
            data-region="content"
            id="context-region"
            role={contextOpen ? 'dialog' : undefined}
            tabIndex={-1}
          >
            {contextOpen && (
              <button
                aria-label="Close details"
                className="aw-iconbtn aw-panel__close"
                onClick={dismiss}
                ref={contextCloseButtonRef}
                type="button"
              >
                <Icon name="x" size={18} />
              </button>
            )}
            {context}
          </div>
        )}
        {anyDrawerOpen && (
          <button
            aria-label={contextOpen ? 'Dismiss details' : 'Close navigation'}
            className="aw-drawer-backdrop"
            onClick={dismiss}
            ref={closeButtonRef}
            tabIndex={contextOpen ? -1 : undefined}
            type="button"
          />
        )}
      </div>
    </ShellHeaderContext.Provider>
  )
}
