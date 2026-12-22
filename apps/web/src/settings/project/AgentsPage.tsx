import { AgentProfiles } from '../../agents/AgentProfiles'
import { ExternalAgentSettings } from '../../external-agents/ExternalAgentSettings'
import { PageHeader } from '../../ui'
import type { SettingsPageProps } from '../types'

/** Project › Agents: everyone here that is an agent, then the ones this project starts itself. */
export default function AgentsPage({ project }: SettingsPageProps) {
  if (!project) return null
  return (
    <>
      <PageHeader icon="bot" title="Agents">
        The agents that work in {project.name}. Open one to change its name, who can ask it and how it works.
      </PageHeader>
      <ExternalAgentSettings projectId={project.id} />
      <AgentProfiles projectId={project.id} />
    </>
  )
}
