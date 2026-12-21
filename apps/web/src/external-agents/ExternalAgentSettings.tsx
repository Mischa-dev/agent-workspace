import { useQuery } from '@tanstack/react-query'
import { Link } from 'react-router-dom'

import { queryKeys } from '../api/queryKeys'
import { here } from '../app/href'
import { Avatar, ButtonLink, EmptyState, ErrorState, ListSkeleton, Row, RowList, Section, StatusChip, formatFullDate, formatRelative } from '../ui'
import { listExternalAgents, type ExternalAgentConnection } from './api'
import '../styles/pages.css'

/** The agents connected to one space. Each one's settings are on its own page. */
export function ExternalAgentSettings({ projectId }: { projectId: string }) {
  const connections = useQuery({
    queryKey: queryKeys.externalAgents(projectId),
    queryFn: () => listExternalAgents(projectId),
  })
  const add = (
    <ButtonLink icon="plus" to={here(`/messages/agents/new?project=${encodeURIComponent(projectId)}`)}>
      Add an agent
    </ButtonLink>
  )
  return (
    <Section actions={connections.data?.connections.length ? add : null} title="Agents here">
      {connections.isPending ? (
        <ListSkeleton avatars label="Loading agents" rows={2} />
      ) : connections.isError ? (
        <ErrorState error={connections.error} onRetry={() => void connections.refetch()} title="Agents didn’t load" />
      ) : connections.data.connections.length ? (
        <RowList label="Agents here">
          {connections.data.connections.map((connection) => (
            <AgentRow connection={connection} key={connection.id} />
          ))}
        </RowList>
      ) : (
        <EmptyState action={add} icon="bot" title="No agents here yet">
          Add one and it works here under its own name.
        </EmptyState>
      )}
    </Section>
  )
}

/** Agents of a space that someone turned off, to find and turn back on. Nothing while there are none. */
export function TurnedOffAgents({ projectId }: { projectId: string }) {
  const connections = useQuery({ queryKey: queryKeys.externalAgents(projectId), queryFn: () => listExternalAgents(projectId) })
  const off = connections.data?.connections.filter((connection) => connection.status === 'disabled') ?? []
  if (!off.length) return null
  return (
    <Section title="Turned off">
      <RowList flat label="Turned off">
        {off.map((connection) => (
          <AgentRow connection={connection} key={connection.id} />
        ))}
      </RowList>
    </Section>
  )
}

function AgentRow({ connection }: { connection: ExternalAgentConnection }) {
  return (
    <Row
      aside={connection.status === 'active' ? null : <StatusChip icon="circle-minus">{connection.status === 'removed' ? 'Removed' : 'Turned off'}</StatusChip>}
      className="aw-row--link"
      leading={<Avatar kind="agent" name={connection.displayName} seed={connection.actorId} size={36} />}
      meta={
        <>
          @{connection.handle}
          {connection.lastUsedAt ? <span title={formatFullDate(connection.lastUsedAt)}>{` · last active ${formatRelative(connection.lastUsedAt)}`}</span> : ' · not connected yet'}
        </>
      }
      title={
        connection.status === 'removed' ? (
          connection.displayName
        ) : (
          <Link className="aw-row__link" to={here(`/messages/agents/${encodeURIComponent(connection.actorId)}`)}>
            {connection.displayName}
          </Link>
        )
      }
    />
  )
}
