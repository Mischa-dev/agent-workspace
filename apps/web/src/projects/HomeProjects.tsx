import { useMemo, type MouseEvent } from 'react'
import { useNavigate } from 'react-router-dom'

import { here } from '../app/href'
import { useAuthenticatedSession } from '../auth/session'
import { Banner, ButtonLink, EmptyState, ErrorState, ListSkeleton, Section, countLabel, relativeDay } from '../ui'
import { useSwitchProject, type useWorkspaceProjects } from './hooks'
import { MoreLink } from './MoreLink'
import { ProjectInitials } from './ProjectInitials'
import type { Project } from './types'

const RECENT_PROJECTS = 6

const openedAt = (project: Project) => (project.navigation.lastOpenedAt ? Date.parse(project.navigation.lastOpenedAt) || 0 : 0)

function openedLabel(iso: string | null) {
  const day = iso ? relativeDay(iso) : null
  return day ? `Opened ${day}` : 'Not opened yet'
}

/** The projects you were in last, each opening where you left it. */
export function HomeProjects({ query, projects }: { query: ReturnType<typeof useWorkspaceProjects>['query']; projects: Project[] | null }) {
  const session = useAuthenticatedSession()
  const switchProject = useSwitchProject()
  const navigate = useNavigate()
  const canCreate = session.user.capabilities.createProject
  const none = query.isSuccess && projects?.length === 0
  // The inbox and working list update independently. Parse each date once per project list.
  const recent = useMemo(
    () => (projects ?? [])
      .map((project) => ({ project, opened: openedAt(project) }))
      .sort((left, right) => right.opened - left.opened)
      .slice(0, RECENT_PROJECTS),
    [projects],
  )

  // Opens the project at once where you left it, and records the visit in the background.
  const open = (project: Project, event: MouseEvent<HTMLAnchorElement>) => {
    if (event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return
    event.preventDefault()
    navigate(project.navigation.href)
    if (project.capabilities.navigationWrite) {
      switchProject
        .mutateAsync({ projectId: project.id, expectedVersion: project.navigation.version, navigation: project.navigation })
        .catch(() => undefined)
    }
  }

  return (
    <Section
      actions={projects?.length ? <MoreLink to={here('/projects')}>All projects</MoreLink> : null}
      id="recent-projects-heading"
      title="Projects"
    >
      {query.isPending ? <ListSkeleton label="Loading your projects" rows={3} /> : null}
      {query.isError ? (
        projects ? (
          <Banner tone="warning" onRetry={() => void query.refetch()}>Your projects may be out of date.</Banner>
        ) : (
          <ErrorState error={query.error} onRetry={() => void query.refetch()} title="Your projects didn’t load" />
        )
      ) : null}
      {none ? (
        <EmptyState
          action={
            canCreate ? (
              <ButtonLink icon="plus" to={here('/projects/new')} variant="primary">
                New project
              </ButtonLink>
            ) : null
          }
          icon="home"
          title={canCreate ? 'Create your first project' : 'No projects yet'}
        >
          {canCreate ? 'A project holds its own channels, tasks, docs and agents.' : 'Ask a workspace owner or admin to add you to a project.'}
        </EmptyState>
      ) : null}
      {recent.length ? (
        <ul aria-label="Recent projects" className="aw-home__projects">
          {recent.map(({ project }) => (
            <li key={project.id}>
              <a className="aw-projectcard" data-part="project-card" href={project.navigation.href} onClick={(event) => open(project, event)}>
                <ProjectInitials project={project} size={28} />
                <span>
                  <strong>{project.name}</strong>
                  <span className={project.attentionCount ? 'is-waiting' : undefined}>
                    {project.attentionCount
                      ? `${countLabel(project.attentionCount, 'thing')} ${project.attentionCount === 1 ? 'needs' : 'need'} you`
                      : openedLabel(project.navigation.lastOpenedAt)}
                  </span>
                </span>
              </a>
            </li>
          ))}
        </ul>
      ) : null}
    </Section>
  )
}
