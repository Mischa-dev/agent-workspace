import { NavLink } from 'react-router-dom'

import { threadHref } from '../launch/launchModel'
import { SidebarSection } from '../shell/SidebarParts'
import type { AgentPresence } from './api'
import { AgentMark } from './AgentMark'
import { usePresence } from './hooks'
import { presenceLabel } from './presenceModel'
import './agents.css'

/**
 * The project's agents in its sidebar. One that is working or waiting on you
 * says so and links to the thread; an idle one is just its name, since idle
 * is how an agent usually is. Polled, and loaded on its own.
 */
export default function SidebarAgents({ onNavigate, projectId }: { onNavigate: () => void; projectId: string }) {
  const presence = usePresence(projectId)
  const agents = presence.data?.agents ?? []
  if (!agents.length) return null
  return (
    <SidebarSection label="Agents">
      {agents.map((agent) => (
        <li key={agent.actorId}>
          <AgentRow agent={agent} onNavigate={onNavigate} projectId={projectId} />
        </li>
      ))}
    </SidebarSection>
  )
}

function AgentRow({ agent, onNavigate, projectId }: { agent: AgentPresence; onNavigate: () => void; projectId: string }) {
  const busy = agent.state !== 'idle'
  const label = presenceLabel(agent)
  const named = busy ? `${agent.name}, ${label}` : agent.name
  const classes = ['aw-item', 'aw-sideagent', busy ? 'is-busy' : '']
  const body = (
    <>
      <span className="aw-item__lead aw-sideagent__lead">
        <AgentMark avatar={agent.avatar} color={agent.color} name={agent.name} seed={agent.actorId} size={20} />
        {busy ? <span aria-hidden className={`aw-agentdot aw-agentdot--${agent.state} aw-sideagent__dot`} /> : null}
      </span>
      <span className="aw-item__label aw-sideagent__text">
        <span className="aw-sideagent__name">{agent.name}</span>
        {busy ? <span className="aw-sideagent__state">{label}</span> : null}
      </span>
    </>
  )
  if (!agent.conversationId) {
    return (
      <div aria-label={named} className={classes.filter(Boolean).join(' ')} role="group">
        {body}
      </div>
    )
  }
  return (
    <NavLink
      aria-label={named}
      className={({ isActive }) => [...classes, isActive ? 'is-active' : ''].filter(Boolean).join(' ')}
      onClick={onNavigate}
      to={threadHref(projectId, agent.conversationId)}
    >
      {body}
    </NavLink>
  )
}
