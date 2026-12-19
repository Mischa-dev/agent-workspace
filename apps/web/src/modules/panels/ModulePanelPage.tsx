import { useParams } from 'react-router-dom'

import { useProjectExperience } from '../../experience/layout'
import { useProject } from '../../projects/hooks'
import { useShellPage } from '../../shell/shellStore'
import { EmptyState, ErrorState, ListSkeleton, PageHeader } from '../../ui'
import { PanelHost } from './PanelHost'
import { useModulePanels } from './usePanels'
import './panels.css'

/**
 * A connected module's `space.tab` panel (M1.14) as a page of its space:
 * the sidebar row `ModulePanelRows` draws leads here. Workspace knows only
 * the module, the panel's id and its title; what is in it is the app's,
 * drawn in Workspace's own blocks. A panel the viewer's layout hides, or
 * that the app no longer declares, isn't found.
 */
export default function ModulePanelPage() {
  const { projectId = '', moduleId = '', panel = '' } = useParams()
  return <ModulePanel key={`${projectId}:${moduleId}:${panel}`} moduleId={moduleId} panel={panel} projectId={projectId} />
}

function ModulePanel({ moduleId, panel, projectId }: { moduleId: string; panel: string; projectId: string }) {
  const project = useProject(projectId)
  const experience = useProjectExperience(projectId)
  useShellPage({ project: project.data })
  const listed = useModulePanels('space.tab', { spaceId: projectId, workspaceId: project.data?.organizationId, experience })
  const entry = listed.panels.find((one) => one.moduleId === moduleId && one.panel === panel)

  return (
    <div className="aw-page aw-module-panel-page">
      {entry ? <PageHeader icon="layers" title={entry.title} /> : null}
      {listed.isPending ? <ListSkeleton label="Loading" rows={4} /> : null}
      {listed.error ? <ErrorState error={listed.error} title="This app’s tab didn’t load" /> : null}
      {!listed.isPending && !listed.error && !entry ? (
        <EmptyState icon="layers" title="This tab isn’t here">
          The app that drew it may have been removed or switched off, or your layout hides it.
        </EmptyState>
      ) : null}
      {entry ? (
        <PanelHost label={entry.title} place={{ moduleId, panel, spaceId: projectId, workspaceId: project.data?.organizationId }} />
      ) : null}
    </div>
  )
}
