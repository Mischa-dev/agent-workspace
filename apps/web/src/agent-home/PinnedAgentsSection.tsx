import { here } from '../app/href'
import { SidebarLink, SidebarSection } from '../shell/SidebarParts'
import { usePinnedAgents } from './api'
import { agentHomePath } from './paths'

/**
 * The agents you pinned, at the top of Messages. Each opens as its home:
 * its chat, side chats, Activity and the views it declares.
 */
export default function PinnedAgentsSection({ onNavigate }: { onNavigate: () => void }) {
  const pins = usePinnedAgents()
  const agents = pins.data?.agents ?? []
  if (!agents.length) return null
  return (
    <SidebarSection label="Agents">
      {agents.map((agent) => (
        <SidebarLink
          avatar={{ name: agent.name, kind: 'agent', seed: agent.agentId }}
          key={agent.agentId}
          label={agent.name}
          onNavigate={onNavigate}
          to={here(agentHomePath(agent.agentId))}
        />
      ))}
    </SidebarSection>
  )
}
