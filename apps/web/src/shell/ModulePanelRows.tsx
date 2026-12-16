import { useProjectExperience } from '../experience/layout'
import { modulePanelHref } from '../projects/locations'
import { useModulePanels } from '../modules/panels/usePanels'
import type { Project } from '../projects/types'
import { SidebarLink } from './SidebarParts'

// M1.14: a connected module's `space.tab` panels, one sidebar row each, in
// every space where its app may draw. Each is a layout part of its own
// (`panel.<module key>.<panel>`), so a layout or My view hides it like any
// other row. Loaded after the shell.

export default function ModulePanelRows({ onNavigate, project }: { onNavigate: () => void; project: Project }) {
  const experience = useProjectExperience(project.id)
  const { panels } = useModulePanels('space.tab', { spaceId: project.id, workspaceId: project.organizationId, experience })
  return (
    <>
      {panels.map((panel) => (
        <SidebarLink
          icon="layers"
          key={`${panel.moduleId}:${panel.panel}`}
          label={panel.title}
          onNavigate={onNavigate}
          to={modulePanelHref(project.id, panel.moduleId, panel.panel)}
        />
      ))}
    </>
  )
}
