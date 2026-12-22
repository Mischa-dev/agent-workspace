import { Suspense, lazy, useState } from 'react'
import { useNavigate } from 'react-router-dom'

import { here, spaceHref } from '../app/href'
import { toastError } from '../app/toastError'
import { useProjectConversationSidebar } from '../conversations/hooks'
import { useProjectExperience } from '../experience/layout'
import { rowLabel } from '../modules/registry'
import { useListedProjects, useSetRailOrder, useUpdateProjectNavigation } from '../projects/hooks'
import type { Project } from '../projects/types'
import { projectSettingsHref } from '../settings/paths'
import { IconButton, Menu, showToast, type MenuEntry } from '../ui'
import { projectRows } from './projectRows'
import { railOrderAfterStep, railOrderKeepingOthers, railProjects } from './railProjects'

const ChannelCreator = lazy(() => import('./ChannelCreator'))

/** Everything a project's row can do, and its places that don't have a row of their own. */
export default function ProjectMenu({ onNavigate, open: unfolded, project }: { onNavigate: () => void; open: boolean; project: Project }) {
  const navigate = useNavigate()
  // A folded project's layout is asked for as someone reaches for its menu, not one per row as the page opens.
  const [near, setNear] = useState(false)
  const experience = useProjectExperience(unfolded || near ? project.id : null)
  const updateNavigation = useUpdateProjectNavigation()
  const setOrder = useSetRailOrder()
  const projects = useListedProjects()
  const [creating, setCreating] = useState(false)
  const go = (to: string) => () => {
    onNavigate()
    navigate(to)
  }
  const chat = experience.shows('area.chat')
  // An unfolded project has already asked what its channels are and who may add one.
  const sidebar = useProjectConversationSidebar(unfolded && !project.modulesOff?.includes('channels') ? project.id : '')
  const { manage, navigationWrite } = project.capabilities
  const pinned = project.navigation.pinned
  const open = (projects.data?.projects ?? []).filter((candidate) => !candidate.archivedAt)
  // Keyboard users move a pin up and down from here; others drag it. The
  // list shows this workspace's projects; other workspaces keep their own order.
  const listed = railProjects(open.filter((candidate) => candidate.organizationId === project.organizationId), project.id)
  const step = (label: string, icon: 'arrow-up' | 'arrow-down', by: -1 | 1): MenuEntry[] => {
    const order = pinned ? railOrderAfterStep(listed, project.id, by) : null
    return order
      ? [{ label, icon, onSelect: () => setOrder.mutate(railOrderKeepingOthers(order, open), { onError: (reason) => toastError('The order wasn’t saved', reason) }) }]
      : []
  }
  const togglePin = () => {
    updateNavigation
      .mutateAsync({ projectId: project.id, expectedVersion: project.navigation.version, navigation: project.navigation, pinned: !pinned })
      .then(() => showToast({ tone: 'success', title: pinned ? `${project.name} unpinned` : `${project.name} pinned` }))
      .catch((reason: unknown) => toastError('The pin didn’t change', reason))
  }
  const places: MenuEntry[] = projectRows(experience).rest.map((row) => ({ label: rowLabel(row, experience), icon: row.icon, onSelect: go(spaceHref(project.id, row.path)) }))
  const channels = experience.label('channel', 'many').toLowerCase()
  const items: MenuEntry[] = [
    ...places,
    { label: 'Search in this project', icon: 'search', onSelect: go(here(`/search?projectId=${encodeURIComponent(project.id)}`)) },
    ...(chat
      ? [
          { separator: true as const },
          ...(sidebar.data?.capabilities.createChannel ? [{ label: `New ${experience.word('channel')}`, icon: 'plus' as const, onSelect: () => setCreating(true) }] : []),
          ...(experience.shows('channel.browse') ? [{ label: `Browse ${channels}`, icon: 'hash' as const, onSelect: go(spaceHref(project.id, '/chat/channels')) }] : []),
          { label: 'Archived conversations', icon: 'archive' as const, onSelect: go(spaceHref(project.id, '/chat/archived')) },
        ]
      : []),
    { separator: true },
    ...(manage && experience.shows('area.subprojects')
      ? [{ label: 'New project inside', icon: 'layers' as const, onSelect: go(here(`/projects/new?inside=${encodeURIComponent(project.id)}`)) }]
      : []),
    ...(manage ? [{ label: 'Invite people', icon: 'user-plus' as const, onSelect: go(projectSettingsHref(project.id, 'members')) }] : []),
    ...(navigationWrite ? [{ label: pinned ? 'Unpin' : 'Pin to the top', icon: 'star' as const, onSelect: togglePin }] : []),
    ...(navigationWrite ? [...step('Move up', 'arrow-up', -1), ...step('Move down', 'arrow-down', 1)] : []),
    { label: 'Project settings', icon: 'settings', onSelect: go(projectSettingsHref(project.id)) },
  ]
  const reach = { onFocus: () => setNear(true), onPointerEnter: () => setNear(true) }
  return (
    <>
      <Menu
        items={items}
        label={`${project.name} menu`}
        placement="bottom-end"
        trigger={<IconButton className="aw-tree__menu" icon="more" label={`${project.name} options`} size="sm" tooltip={false} {...reach} />}
      />
      {creating ? (
        <Suspense fallback={null}>
          <ChannelCreator onClose={() => setCreating(false)} onCreated={(to) => go(to)()} open projectId={project.id} />
        </Suspense>
      ) : null}
    </>
  )
}
