import { PageEmbed } from '../memory/embeds/PageEmbed'
import { PanelHost } from '../modules/panels/PanelHost'
import { useWorkspaceId } from '../app/workspace'
import { PageHeader } from '../ui'
import type { AgentHomeView } from './api'

/**
 * A view an agent declared for its home: something of the workspace drawn
 * live by the module that owns its address (as a page's embed is), or a
 * connected module's panel. The reader's own access decides what it shows.
 */
export function AgentView({ view }: { view: AgentHomeView }) {
  const workspaceId = useWorkspaceId()
  return (
    <>
      <PageHeader level={2} title={view.label} />
      {view.panel ? (
        <PanelHost label={view.label} place={{ moduleId: view.panel.module, panel: view.panel.panel, workspaceId: workspaceId ?? undefined }} />
      ) : view.href ? (
        <PageEmbed framed={false} href={view.href} label={view.label} />
      ) : null}
    </>
  )
}
