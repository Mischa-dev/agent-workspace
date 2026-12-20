import { here, spaceHref } from '../app/href'
import { lazy, Suspense, useState } from 'react'
import { useLocation, useNavigate } from 'react-router-dom'

import { useProjectConversationSidebar } from '../conversations/hooks'
import { usePrefetchTimeline } from '../conversations/prefetchTimeline'
import type { SidebarThread } from '../conversations/types'
import { toastError } from '../app/toastError'
import { useProjectExperience } from '../experience/layout'
import type { PartId } from '../experience/parts'
import { rowLabel, sidebarRows } from '../modules/registry'
import { useProjects, useSetRailOrder, useUpdateProjectNavigation } from '../projects/hooks'
import { ProjectInitials } from '../projects/ProjectInitials'
import type { Project } from '../projects/types'
import { IconButton, showToast, type MenuEntry } from '../ui'
import { projectSection } from './projectSections'
import { projectsInside, railOrderAfterStep, railOrderKeepingOthers, railProjects } from './railProjects'
import { SidebarFrame, SidebarLink, SidebarSection, type SidebarAttention } from './SidebarParts'
import { projectSettingsHref } from '../settings/paths'

const PinnedViews = lazy(() => import('./PinnedViews'))
const SidebarAgents = lazy(() => import('../agents/SidebarAgents'))
const ChannelCreator = lazy(() => import('./ChannelCreator'))
const SidebarSections = lazy(() => import('../conversations/SidebarSections'))
const BuiltModuleRows = lazy(() => import('./BuiltModuleRows'))
const ModulePanelRows = lazy(() => import('./ModulePanelRows'))

const attentionMarks: Partial<Record<SidebarThread['attention'], SidebarAttention>> = {
  response_required: 'needs-you',
  active: 'working',
  failed: 'failed',
  completed: 'done',
}

export function ProjectSidebar({
  mobileOpen,
  onNavigate,
  project,
  selectedChannelId = '',
  thread,
}: {
  mobileOpen: boolean
  onNavigate: () => void
  project: Project
  selectedChannelId?: string
  thread?: { id: string; name: string } | null
}) {
  const location = useLocation()
  const navigate = useNavigate()
  const [creating, setCreating] = useState(false)
  const experience = useProjectExperience(project.id)
  const chat = experience.shows('area.chat')
  const threads = experience.shows('talk.threads')
  const updateNavigation = useUpdateProjectNavigation()
  const prefetch = usePrefetchTimeline()
  const expandSelected = new URLSearchParams(location.search).get('threads') === 'all'
  // Not asked for where Channels is off, which answers "turned off" there
  // (AWD-97); the project says so before the layout loads.
  const sidebar = useProjectConversationSidebar(project.modulesOff?.includes('channels') ? '' : project.id, selectedChannelId, {
    expandedChannelId: expandSelected && selectedChannelId ? selectedChannelId : undefined,
  })
  const base = spaceHref(project.id)
  const canCreate = chat && Boolean(sidebar.data?.capabilities.createChannel)
  const go = (to: string) => {
    onNavigate()
    navigate(to)
  }
  const pinned = project.navigation.pinned
  // Keyboard users move a pin up and down the rail from here; others drag it.
  const projects = useProjects()
  const setRailOrder = useSetRailOrder()
  const open = (projects.data?.projects ?? []).filter((candidate) => !candidate.archivedAt)
  // The rail shows this workspace's projects; other workspaces keep their own order.
  const rail = railProjects(open.filter((candidate) => candidate.organizationId === project.organizationId), project.id)
  const keepingOthers = (order: string[] | null) => (order ? railOrderKeepingOthers(order, open) : null)
  const railSteps = pinned
    ? ([
        ['Move up in the rail', 'arrow-up', keepingOthers(railOrderAfterStep(rail, project.id, -1))],
        ['Move down in the rail', 'arrow-down', keepingOthers(railOrderAfterStep(rail, project.id, 1))],
      ] as const)
    : []
  // Sub-projects: the ones inside this project, and the one it is inside.
  const inside = projectsInside(open, project.id)
  const parent = project.parentId ? open.find((candidate) => candidate.id === project.parentId) : undefined
  const newInside = here(`/projects/new?inside=${encodeURIComponent(project.id)}`)
  const togglePin = () => {
    updateNavigation
      .mutateAsync({ projectId: project.id, expectedVersion: project.navigation.version, navigation: project.navigation, pinned: !pinned })
      .then(() => showToast({ tone: 'success', title: pinned ? `${project.name} unpinned from the rail` : `${project.name} pinned to the rail` }))
      .catch((reason: unknown) => toastError('The pin didn’t change', reason))
  }
  // Someone's own space: nobody to invite, nothing to pin, and its first
  // page is its Docs (the project overview belongs to projects).
  const personal = project.kind === 'personal'
  const title = project.name
  const menu: MenuEntry[] = [
    ...(canCreate ? [{ label: 'New channel', icon: 'plus' as const, onSelect: () => setCreating(true) }] : []),
    ...(project.capabilities.manage && experience.shows('area.subprojects') ? [{ label: 'New project inside', icon: 'layers' as const, onSelect: () => go(newInside) }] : []),
    ...(project.capabilities.manage
      ? [{ label: 'Invite people', icon: 'user-plus' as const, onSelect: () => go(projectSettingsHref(project.id, 'members')) }]
      : []),
    ...(project.capabilities.navigationWrite
      ? [{ label: pinned ? 'Unpin from the rail' : 'Pin to the rail', icon: 'star' as const, onSelect: togglePin }]
      : []),
    ...(project.capabilities.navigationWrite
      ? railSteps.flatMap(([label, icon, order]) =>
          order ? [{ label, icon, onSelect: () => setRailOrder.mutate(order, { onError: (reason) => toastError('The rail’s order wasn’t saved', reason) }) }] : [],
        )
      : []),
    ...(chat ? [{ label: 'Archived conversations', icon: 'archive' as const, onSelect: () => go(`${base}/chat/archived`) }] : []),
    { label: 'Project settings', icon: 'settings', onSelect: () => go(projectSettingsHref(project.id)) },
  ]
  const section = projectSection(location.pathname, base)
  const listedThread = sidebar.data?.channels.some((channel) => channel.threads.some((candidate) => candidate.id === thread?.id))
  // Each row is a module's registration (M1.4) and a part of the layout; the layout's lead parts go first.
  const leading = (part: PartId | undefined) => (part && experience.lead.includes(part) ? 0 : 1)
  const topRows = sidebarRows('project', experience)
    .sort((left, right) => leading(left.part) - leading(right.part))
    .map((row) => (
      <SidebarLink
        active={row.section ? section === row.section : undefined}
        icon={row.icon}
        key={`${row.module}:${row.id}`}
        label={rowLabel(row, experience)}
        onNavigate={onNavigate}
        to={spaceHref(project.id, row.path)}
      />
    ))

  return (
    <SidebarFrame
      actions={
        <IconButton
          icon="search"
          label={`Search ${title}`}
          onClick={() => go(here(`/search?projectId=${encodeURIComponent(project.id)}`))}
          side="bottom"
        />
      }
      id="project-sidebar"
      label={`${title} navigation`}
      menu={personal ? undefined : menu}
      mobileOpen={mobileOpen}
      mark={project.icon ? <ProjectInitials project={project} size={22} /> : null}
      title={title}
    >
      <ul className="aw-section__list aw-sidebar__top">
        {parent && experience.shows('area.subprojects') ? <SidebarLink icon="arrow-left" label={`Back to ${parent.name}`} onNavigate={onNavigate} to={spaceHref(parent.id)} /> : null}
        {personal ? (
          <SidebarLink end icon="folder" label="Everything" onNavigate={onNavigate} to={spaceHref(project.id, '/docs')} />
        ) : (
          <SidebarLink end icon="home" label="Overview" onNavigate={onNavigate} to={base} />
        )}
        {topRows}
        <Suspense fallback={null}>
          <BuiltModuleRows onNavigate={onNavigate} project={project} />
          <ModulePanelRows onNavigate={onNavigate} project={project} />
        </Suspense>
      </ul>
      {inside.length && experience.shows('area.subprojects') ? (
        <SidebarSection
          addLabel={`New project inside ${project.name}`}
          label="Projects inside"
          onAdd={project.capabilities.manage ? () => go(newInside) : undefined}
        >
          {inside.map((child) => (
            <SidebarLink
              badge={child.attentionCount || undefined}
              mark={<ProjectInitials project={child} size={20} />}
              key={child.id}
              label={child.name}
              onNavigate={onNavigate}
              to={child.navigation.href || spaceHref(child.id)}
            />
          ))}
        </SidebarSection>
      ) : null}
      {experience.shows('talk.sidebar_sections') ? (
        <Suspense fallback={null}>
          <SidebarSections onNavigate={onNavigate} />
        </Suspense>
      ) : null}
      {experience.shows('area.tasks') ? (
        <Suspense fallback={null}>
          <PinnedViews onNavigate={onNavigate} projectId={project.id} />
        </Suspense>
      ) : null}
      {experience.shows('area.agents') ? (
        <Suspense fallback={null}>
          <SidebarAgents onNavigate={onNavigate} projectId={project.id} />
        </Suspense>
      ) : null}
      {chat ? (
        <SidebarSection
          addLabel={`New ${experience.word('channel')}`}
          label={experience.label('channel', 'many')}
          onAdd={canCreate ? () => setCreating(true) : undefined}
        >
          {(sidebar.data?.channels ?? []).flatMap((channel) => {
            const selected = channel.id === selectedChannelId
            const rows = [
              <SidebarLink
                badge={!channel.muted && channel.mentions > 0 ? channel.mentions : undefined}
                icon={channel.private ? 'lock' : 'hash'}
                keep={selected || channel.unread}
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
                  keep={channelThread.attention === 'response_required' || channelThread.id === thread?.id}
                  key={channelThread.id}
                  label={channelThread.name}
                  nested
                  onNavigate={onNavigate}
                  to={`${base}/threads/${encodeURIComponent(channelThread.id)}`}
                  unread={channelThread.attention === 'unread'}
                />
              )),
            ]
            if (threads && channel.hasMoreThreads) {
              rows.push(
                <SidebarLink
                  key={`${channel.id}-more`}
                  label="All threads"
                  nested
                  onNavigate={onNavigate}
                  to={`${base}/chat/${encodeURIComponent(channel.id)}?threads=all`}
                />,
              )
            }
            return rows
          })}
          {thread && sidebar.data && !listedThread ? (
            <SidebarLink
              keep
              key={thread.id}
              label={thread.name}
              nested
              onNavigate={onNavigate}
              to={`${base}/threads/${encodeURIComponent(thread.id)}`}
            />
          ) : null}
          {experience.shows('channel.browse') ? (
            <SidebarLink
              icon="search"
              key="browse-channels"
              label={`Browse ${experience.label('channel', 'many').toLowerCase()}`}
              onNavigate={onNavigate}
              to={`${base}/chat/channels`}
            />
          ) : null}
        </SidebarSection>
      ) : null}
      {chat && sidebar.isError ? <p className="aw-sidebar__note">Channels couldn’t load. They’ll retry on their own.</p> : null}
      {creating ? (
        <Suspense fallback={null}>
          <ChannelCreator onClose={() => setCreating(false)} onCreated={(to) => go(to)} open projectId={project.id} />
        </Suspense>
      ) : null}
    </SidebarFrame>
  )
}
