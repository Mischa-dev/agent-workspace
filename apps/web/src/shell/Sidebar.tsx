import { Suspense, lazy, useEffect, useRef } from 'react'
import { useLocation, useNavigate } from 'react-router-dom'

import { here, legacyPathOf } from '../app/href'
import { lazyPart } from '../app/lazyPart'
import { useWorkspace } from '../app/workspace'
import type { SessionUser } from '../auth/session'
import { useDirectOverview } from '../direct/api'
import { useHomeExperience } from '../experience/layout'
import { useProjects } from '../projects/hooks'
import type { Project } from '../projects/types'
import { IconButton } from '../ui'
import { openCommandMenu, useCommandState } from './commandStore'
import { useNeedsYouBadge } from './homeSpace'
import { loadShellLazy } from './loadShellLazy'
import { placeOf, placesFor } from './places'
import { ProjectTree } from './ProjectTree'
import { SidebarAccount } from './SidebarAccount'
import { SidebarLink } from './SidebarParts'
import './sidebar.css'
import { WorkspaceMenu } from './WorkspaceMenu'

const SidebarChats = lazyPart(() => loadShellLazy().then((module) => ({ default: module.SidebarChats })))
const SidebarSections = lazy(() => import('../conversations/SidebarSections'))
const SidebarAgentHomes = lazy(() => import('../agent-home/SidebarAgentHomes'))

/** How long the rows may still be arriving after a page opens. */
const SETTLES_IN = 3000

/** Keeps the row you are on in view while a long sidebar fills in, as after a link or a reload, until you scroll it. */
function useCurrentInView(pathname: string) {
  const list = useRef<HTMLDivElement>(null)
  useEffect(() => {
    const box = list.current
    if (!box) return undefined
    const show = () => {
      const rows = box.querySelectorAll('[aria-current="page"]')
      const row = rows[rows.length - 1]?.getBoundingClientRect()
      const view = box.getBoundingClientRect()
      if (row && (row.top < view.top || row.bottom > view.bottom)) box.scrollTop += row.top - view.top - (view.height - row.height) / 2
    }
    const rows = new MutationObserver(show)
    const stop = () => rows.disconnect()
    show()
    rows.observe(box, { childList: true, subtree: true })
    const timer = window.setTimeout(stop, SETTLES_IN)
    const theirs = ['wheel', 'touchstart', 'pointerdown', 'keydown']
    for (const event of theirs) box.addEventListener(event, stop, { passive: true })
    return () => {
      stop()
      window.clearTimeout(timer)
      for (const event of theirs) box.removeEventListener(event, stop)
    }
  }, [pathname])
  return list
}

/**
 * The one sidebar, the same on every page: the five places, your projects by
 * name, each opening to its channels, tasks and docs, and the people and
 * agents you were last talking to. On a phone it is the drawer behind the menu button.
 */
export function Sidebar({
  desk,
  mobileOpen,
  onKeepOpen,
  onNavigate,
  onToggleSlim,
  project,
  selectedChannelId,
  slim,
  thread,
  user,
}: {
  /** The bar across the top has the places and the account, so this holds only projects and chats. */
  desk: boolean
  mobileOpen: boolean
  /** The next navigation leaves the phone's drawer open. */
  onKeepOpen: () => void
  onNavigate: () => void
  onToggleSlim: () => void
  /** The project the page is in, which is open in the tree. */
  project: Project | null
  selectedChannelId?: string
  /** Only the places, as icons. */
  slim: boolean
  thread?: { id: string; name: string } | null
  user: SessionUser
}) {
  const location = useLocation()
  const navigate = useNavigate()
  const workspace = useWorkspace()
  const experience = useHomeExperience()
  const projects = useProjects()
  const direct = useDirectOverview()
  const needsYou = useNeedsYouBadge() ?? 0
  const searchOpen = useCommandState().open === 'commands'
  const at = legacyPathOf(location.pathname)
  // One chat has its own row below, which is the one that lights up.
  const current = /^\/messages\/(?!new\b|agents\b)[^/]/.test(at) ? null : placeOf(at)
  const unreadChats = direct.data?.conversations.some((conversation) => conversation.unread && !conversation.muted) ?? false
  const chatsOn = experience.moduleOn('messages')
  const list = useCurrentInView(location.pathname)
  return (
    <nav
      aria-label="Sidebar"
      className={slim ? 'aw-sidebar aw-rail' : 'aw-sidebar'}
      data-mobile-open={mobileOpen}
      data-region={slim ? 'rail' : 'sidebar'}
      id="project-sidebar"
    >
      {desk ? null : <header className="aw-sidebar__header">
        <WorkspaceMenu onNavigate={onNavigate} projects={projects.data?.projects ?? []} workspace={workspace} />
        <div className="aw-sidebar__actions">
          <IconButton
            aria-expanded={searchOpen}
            aria-haspopup="dialog"
            icon="search"
            label="Search and commands"
            onClick={(event) => {
              // Focus comes back here when the menu closes, also after a tap.
              event.currentTarget.focus()
              onNavigate()
              openCommandMenu()
            }}
            shortcut="⌘K"
            side="bottom"
          />
          {chatsOn ? (
            <IconButton
              icon="compose"
              label="New message"
              onClick={() => {
                onNavigate()
                navigate(here('/messages/new'))
              }}
              side="bottom"
            />
          ) : null}
        </div>
      </header>}
      <div className="aw-sidebar__scroll" ref={list}>
        {desk ? null : <ul className="aw-section__list aw-sidebar__top">
          {placesFor(experience).map((place) => (
            <SidebarLink
              active={!project && current === place.id}
              badge={place.id === 'home' ? needsYou || undefined : undefined}
              badgeLabel={`${needsYou} ${needsYou === 1 ? 'needs' : 'need'} you`}
              icon={place.icon}
              key={place.id}
              label={place.id === 'tasks' ? experience.label('task', 'many') : place.label}
              onNavigate={onNavigate}
              to={here(place.path)}
              unread={place.id === 'chats' && unreadChats}
            />
          ))}
        </ul>}
        {slim ? null : (
          <>
            {experience.shows('talk.sidebar_sections') ? (
              <Suspense fallback={null}>
                <SidebarSections onNavigate={onNavigate} />
              </Suspense>
            ) : null}
            <ProjectTree
              current={project}
              onKeepOpen={onKeepOpen}
              onNavigate={onNavigate}
              selectedChannelId={selectedChannelId}
              thread={thread}
              user={user}
            />
            {chatsOn && experience.moduleOn('agent_home') && experience.shows('talk.agent_homes') ? (
              <Suspense fallback={null}>
                <SidebarAgentHomes onNavigate={onNavigate} />
              </Suspense>
            ) : null}
            {chatsOn ? (
              <SidebarChats onNavigate={onNavigate} viewerId={user.actorId} />
            ) : null}
          </>
        )}
      </div>
      {desk ? null : <SidebarAccount onNavigate={onNavigate} onToggleSlim={onToggleSlim} slim={slim} user={user} />}
    </nav>
  )
}
