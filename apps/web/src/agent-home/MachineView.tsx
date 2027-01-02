import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { useState } from 'react'

import { isApiError } from '../api/errors'
import { useWorkspaceId } from '../app/workspace'
import type { AgentHomeViewProps } from '../modules/define'
import {
  Banner,
  Button,
  ConfirmDialog,
  DetailList,
  EmptyState,
  ErrorState,
  ListSkeleton,
  PageHeader,
  Row,
  RowList,
  Section,
  StatusChip,
  describeError,
  formatRelative,
} from '../ui'
import {
  MACHINE_REFRESH_MS,
  STALE_AFTER_MS,
  forgetMachine,
  linkableUrl,
  listMachines,
  machineKeys,
  readReport,
  stateTone,
  uptimeText,
  type Machine,
} from './machines'
import './machines.css'

/**
 * Agent home › Machine: the machines an agent runs on, as the agent last
 * reported them (machine_report). Problems come first, then what it keeps
 * running, then its last changes with how to undo each. Any agent with a
 * machine can report one; an agent without shows how to start.
 */
export default function MachineView({ agentId }: AgentHomeViewProps) {
  const workspaceId = useWorkspaceId()
  const machines = useQuery({
    queryKey: machineKeys.list(agentId, workspaceId),
    queryFn: ({ signal }) => listMachines(agentId, workspaceId, signal),
    enabled: Boolean(workspaceId),
    refetchInterval: MACHINE_REFRESH_MS,
    // Someone who doesn't manage the agent is told not found; asking again won't change that.
    retry: (failures, error) => !notManaged(error) && failures < 2,
  })
  return (
    <div className="aw-machines">
      <PageHeader icon="terminal" title="Machine">
        Where this agent runs: what it keeps running there, what it changed and how to undo it, and what needs a look. The
        agent sends this itself every few minutes.
      </PageHeader>
      {machines.isPending ? (
        <ListSkeleton label="Loading machines" rows={3} />
      ) : machines.isError && notManaged(machines.error) ? (
        <EmptyState icon="lock" title="Only its managers see this">
          An agent’s machine report shows to the agent and the people who manage it. Ask one of them if you need to know how it
          runs.
        </EmptyState>
      ) : machines.isError ? (
        <ErrorState error={machines.error} onRetry={() => void machines.refetch()} title="The machine report didn’t load" />
      ) : machines.data.machines.length ? (
        machines.data.machines.map((machine) => <MachineCard agentId={agentId} key={machine.id} workspaceId={workspaceId} loadedAt={machines.dataUpdatedAt} machine={machine} />)
      ) : (
        <EmptyState icon="terminal" title="No machine reported yet">
          An agent that runs on a machine of its own can show it here by sending a machine report (the machine_report tool)
          every few minutes.
        </EmptyState>
      )}
    </div>
  )
}

/** machine_list answers not found to someone who can't manage the agent. */
function notManaged(error: unknown): boolean {
  return isApiError(error) && (error.code === 'not_found' || error.status === 404)
}

function MachineCard({
  agentId,
  loadedAt,
  machine,
  workspaceId,
}: {
  agentId: string
  loadedAt: number
  machine: Machine
  workspaceId: string | null | undefined
}) {
  const queryClient = useQueryClient()
  const [forgetting, setForgetting] = useState(false)
  const forget = useMutation({
    mutationFn: () => forgetMachine(agentId, machine.name, workspaceId),
    onSuccess: () => setForgetting(false),
    onSettled: () => queryClient.invalidateQueries({ queryKey: machineKeys.list(agentId, workspaceId) }),
  })
  const r = readReport(machine.report)
  const m = r.machine
  // Measured from when this view last asked, so it reads the same on every draw.
  const stale = loadedAt - Date.parse(machine.reportedAt) > STALE_AFTER_MS
  const memory = m.memory?.totalMb ? `${Math.round(((m.memory.totalMb - (m.memory.freeMb ?? 0)) / m.memory.totalMb) * 100)}% used of ${Math.round(m.memory.totalMb / 1024)} GB` : 'unknown'
  const running = r.processes.filter((p) => p.state === 'running').length
  return (
    <section aria-labelledby={`machine-${machine.id}`} className="aw-card aw-machine">
      <header className="aw-machine__head">
        <h2 id={`machine-${machine.id}`}>{machine.name}</h2>
        <StatusChip tone={stale ? 'warning' : r.problems.length ? 'danger' : 'success'}>
          {stale ? 'Not reporting' : r.problems.length ? `${r.problems.length} to look at` : 'Healthy'}
        </StatusChip>
        <span className="aw-machine__when">Reported {formatRelative(machine.reportedAt)}</span>
        <Button icon="trash" onClick={() => setForgetting(true)} size="sm" variant="ghost">
          Forget
        </Button>
      </header>
      {stale ? (
        <Banner tone="warning">The agent hasn’t sent a report for a while, so this may be out of date. It may be stopped, or its machine off.</Banner>
      ) : null}
      {r.problems.length ? (
        <Section id={`machine-${machine.id}-problems`} title="Needs a look">
          <ul className="aw-machine__problems">
            {r.problems.map((problem, index) => (
              <li key={index}>{problem}</li>
            ))}
          </ul>
        </Section>
      ) : null}
      <DetailList
        items={[
          { label: 'System', value: [m.os, m.arch, m.cpus ? `${m.cpus} cores` : null].filter(Boolean).join(', ') || 'unknown' },
          { label: 'Up for', value: uptimeText(m.uptimeSeconds) },
          { label: 'Load', value: m.load?.length ? m.load.join(' · ') : 'unknown' },
          { label: 'Memory', value: memory },
          ...(m.disks ?? []).map((disk) => ({ label: `Disk ${disk.path}`, value: `${disk.freeGb} GB free of ${disk.totalGb} GB` })),
          { label: 'Running', value: `${running} kept by the agent${r.ports.length ? `, ${r.ports.length} listening ${r.ports.length === 1 ? 'port' : 'ports'}` : ''}` },
        ]}
      />
      {r.processes.length || r.services.length ? (
        <Section id={`machine-${machine.id}-running`} title="What it keeps running">
          <RowList label="Processes and services">
            {r.services.map((service) => (
              <Row
                aside={<StatusChip tone={stateTone(service.state)}>{service.state ?? 'unknown'}</StatusChip>}
                key={`s-${service.name}`}
                meta={[`service${service.manager ? `, ${service.manager}` : ''}`, service.about].filter(Boolean).join(' · ')}
                title={service.name}
              >
                {service.command ? <code className="aw-machine__code">{service.command}</code> : null}
              </Row>
            ))}
            {r.processes
              .filter((p) => p.role !== 'service')
              .map((process) => (
                <Row
                  aside={<StatusChip tone={stateTone(process.state)}>{process.state ?? 'unknown'}</StatusChip>}
                  key={`p-${process.name}`}
                  meta={[process.role && process.role !== 'process' ? process.role : null, process.since ? `since ${formatRelative(process.since)}` : null, process.restarts ? `${process.restarts} ${process.restarts === 1 ? 'restart' : 'restarts'}` : null, process.why].filter(Boolean).join(' · ')}
                  title={process.name}
                >
                  {process.command ? <code className="aw-machine__code">{process.command}</code> : null}
                </Row>
              ))}
          </RowList>
        </Section>
      ) : null}
      {r.deploys.length || r.tunnels.length ? (
        <Section id={`machine-${machine.id}-public`} title="Deployed and reachable">
          <RowList label="Deploys and tunnels">
            {r.deploys.map((deploy) => (
              <Row
                aside={<StatusChip tone={deploy.lastFailed ? 'warning' : 'success'}>{deploy.lastFailed ? 'Last deploy failed' : 'Live'}</StatusChip>}
                key={`d-${deploy.name}`}
                meta={`release ${deploy.live ?? 'none'}${deploy.releases ? ` · ${deploy.releases} kept for rollback` : ''}`}
                title={deploy.name}
              />
            ))}
            {r.tunnels.map((tunnel) => (
              <Row
                aside={<StatusChip tone={stateTone(tunnel.state)}>{tunnel.state ?? 'unknown'}</StatusChip>}
                key={`t-${tunnel.name}`}
                meta={`port ${tunnel.port ?? '?'}${tunnel.via ? ` through ${tunnel.via}` : ''}`}
                title={
                  linkableUrl(tunnel.url) ? (
                    <a href={tunnel.url} rel="noreferrer" target="_blank">
                      {tunnel.url}
                    </a>
                  ) : (
                    tunnel.url ?? `${tunnel.name} (no address yet)`
                  )
                }
              />
            ))}
          </RowList>
        </Section>
      ) : null}
      {r.jobs.length ? (
        <Section id={`machine-${machine.id}-jobs`} title="Work in progress">
          <RowList label="Open jobs">
            {r.jobs.map((job) => (
              <Row key={`${job.repo}/${job.job}`} meta={[job.branch, job.since ? `opened ${formatRelative(job.since)}` : null].filter(Boolean).join(' · ')} title={`${job.repo} / ${job.job}`} />
            ))}
          </RowList>
        </Section>
      ) : null}
      {r.changes.length ? (
        <Section description="Each change it made to this machine, with how to reverse it. Ask the agent to undo one by its number." id={`machine-${machine.id}-changes`} title="Recent changes">
          <RowList label="Changes">
            {r.changes.map((change) => (
              <Row
                aside={change.undone ? <StatusChip>Undone</StatusChip> : null}
                key={String(change.id)}
                meta={[`#${change.id}`, change.kind, change.at ? formatRelative(change.at) : null].filter(Boolean).join(' · ')}
                title={change.what}
              >
                {change.undo?.length ? <p className="aw-machine__undo">Undo: {change.undo.join('; ')}</p> : <p className="aw-machine__undo">Nothing to undo.</p>}
              </Row>
            ))}
          </RowList>
        </Section>
      ) : null}
      {r.ports.length ? (
        <Section id={`machine-${machine.id}-ports`} title="Listening ports">
          <p className="aw-machine__ports">{r.ports.map((port) => `${port.port}${port.program ? ` ${port.program}` : ''}`).join(' · ')}</p>
        </Section>
      ) : null}
      <ConfirmDialog
        busy={forget.isPending}
        confirmLabel="Forget"
        error={forget.isError ? describeError(forget.error).message : undefined}
        onClose={() => setForgetting(false)}
        onConfirm={() => forget.mutate()}
        open={forgetting}
        title={`Forget ${machine.name}?`}
      >
        It leaves this view until the agent reports it again. Nothing on the machine changes.
      </ConfirmDialog>
    </section>
  )
}
