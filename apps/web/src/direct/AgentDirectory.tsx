import { useQuery } from '@tanstack/react-query'
import { useState } from 'react'
import { Link } from 'react-router-dom'

import { opQuery } from '../api/ops'
import { here } from '../app/href'
import { thingHref } from '../app/thingHref'
import { useHomeExperience } from '../experience/layout'
import { Avatar, Banner, ButtonLink, EmptyState, Icon, Row, RowList, TextField, actorKind, countLabel, formatRelative } from '../ui'
import { useAgentsWithHomes } from '../agent-home/api'
import { agentHomePath } from '../agent-home/paths'
import type { DirectOverview } from './api'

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
  const shown = agents.filter((person) => [person.displayName, person.handle].some((word) => word.toLowerCase().includes(query)))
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
        {overview.capabilities.manageAgents ? 'Open Manage agents to connect one here or in a project.' : 'Agents appear here when you share a workspace or a project.'}
      </EmptyState>
    )
  }
  return (
    <>
      {agents.length > 6 || filter ? (
        <TextField aria-label="Find an agent" onChange={(event) => setFilter(event.target.value)}
          placeholder="Find an agent by name or handle" type="search" value={filter} />
      ) : null}
      {activity.isError ? (
        <Banner onRetry={() => void activity.refetch()} tone="warning">Agent activity didn’t load. You can still open a conversation.</Banner>
      ) : null}
      {!shown.length ? <EmptyState icon="search" title="No matching agents">Try another name or handle.</EmptyState> : (
        <RowList flat label="Agents">
          {shown.map((person) => {
            const agent = work.get(person.id)
            const claim = experience.moduleOn('tasks') ? agent?.claims?.[0] : null
            const answering = agent?.replyRequests.answering ?? 0
            const chat = messages.find((dm) => dm.members.some((member) => member.id === person.id))
            // A home lives in this workspace: an agent met through another
            // one keeps its DM link.
            const home = withHomes?.has(person.id) ?? false
            const to = home
              ? here(agentHomePath(person.id))
              : chat ? here(`/messages/${encodeURIComponent(chat.id)}`) : here(`/messages?to=${encodeURIComponent(person.id)}`)
            const canMessage = home || chat || overview.capabilities.startConversation
            const shared = agent?.projects.filter((project) => project.id !== overview.workspaceSpaceId)
            const waiting = agent?.replyRequests.waiting ?? 0
            return (
              <Row
                key={person.id}
                className={canMessage ? 'aw-row--link' : undefined}
                leading={<Avatar kind="agent" name={person.displayName} seed={person.id} showPresence size={36} />}
                title={
                  <span className="aw-row__titleline">
                    {canMessage ? (
                      <Link aria-label={`Message ${person.displayName}`} className="aw-row__link" to={to}>{person.displayName}</Link>
                    ) : person.displayName}
                    <span className="aw-quiet">@{person.handle}</span>
                  </span>
                }
                meta={claim ? (
                  <Link className="aw-textlink" to={thingHref('task', claim.taskId)}>{claim.title}</Link>
                ) : answering ? `Answering ${countLabel(answering, 'request')}`
                  : waiting ? `${countLabel(waiting, 'request')} waiting for a reply`
                  : chat?.lastActivityAt ? `Last message ${formatRelative(chat.lastActivityAt)}`
                  : agent?.lastCheckIn ? `Last check-in ${formatRelative(agent.lastCheckIn)}`
                  : shared?.length ? shared.map((project) => project.name).join(' · ') : null}
                // An agent's page is read in this workspace: only the agents
                // this workspace lists have one here.
                actions={agent ? (
                  <ButtonLink aria-label={`About ${person.displayName}`} size="sm" to={here(`/messages/agents/${encodeURIComponent(person.id)}`)} variant="ghost">
                    About
                  </ButtonLink>
                ) : null}
                aside={canMessage ? <Icon className="aw-row__chev" name="message" size={18} /> : null}
              />
            )
          })}
        </RowList>
      )}
    </>
  )
}
