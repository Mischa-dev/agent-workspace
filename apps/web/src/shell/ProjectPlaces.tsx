import { lazy, Suspense } from 'react'
import { useLocation } from 'react-router-dom'

import { legacyPathOf, spaceHref } from '../app/href'
import { useProjectConversationSidebar } from '../conversations/hooks'
import { usePrefetchTimeline } from '../conversations/prefetchTimeline'
import type { SidebarThread } from '../conversations/types'
import { useProjectExperience } from '../experience/layout'
import { rowLabel } from '../modules/registry'
import type { Project } from '../projects/types'
import { projectRows } from './projectRows'
import { projectSection } from './projectSections'
import { SidebarLink, type SidebarAttention } from './SidebarParts'

const PinnedViews = lazy(() => import('./PinnedViews'))
const BuiltModuleRows = lazy(() => import('./BuiltModuleRows'))
const ModulePanelRows = lazy(() => import('./ModulePanelRows'))
const ProjectsInside = lazy(() => import('./ProjectsInside'))

const attentionMarks: Partial<Record<SidebarThread['attention'], SidebarAttention>> = {
  response_required: 'needs-you',
  active: 'working',
  failed: 'failed',
  completed: 'done',
}

/**
 * What an unfolded project shows: its tasks and docs, the views you pinned,
 * its channels with their live threads, and the projects inside it. The
 * parts used less often are in the project's own menu, and show here only
 * while you are in one.
 */
export function ProjectPlaces({
  onNavigate,
  project,
  selectedChannelId = '',
  thread,
}: {
  onNavigate: () => void
  project: Project
  selectedChannelId?: string
  thread?: { id: string; name: string } | null
}) {
  const location = useLocation()
  const experience = useProjectExperience(project.id)
  const chat = experience.shows('area.chat')
  const threads = experience.shows('talk.threads')
  const prefetch = usePrefetchTimeline()
  const expandSelected = new URLSearchParams(location.search).get('threads') === 'all'
  // Not asked for where Channels is off, which answers "turned off" there
  // (AWD-97); the project says so before the layout loads.
  const sidebar = useProjectConversationSidebar(project.modulesOff?.includes('channels') ? '' : project.id, selectedChannelId, {
    expandedChannelId: expandSelected && selectedChannelId ? selectedChannelId : undefined,
  })
  const base = spaceHref(project.id)
  // Your own space has no menu of its own, so all it holds is listed.
  const personal = project.kind === 'personal'
  const section = projectSection(location.pathname, base)
  const { leading, rest } = projectRows(experience)
  const at = legacyPathOf(location.pathname)
  const inRow = (path: string) => at.startsWith(legacyPathOf(spaceHref(project.id, path)))
  const inside = `${at}/`.startsWith(`${legacyPathOf(base)}/`)
  const listedThread = sidebar.data?.channels.some((channel) => channel.threads.some((candidate) => candidate.id === thread?.id))
  return (
    <ul className="aw-section__list aw-tree__places">
      {personal ? <SidebarLink end icon="folder" label="Everything" onNavigate={onNavigate} to={spaceHref(project.id, '/docs')} /> : null}
      {[...leading, ...rest.filter((row) => personal || inRow(row.path))].map((row) => (
        <SidebarLink
          active={row.section ? section === row.section : undefined}
          icon={row.icon}
          key={`${row.module}:${row.id}`}
          label={rowLabel(row, experience)}
          onNavigate={onNavigate}
          to={spaceHref(project.id, row.path)}
        />
      ))}
      <Suspense fallback={null}>
        <BuiltModuleRows onNavigate={onNavigate} project={project} />
        {experience.shows('workspace.app_panels') ? <ModulePanelRows onNavigate={onNavigate} project={project} /> : null}
        {experience.shows('area.tasks') ? <PinnedViews inside={inside} onNavigate={onNavigate} projectId={project.id} /> : null}
      </Suspense>
      {chat
        ? (sidebar.data?.channels ?? []).flatMap((channel) => [
            <SidebarLink
              badge={!channel.muted && channel.mentions > 0 ? channel.mentions : undefined}
              icon={channel.private ? 'lock' : 'hash'}
              key={channel.id}
              label={channel.name}
              onIntent={() => prefetch(project.id, channel.id)}
              onNavigate={onNavigate}
              to={`${base}/chat/${encodeURIComponent(channel.id)}`}
              unread={channel.unread && !channel.muted}
            />,
            ...(threads ? channel.threads : []).map((channelThread) => (
              <SidebarLink
                attention={attentionMarks[channelThread.attention]}
                attentionLabel={channelThread.attentionLabel}
                dataAttention={channelThread.attention}
                key={channelThread.id}
                label={channelThread.name}
                nested
                onNavigate={onNavigate}
                to={`${base}/threads/${encodeURIComponent(channelThread.id)}`}
                unread={channelThread.attention === 'unread'}
              />
            )),
            ...(threads && channel.hasMoreThreads && channel.threads.length
              ? [
                  <SidebarLink
                    key={`${channel.id}-more`}
                    label="All threads"
                    nested
                    onNavigate={onNavigate}
                    to={`${base}/chat/${encodeURIComponent(channel.id)}?threads=all`}
                  />,
                ]
              : []),
          ])
        : null}
      {chat && thread && sidebar.data && !listedThread ? (
        <SidebarLink key={thread.id} label={thread.name} nested onNavigate={onNavigate} to={`${base}/threads/${encodeURIComponent(thread.id)}`} />
      ) : null}
      {chat && sidebar.isError ? <li className="aw-sidebar__note">Channels couldn’t load. They’ll retry on their own.</li> : null}
      {experience.shows('area.subprojects') ? (
        <Suspense fallback={null}>
          <ProjectsInside onNavigate={onNavigate} project={project} />
        </Suspense>
      ) : null}
    </ul>
  )
}
