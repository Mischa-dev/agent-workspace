import { Link, useLocation, useNavigate } from 'react-router-dom'

import { here, legacyPathOf } from '../app/href'
import { useWorkspace } from '../app/workspace'
import type { SessionUser } from '../auth/session'
import { useDirectOverview } from '../direct/api'
import { useHomeExperience } from '../experience/layout'
import { useProjects } from '../projects/hooks'
import { Badge, Icon, IconButton } from '../ui'
import { openCommandMenu, useCommandState } from './commandStore'
import { useNeedsYouBadge } from './homeSpace'
import { placeOf, placesFor } from './places'
import { SidebarAccount } from './SidebarAccount'
import { WorkspaceMenu } from './WorkspaceMenu'
import './desk.css'

const stay = () => undefined

/** The bar across the top of the one-screen layout: the workspace, the five places, search and you. */
export default function DeskBar({ user }: { user: SessionUser }) {
  const at = legacyPathOf(useLocation().pathname)
  const navigate = useNavigate()
  const experience = useHomeExperience()
  const projects = useProjects()
  const direct = useDirectOverview()
  const needsYou = useNeedsYouBadge() ?? 0
  const unread = direct.data?.conversations.filter((conversation) => conversation.unread && !conversation.muted).length ?? 0
  const current = placeOf(at)
  const searchOpen = useCommandState().open === 'commands'
  return (
    <header className="aw-deskbar" data-part="desk-bar" data-region="sidebar">
      <div className="aw-deskbar__workspace">
        <WorkspaceMenu onNavigate={stay} projects={projects.data?.projects ?? []} workspace={useWorkspace()} />
      </div>
      <nav aria-label="Places" className="aw-deskbar__places">
        {placesFor(experience).map((place) => {
          const count = place.id === 'home' ? needsYou : place.id === 'chats' ? unread : 0
          return (
            <Link aria-current={current === place.id ? 'page' : undefined} key={place.id} to={here(place.path)}>
              {place.id === 'tasks' ? experience.label('task', 'many') : place.label}
              {count ? <Badge count={count} label={place.id === 'home' ? `${count} ${count === 1 ? 'needs' : 'need'} you` : `${count} unread`} /> : null}
            </Link>
          )
        })}
      </nav>
      <button aria-expanded={searchOpen} aria-haspopup="dialog" className="aw-deskbar__search" onClick={() => openCommandMenu()} type="button">
        <Icon name="search" size={16} />
        <span>Search or jump to</span>
        <kbd>⌘K</kbd>
      </button>
      {experience.moduleOn('messages') ? (
        <IconButton icon="compose" label="New message" onClick={() => navigate(here('/messages/new'))} side="bottom" />
      ) : null}
      <SidebarAccount onNavigate={stay} slim={false} user={user} />
    </header>
  )
}
