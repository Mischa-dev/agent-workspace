import { here } from '../app/href'
import { lazy, Suspense } from 'react'
import { useLocation, useNavigate } from 'react-router-dom'

import { useAuthenticatedSession } from '../auth/session'
import { useHomeExperience } from '../experience/layout'
import { SidebarFrame, SidebarLink, SidebarSection } from '../shell/SidebarParts'
import { Banner, IconButton, ListSkeleton, actorKind } from '../ui'
import { agentHomeAt } from '../agent-home/paths'
import { conversationTitle, useDirectOverview } from './api'

const SidebarSections = lazy(() => import('../conversations/SidebarSections'))
const PinnedAgentsSection = lazy(() => import('../agent-home/PinnedAgentsSection'))
const AgentHomeSidebar = lazy(() => import('../agent-home/AgentHomeSidebar').then((module) => ({ default: module.AgentHomeSidebar })))

/** Messages' sidebar: an agent's own nav inside its home, the list of conversations everywhere else. */
export function DirectSidebar({ mobileOpen, onNavigate }: { mobileOpen: boolean; onNavigate: () => void }) {
  const experience = useHomeExperience()
  const home = agentHomeAt(useLocation().pathname)
  if (home && experience.moduleOn('agent_home') && experience.shows('talk.agent_homes')) {
    return (
      <Suspense fallback={null}>
        <AgentHomeSidebar agentId={home.agentId} entry={home.entry} mobileOpen={mobileOpen} onNavigate={onNavigate} />
      </Suspense>
    )
  }
  return <ConversationsSidebar mobileOpen={mobileOpen} onNavigate={onNavigate} />
}

function ConversationsSidebar({ mobileOpen, onNavigate }: { mobileOpen: boolean; onNavigate: () => void }) {
  const session = useAuthenticatedSession()
  const overview = useDirectOverview()
  const navigate = useNavigate()
  const conversations = overview.data?.conversations ?? []
  const viewerId = session.user.actorId
  const experience = useHomeExperience()
  const sectionsShown = experience.shows('talk.sidebar_sections')
  const agentHomesShown = experience.moduleOn('agent_home') && experience.shows('talk.agent_homes')
  return (
    <SidebarFrame
      actions={
        <IconButton
          icon="compose"
          label="New message"
          onClick={() => {
            onNavigate()
            navigate(here('/messages'))
          }}
          side="bottom"
        />
      }
      id="project-sidebar"
      label="Messages navigation"
      mobileOpen={mobileOpen}
      title="Messages"
    >
      {agentHomesShown ? (
        <Suspense fallback={null}>
          <PinnedAgentsSection onNavigate={onNavigate} />
        </Suspense>
      ) : null}
      {sectionsShown ? (
        <Suspense fallback={null}>
          <SidebarSections onNavigate={onNavigate} />
        </Suspense>
      ) : null}
      <SidebarSection label="Direct messages">
        {conversations.map((conversation) => {
          const other = conversation.members.find((member) => member.id !== viewerId)
          return (
            <SidebarLink
              avatar={
                conversation.kind === 'dm' && other
                  ? { name: other.displayName, kind: actorKind(other.kind), seed: other.id }
                  : undefined
              }
              badge={!conversation.muted && conversation.unreadMessages > 0 ? conversation.unreadMessages : undefined}
              icon={conversation.kind === 'group' ? 'users' : 'message'}
              keep={conversation.unread}
              key={conversation.id}
              label={conversationTitle(conversation, viewerId)}
              onNavigate={onNavigate}
              to={here(`/messages/${encodeURIComponent(conversation.id)}`)}
              unread={conversation.unread && !conversation.muted}
            />
          )
        })}
      </SidebarSection>
      {overview.isPending ? (
        <div className="aw-sidebar__skeleton">
          <ListSkeleton avatars label="Loading conversations" rows={4} />
        </div>
      ) : null}
      {overview.isError ? (
        <Banner className="aw-sidebar__note" onRetry={() => void overview.refetch()} tone="danger">
          Your conversations didn’t load.
        </Banner>
      ) : null}
      {overview.data && conversations.length === 0 ? (
        <p className="aw-sidebar__note">No conversations yet. Start one with New message.</p>
      ) : null}
      {(overview.data?.capabilities.manageAgents || experience.shows('workspace.agent_directory')) && experience.moduleOn('agents') ? (
        <ul className="aw-section__list aw-sidebar__bottom">
          <SidebarLink icon="bot" label="Agents" onNavigate={onNavigate} to={here('/messages/agents')} />
        </ul>
      ) : null}
    </SidebarFrame>
  )
}
