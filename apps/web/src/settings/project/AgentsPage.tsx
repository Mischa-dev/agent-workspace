import { AgentProfiles } from '../../agents/AgentProfiles'
import { ExternalAgentSettings } from '../../external-agents/ExternalAgentSettings'
import { PageHeader, Section } from '../../ui'
import { workspaceSettingsHref } from '../paths'
import { ScopedSettings } from '../ScopedSettings'
import { defaultWorkspace } from '../workspaceChoice'
import type { SettingsPageProps } from '../types'

/** Project › Agents: everyone here that is an agent, then the ones this project starts itself. */
export default function AgentsPage({ project, session }: SettingsPageProps) {
  if (!project) return null
  const workspaceHref = defaultWorkspace(session)?.id === project.organizationId ? workspaceSettingsHref('general') : undefined
  return (
    <>
      <PageHeader icon="bot" title="Agents">
        The agents that work in {project.name}. Open one to change its name, who can ask it and how it works.
      </PageHeader>
      <ExternalAgentSettings projectId={project.id} />
      <Section description="Nobody has to be tagged. Agents are asked one at a time, until one takes it." id="finding-someone" title="Finding someone">
        <ScopedSettings prefixes={['pickups.']} target={{ scope: 'project', organizationId: project.organizationId, projectId: project.id }} workspaceHref={workspaceHref} />
      </Section>
      <AgentProfiles projectId={project.id} />
    </>
  )
}
