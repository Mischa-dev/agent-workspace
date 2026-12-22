import type { Project, ProjectLocation } from './types'
import { useRememberProjectLocation } from './useRememberProjectLocation'

/**
 * Remembers this page as the person's place in the project, so the project
 * opens here next time.
 */
export function RememberPlace({ location, project }: { location: ProjectLocation; project: Project }) {
  useRememberProjectLocation(
    project.id,
    location,
    !project.archivedAt && project.capabilities.navigationWrite,
    project.navigation,
  )
  return null
}
