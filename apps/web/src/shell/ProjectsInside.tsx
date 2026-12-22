import { spaceHref } from '../app/href'
import { useListedProjects } from '../projects/hooks'
import { ProjectInitials } from '../projects/ProjectInitials'
import type { Project } from '../projects/types'
import { projectsInside } from './railProjects'
import { SidebarLink } from './SidebarParts'

/** The projects straight inside this one. */
export default function ProjectsInside({ onNavigate, project }: { onNavigate: () => void; project: Project }) {
  const projects = useListedProjects()
  return projectsInside(projects.data?.projects ?? [], project.id).map((child) => (
    <SidebarLink
      badge={child.attentionCount || undefined}
      key={child.id}
      label={child.name}
      mark={<ProjectInitials project={child} size={20} />}
      onNavigate={onNavigate}
      to={child.navigation.href || spaceHref(child.id)}
    />
  ))
}
