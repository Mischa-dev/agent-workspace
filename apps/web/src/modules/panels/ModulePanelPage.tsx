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
 * drawn in Workspace's own blocks. Where the viewer's layout hides connected
 * apps' panels, or the app no longer declares this one, it isn't found.
 */
export default function ModulePanelPage() {
  const { projectId = '', moduleId = '', panel = '' } = useParams()
  return <ModulePanel key={`${projectId}:${moduleId}:${panel}`} moduleId={moduleId} panel={panel} projectId={projectId} />
}

function ModulePanel({ moduleId, panel, projectId }: { moduleId: string; panel: string; projectId: string }) {
  const project = useProject(projectId)
  const experience = useProjectExperience(projectId)
  useShellPage({ project: project.data })
  const listed = useModulePanels('space.tab', { spaceId: projectId, workspaceId: project.data?.organizationId, experience, enabled: Boolean(project.data) })
  const loading = project.isPending || listed.isPending
  const error = project.error ?? listed.error
  const entry = listed.panels.find((one) => one.moduleId === moduleId && one.panel === panel)

  return (
    <div className="aw-page aw-module-panel-page">
      {entry ? <PageHeader icon="layers" title={entry.title} /> : null}
      {loading ? <ListSkeleton label="Loading" rows={4} /> : null}
      {error ? <ErrorState error={error} onRetry={() => void (project.error ? project.refetch() : listed.refetch())} title="This app’s tab didn’t load" /> : null}
      {!loading && !error && !entry ? (
        <EmptyState icon="layers" title="This tab isn’t here">
          The app that drew it may have been removed or switched off, or panels from connected apps are off here.
        </EmptyState>
      ) : null}
      {entry ? (
        <PanelHost label={entry.title} place={{ moduleId, panel, spaceId: projectId, workspaceId: project.data?.organizationId }} />
      ) : null}
    </div>
  )
}
