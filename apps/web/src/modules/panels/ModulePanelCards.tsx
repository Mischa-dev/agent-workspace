import type { Experience } from '../../experience/layout'
import { Section } from '../../ui'
import { PanelHost } from './PanelHost'
import { useModulePanels } from './usePanels'
import './panels.css'

/**
 * Connected modules' `home.card` panels (M1.14), one section each on Home.
 * Drawn only where the layout shows `workspace.app_panels`, and not while the
 * list loads or when there are none.
 */
export default function ModulePanelCards({ experience, workspaceId }: { experience: Pick<Experience, 'modules' | 'shows'>; workspaceId: string }) {
  const { panels } = useModulePanels('home.card', { workspaceId, experience })
  if (!panels.length) return null
  return (
    <div className="aw-module-cards">
      {panels.map((panel) => (
        <Section id={`module-card-${panel.moduleId}-${panel.panel}`} key={`${panel.moduleId}:${panel.panel}`} title={panel.title}>
          <PanelHost label={panel.title} place={{ moduleId: panel.moduleId, panel: panel.panel, workspaceId }} />
        </Section>
      ))}
    </div>
  )
}
