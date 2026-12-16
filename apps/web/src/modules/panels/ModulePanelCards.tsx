import type { Experience } from '../../experience/layout'
import { Section } from '../../ui'
import { PanelHost } from './PanelHost'
import { useModulePanels } from './usePanels'
import './panels.css'

/**
 * Connected modules' `home.card` panels (M1.14), one section each on Home.
 * Each is a layout part of its own, so a layout hides it like any section.
 * Nothing is drawn while the list loads or when there are none.
 */
export default function ModulePanelCards({ experience, workspaceId }: { experience: Pick<Experience, 'shows'>; workspaceId: string }) {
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
