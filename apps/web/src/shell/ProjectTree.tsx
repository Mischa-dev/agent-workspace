import { Suspense, lazy, useState, type DragEvent, type MouseEvent } from 'react'
import { useLocation, useNavigate } from 'react-router-dom'

import { here, spaceHref, spaceIdOf } from '../app/href'
import { toastError } from '../app/toastError'
import { useWorkspace } from '../app/workspace'
import { useAuthenticatedSession, type SessionUser } from '../auth/session'
import { useHomeExperience } from '../experience/layout'
import { useProjects, useSetRailOrder, useSwitchProject } from '../projects/hooks'
import { projectLocationHref } from '../projects/locations'
import { ProjectInitials } from '../projects/ProjectInitials'
import type { Project } from '../projects/types'
import { Badge, Icon, IconButton, RowLabel } from '../ui'
import { isMobileWidth } from './mobileNavigation'
import { useOpenProjects } from './openProjects'
import { ProjectPlaces } from './ProjectPlaces'
import { lastOpened, railOrderAfterDrop, railOrderKeepingOthers, railProjects, topProjectId } from './railProjects'
import { SidebarLink, SidebarSection } from './SidebarParts'

const ProjectMenu = lazy(() => import('./ProjectMenu'))

/** What a dragged project carries, so other drags (files, text) don't reorder the list. */
const DRAG_TYPE = 'application/x-agent-workspace-project'

/** A list this short shows every project unfolded until you fold one. */
const OPEN_AT_FIRST = 2

type Drag = { id: string; over: { id: string; after: boolean } | null }

function unmodifiedPrimaryClick(event: MouseEvent<HTMLAnchorElement>) {
  return event.button === 0 && !event.metaKey && !event.ctrlKey && !event.shiftKey && !event.altKey
}

/**
 * Your projects by name: the ones you pinned, in your order, then the ones
 * you opened last. Each unfolds to its places and channels; the one you are
 * in is unfolded for you.
 */
export function ProjectTree({
  current,
  onKeepOpen,
  onNavigate,
  selectedChannelId,
  thread,
  user,
}: {
  current: Project | null
  onKeepOpen: () => void
  onNavigate: () => void
  selectedChannelId?: string
  thread?: { id: string; name: string } | null
  user: SessionUser
}) {
  const query = useProjects()
  const workspace = useWorkspace()
  const several = useAuthenticatedSession().organizations.length > 1
  const experience = useHomeExperience()
  const navigate = useNavigate()
  const location = useLocation()
  const switchProject = useSwitchProject()
  const setOrder = useSetRailOrder()
  const [drag, setDrag] = useState<Drag | null>(null)
  const everywhere = (query.data?.projects ?? []).filter((project) => !project.archivedAt)
  // This workspace's, without the ones where Projects is off for you (AWD-75).
  const projects = everywhere.filter(
    (project) => !project.modulesOff?.includes('projects') && (!several || !workspace || project.organizationId === workspace.id),
  )
  // The address says which project the page is in before the page has loaded it,
  // so no other one unfolds meanwhile.
  const addressId = spaceIdOf(location.pathname)
  const currentId = current?.id ?? addressId ?? null
  const rows = railProjects(projects, currentId)
  // Inside a sub-project, the project it sits under is the one unfolded
  // (its own, when it is pinned).
  const litId = rows.some((project) => project.id === currentId) ? currentId : topProjectId(projects, currentId)
  // Someone's own space, or a project this list leaves out, opened by its address.
  const outside = current && !projects.some((project) => project.id === current.id) ? current : null
  const { isOpen, setOpen } = useOpenProjects(
    litId,
    // A short list opens whole, so its channels are there without a click;
    // a long one, only the project you were in last, where the page is in none.
    (rows.length <= OPEN_AT_FIRST ? rows : litId || addressId ? [] : [lastOpened(rows) ?? rows[0]]).map((project) => project.id),
  )
  const on = experience.moduleOn('projects')
  if (!on && !rows.length && !outside) return null

  // Opens the project at once from what's cached, then records the visit
  // in the background. The page says if the project is gone.
  const openProject = (project: Project, event: MouseEvent<HTMLAnchorElement>) => {
    if (!unmodifiedPrimaryClick(event)) return
    event.preventDefault()
    const overview = spaceHref(project.id)
    if (project.id === litId) {
      // The open project's own row leads to its overview, and folds it when it is already there.
      if (location.pathname === overview) setOpen(project.id, !isOpen(project.id))
      else {
        onNavigate()
        navigate(overview)
      }
      return
    }
    setOpen(project.id, true)
    // On a phone the drawer stays, so the next tap can pick a channel.
    if (isMobileWidth()) onKeepOpen()
    else onNavigate()
    navigate(projectLocationHref(project.id, project.navigation.location))
    if (project.capabilities.navigationWrite) {
      switchProject
        .mutateAsync({ projectId: project.id, expectedVersion: project.navigation.version, navigation: project.navigation })
        .catch(() => undefined)
    }
  }

  const dragOver = (event: DragEvent<HTMLLIElement>, project: Project) => {
    if (!drag || !event.dataTransfer.types.includes(DRAG_TYPE)) return
    event.preventDefault()
    event.dataTransfer.dropEffect = 'move'
    const box = event.currentTarget.getBoundingClientRect()
    const over = { id: project.id, after: event.clientY > box.top + box.height / 2 }
    if (drag.over?.id !== over.id || drag.over.after !== over.after) setDrag({ ...drag, over })
  }
  const drop = (event: DragEvent<HTMLLIElement>) => {
    if (!drag) return
    event.preventDefault()
    const order = drag.over ? railOrderAfterDrop(rows, drag.id, drag.over) : null
    setDrag(null)
    if (order) setOrder.mutate(railOrderKeepingOthers(order, everywhere), { onError: (reason) => toastError('The order wasn’t saved', reason) })
  }

  const places = (project: Project) => (
    <ProjectPlaces
      onNavigate={onNavigate}
      project={current && current.id === project.id ? current : project}
      selectedChannelId={current?.id === project.id ? selectedChannelId : undefined}
      thread={current?.id === project.id ? thread : null}
    />
  )

  return (
    <SidebarSection
      addLabel="New project"
      label={on ? 'Projects' : 'Spaces'}
      onAdd={
        user.capabilities.createProject && on
          ? () => {
              onNavigate()
              navigate(here('/projects/new'))
            }
          : undefined
      }
    >
      {query.isPending ? <li aria-label="Loading projects" className="aw-tree__loading" key="loading" role="status" /> : null}
      {outside ? (
        <li className="aw-tree" key={outside.id}>
          <div className="aw-tree__row is-current">
            <a className="aw-item" href={spaceHref(outside.id)} onClick={(event) => openProject(outside, event)}>
              <span className="aw-item__lead">{outside.kind === 'personal' ? <Icon name="user" /> : <ProjectInitials project={outside} size={20} />}</span>
              <RowLabel title={outside.kind === 'personal' ? 'My space' : outside.name} />
            </a>
          </div>
          {places(outside)}
        </li>
      ) : null}
      {rows.map((project) => {
        const open = isOpen(project.id)
        const mark = drag?.over?.id === project.id && drag.id !== project.id ? (drag.over.after ? ' is-drop-after' : ' is-drop-before') : ''
        const lit = project.id === litId
        // A sub-project's own places show under the project it is inside.
        const inside = lit && current && current.id !== project.id && current.parentId ? current : null
        return (
          <li
            className={`aw-tree${mark}${drag?.id === project.id ? ' is-dragging' : ''}`}
            data-project={project.id}
            key={project.id}
            onDragOver={(event) => dragOver(event, project)}
            onDrop={drop}
          >
            <div className={`aw-tree__row${lit ? ' is-current' : ''}`}>
              <a
                aria-current={lit ? 'true' : undefined}
                aria-label={`${project.name}${project.attentionCount ? `, ${project.attentionCount} need you` : ''}`}
                className="aw-item"
                draggable={project.capabilities.navigationWrite}
                href={projectLocationHref(project.id, project.navigation.location)}
                onClick={(event) => openProject(project, event)}
                onDragEnd={() => setDrag(null)}
                onDragStart={(event) => {
                  if (isMobileWidth() || !project.capabilities.navigationWrite) return
                  event.dataTransfer.effectAllowed = 'all'
                  event.dataTransfer.setData(DRAG_TYPE, project.id)
                  setDrag({ id: project.id, over: null })
                }}
              >
                <span className="aw-item__lead">
                  <ProjectInitials project={project} size={20} />
                </span>
                <RowLabel title={project.name} />
                {project.attentionCount ? <Badge count={project.attentionCount} /> : null}
              </a>
              <Suspense fallback={null}>
                <ProjectMenu onNavigate={onNavigate} open={open} project={lit && current?.id === project.id ? current : project} />
              </Suspense>
              <IconButton
                aria-expanded={open}
                className="aw-tree__fold"
                icon="chevron-right"
                label={open ? `Fold ${project.name}` : `Unfold ${project.name}`}
                onClick={() => setOpen(project.id, !open)}
                size="sm"
                tooltip={false}
              />
            </div>
            {open ? places(project) : null}
            {inside && open ? (
              <div className="aw-tree__inside">
                <p className="aw-tree__name">{inside.name}</p>
                {places(inside)}
              </div>
            ) : null}
          </li>
        )
      })}
      {on && projects.length > rows.length ? <SidebarLink icon="list" key="all" label="All projects" onNavigate={onNavigate} to={here('/projects')} /> : null}
    </SidebarSection>
  )
}
