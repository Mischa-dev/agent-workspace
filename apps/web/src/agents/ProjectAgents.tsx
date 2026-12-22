import { Link } from 'react-router-dom'

import { here } from '../app/href'
import { threadHref } from '../launch/launchModel'
import { Avatar, Section } from '../ui'
import { AgentMark } from './AgentMark'
import { usePresence } from './hooks'
import { presenceLabel } from './presenceModel'

/**
 * The project's agents on its overview. One that is working or waiting on you
 * says so and leads to the thread; an idle one leads to its own page, since
 * idle is how an agent usually is. Polled, and loaded on its own.
 */
export default function ProjectAgents({ projectId }: { projectId: string }) {
  const agents = usePresence(projectId).data?.agents ?? []
  if (!agents.length) return null
  return (
    <Section title="Agents">
      <ul className="aw-overview__lines">
        {agents.map((agent) => {
          const busy = agent.state !== 'idle'
          return (
            <li key={agent.actorId}>
              <Link to={busy && agent.conversationId ? threadHref(projectId, agent.conversationId) : here(`/messages/agents/${encodeURIComponent(agent.actorId)}`)}>
                {agent.avatar ? (
                  <AgentMark avatar={agent.avatar} color={agent.color} name={agent.name} seed={agent.actorId} size={20} />
                ) : (
                  <Avatar kind="agent" name={agent.name} seed={agent.actorId} size={20} working={agent.state === 'working'} />
                )}
                <span>{agent.name}</span>
                {busy ? <small>{presenceLabel(agent)}</small> : null}
              </Link>
            </li>
          )
        })}
      </ul>
    </Section>
  )
}
