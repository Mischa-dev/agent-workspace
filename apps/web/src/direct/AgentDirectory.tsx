import { useQuery } from '@tanstack/react-query'
import { useState, type CSSProperties } from 'react'
import { Link } from 'react-router-dom'

import { opQuery } from '../api/ops'
import { here } from '../app/href'
import { thingHref } from '../app/thingHref'
import { AgentReach } from '../agents/AgentReach'
import { useHomeExperience } from '../experience/layout'
import { Avatar, Banner, ButtonLink, EmptyState, TextField, actorKind, countLabel, faceColor, formatRelative } from '../ui'
import { useAgentsWithHomes } from '../agent-home/api'
import { agentHomePath } from '../agent-home/paths'
import type { DirectOverview } from './api'
import './agentDirectory.css'

/** An existing DM stays reachable even when a new one cannot be started. */
export default function AgentDirectory({ overview }: { overview: DirectOverview }) {
  const [filter, setFilter] = useState('')
  const experience = useHomeExperience()
  // An agent's row opens its home where homes are on: its chat first, then Activity and views.
  const withHomes = useAgentsWithHomes()
  const messages = overview.conversations.filter((chat) => chat.kind === 'dm')
  const people = [...overview.people, ...messages.flatMap((chat) => chat.members)]
  const agents = [...new Map(people.filter((person) => actorKind(person.kind) === 'agent').map((person) => [person.id, person])).values()]
  const query = filter.trim().toLowerCase().replace(/^@/, '')
  const shown = agents.filter((person) => [person.displayName, person.handle, overview.agents[person.id]?.about ?? ''].some((word) => word.toLowerCase().includes(query)))
  // The first page already covers smaller directories. Filtering those is entirely local.
  const activityQuery = agents.length > 100 ? query : ''
  const activity = useQuery({
    ...opQuery('agent_list', { limit: 100, ...(activityQuery ? { query: activityQuery } : {}) }, { workspaceId: overview.organizationId }),
    enabled: agents.length > 0,
    staleTime: 30_000,
  })
  const work = new Map(activity.data?.agents.map((agent) => [agent.actorId, agent]))
  if (!agents.length) {
    return (
      <EmptyState icon="bot" title="No agents to message yet">
        {overview.capabilities.manageAgents ? 'Add one and message it from here.' : 'Agents appear here when you share a workspace or a project.'}
      </EmptyState>
    )
  }
  return (
    <>
      {agents.length > 6 || filter ? (
        <TextField compact aria-label="Find an agent" onChange={(event) => setFilter(event.target.value)}
          placeholder="Find an agent by name or handle" type="search" value={filter} />
      ) : null}
      {activity.isError ? (
        <Banner onRetry={() => void activity.refetch()} tone="warning">Agent activity didn’t load. You can still open a conversation.</Banner>
      ) : null}
      {!shown.length ? <EmptyState icon="search" title="No matching agents">Try another name or handle.</EmptyState> : (
        <ul aria-label="Agents" className="aw-agentgrid">
          {shown.map((person) => {
            const agent = work.get(person.id)
            const claim = experience.moduleOn('tasks') ? agent?.claims?.[0] : null
            const answering = agent?.replyRequests.answering ?? 0
            const waiting = agent?.replyRequests.waiting ?? 0
            const chat = messages.find((dm) => dm.members.some((member) => member.id === person.id))
            // A home lives in this workspace: an agent met through another
            // one keeps its DM link.
            const home = withHomes?.has(person.id) ?? false
            const to = home
              ? here(agentHomePath(person.id))
              : chat ? here(`/messages/${encodeURIComponent(chat.id)}`) : here(`/messages/new?to=${encodeURIComponent(person.id)}`)
            const canMessage = home || chat || overview.capabilities.startConversation
            const shared = agent?.projects.filter((project) => project.id !== overview.workspaceSpaceId)
            const presence = overview.agents[person.id]
            const working = Boolean(claim || answering)
            return (
              <li className="aw-agenttile" data-part="agent-tile" key={person.id} style={{ '--who': faceColor(person.id) } as CSSProperties}>
                <Avatar kind="agent" name={person.displayName} seed={person.id} showPresence size={56} working={working} />
                <div className="aw-agenttile__name">
                  {/* An agent's page is read in this workspace: only the agents
                      this workspace lists have one here. */}
                  <strong>
                    {agent ? (
                      <Link to={here(`/messages/agents/${encodeURIComponent(person.id)}`)}>{person.displayName}</Link>
                    ) : person.displayName}
                  </strong>
                  <span>@{person.handle}</span>
                  {presence?.about ? <span className="aw-agenttile__about">{presence.about}</span> : null}
                </div>
                <p className="aw-agenttile__now">
                  {claim ? (
                    <>Working on <Link className="aw-textlink" to={thingHref('task', claim.taskId)}>{claim.title}</Link></>
                  ) : answering ? `Answering ${countLabel(answering, 'request')}`
                    : waiting ? `${countLabel(waiting, 'request')} waiting for a reply`
                    : chat?.last ? chat.last.text
                    : agent?.lastCheckIn ? `Last check-in ${formatRelative(agent.lastCheckIn)}`
                    : 'Nothing yet'}
                </p>
                <p className="aw-agenttile__facts">
                  {presence && presence.reach !== 'online' ? <AgentReach lastSeenAt={presence.lastSeenAt} reach={presence.reach} /> : null}
                  {shared?.length ? <span>{shared.length > 2 ? countLabel(shared.length, 'project') : shared.map((project) => project.name).join(', ')}</span> : null}
                </p>
                {canMessage ? (
                  <ButtonLink aria-label={`Message ${person.displayName}`} className="aw-agenttile__talk" icon="message" size="sm" to={to}>
                    Message
                  </ButtonLink>
                ) : null}
              </li>
            )
          })}
        </ul>
      )}
    </>
  )
}
