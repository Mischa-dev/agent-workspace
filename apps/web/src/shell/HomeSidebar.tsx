import { lazy, Suspense } from 'react'

import { useWorkspace, useWorkspaceHref } from '../app/workspace'
import { useHomeExperience } from '../experience/layout'
import { rowLabel, sidebarRows } from '../modules/registry'
import { useInboxUnread } from './homeSpace'
import { SidebarFrame, SidebarLink } from './SidebarParts'

const SidebarSections = lazy(() => import('../conversations/SidebarSections'))

/** The Home space's sidebar: your inbox, work and saved things across every project. Its rows are the modules' registrations (M1.4) and follow the workspace's layout. */
export function HomeSidebar({ mobileOpen, onNavigate }: { mobileOpen: boolean; onNavigate: () => void }) {
  const inboxUnread = useInboxUnread() ?? 0
  const experience = useHomeExperience()
  const href = useWorkspaceHref()
  const workspace = useWorkspace()
  const badges = { inbox: inboxUnread }
  return (
    <SidebarFrame id="project-sidebar" label="Home navigation" mobileOpen={mobileOpen} title={workspace?.name ?? 'Home'}>
      <ul className="aw-section__list aw-sidebar__top">
        <SidebarLink end icon="home" label="Home" onNavigate={onNavigate} to={href('/home')} />
        {sidebarRows('home', experience).map((row) => (
          <SidebarLink
            badge={row.badge ? badges[row.badge] : undefined}
            icon={row.icon}
            key={`${row.module}:${row.id}`}
            label={rowLabel(row, experience)}
            onNavigate={onNavigate}
            to={href(row.path)}
          />
        ))}
      </ul>
      {experience.shows('talk.sidebar_sections') ? (
        <Suspense fallback={null}>
          <SidebarSections onNavigate={onNavigate} />
        </Suspense>
      ) : null}
    </SidebarFrame>
  )
}
