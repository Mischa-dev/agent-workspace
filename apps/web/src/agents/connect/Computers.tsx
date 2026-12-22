import { useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { Link } from 'react-router-dom'

import { opQuery, useOp } from '../../api/ops'
import { here } from '../../app/href'
import { useWorkspaceId } from '../../app/workspace'
import { useHomeExperience } from '../../experience/layout'
import { Banner, Button, ConfirmDialog, ErrorState, Icon, Row, RowList, Section, describeError, formatFullDate, formatRelative, showToast } from '../../ui'
import { LinkComputer } from './LinkComputer'
import { computersOf, type Computer } from './model'
import './connect.css'

/**
 * The computers people linked and the agents on each (AWD-351): which one
 * isn't in touch, and taking one off. Nothing at all until there is one.
 */
export function Computers({ titled = false }: { titled?: boolean }) {
  const workspaceId = useWorkspaceId() ?? undefined
  const shown = useHomeExperience().shows('workspace.computers')
  const [linking, setLinking] = useState(false)
  const [leaving, setLeaving] = useState<Computer | null>(null)
  const hosts = useQuery({ ...opQuery('host_list', {}, { workspaceId }), enabled: shown, refetchInterval: 30_000 })
  const unlink = useOp('host_unlink', {
    workspaceId,
    invalidates: ['host_list', 'agent_settings_get'],
    onSuccess: () => {
      showToast({ tone: 'success', title: `${leaving?.name ?? 'The computer'} unlinked` })
      setLeaving(null)
    },
  })
  if (!shown) return null
  if (hosts.isError) return <ErrorState error={hosts.error} onRetry={() => void hosts.refetch()} title="Your computers didn’t load" />
  const computers = computersOf(hosts.data?.hosts ?? [])
  if (!computers.length) return null
  const list = (
    <div className="aw-connect" data-part="computers">
      <RowList label="Linked computers">
        {computers.map((computer) => (
          <Row
            actions={
              computer.canManage ? (
                <Button onClick={() => setLeaving(computer)} size="sm" variant="ghost">
                  Unlink
                </Button>
              ) : null
            }
            key={computer.id}
            leading={
              <span className="aw-row__tile">
                <Icon name="terminal" size={16} />
              </span>
            }
            meta={
              computer.agents.length ? (
                <span className="aw-computer__agents">
                  {computer.agents.map((agent) => (
                    <Link className="aw-textlink" key={agent.accountId} to={here(`/messages/agents/${encodeURIComponent(agent.accountId)}`)}>
                      {agent.name ?? 'An agent'}
                    </Link>
                  ))}
                </span>
              ) : (
                'No agents on it yet'
              )
            }
            title={
              <span className="aw-row__titleline">
                {computer.name}
                {computer.inTouch ? null : (
                  <span className="aw-quiet" title={computer.lastSeenAt ? formatFullDate(computer.lastSeenAt) : undefined}>
                    {computer.lastSeenAt ? `not in touch, last seen ${formatRelative(computer.lastSeenAt)}` : 'not in touch'}
                  </span>
                )}
              </span>
            }
          />
        ))}
      </RowList>
      {linking ? <LinkComputer onLinked={() => setLinking(false)} /> : null}
      <div>
        <Button onClick={() => setLinking((open) => !open)} size="sm" variant="ghost">
          {linking ? 'Not now' : 'Link another computer'}
        </Button>
      </div>
      <ConfirmDialog
        busy={unlink.isPending}
        confirmLabel="Unlink"
        error={unlink.isError ? `It wasn’t unlinked. ${describeError(unlink.error).message}` : null}
        onClose={() => {
          setLeaving(null)
          unlink.reset()
        }}
        onConfirm={() => leaving && unlink.mutate({ hostId: leaving.id })}
        open={leaving !== null}
        title={`Unlink ${leaving?.name ?? 'this computer'}?`}
      >
        {leaving?.agents.length
          ? `${leaving.agents.map((agent) => agent.name ?? 'An agent').join(', ')} stop${leaving.agents.length === 1 ? 's' : ''} answering at once, until you run ${leaving.agents.length === 1 ? 'it' : 'them'} somewhere else. Nothing on the computer is deleted.`
          : 'Nothing on the computer is deleted.'}
      </ConfirmDialog>
      {hosts.isRefetchError ? <Banner tone="offline">This may be out of date.</Banner> : null}
    </div>
  )
  return titled ? <Section title="Your computers">{list}</Section> : list
}
