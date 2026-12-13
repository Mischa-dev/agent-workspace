import { useQuery } from '@tanstack/react-query'

import { callOp } from '../api/ops'
import { queryKeys } from '../api/queryKeys'
import { Icon, Row, RowList, Section, StatusChip } from '../ui'
import { claimStep, deliveryStep, outcomeStep, type Step } from './wakeSteps'
import './taskWakes.css'
import { formatFullDate, formatRelative } from '../ui/time'

function Chip({ step }: { step: Step }) {
  return (
    <span title={step.title}>
      <StatusChip tone={step.tone}>{step.label}</StatusChip>
    </span>
  )
}

const SETTLED = new Set(['accepted', 'failed', 'skipped'])

/** A wake still being sent: its address hasn't answered for good yet. */
function onItsWay(wake: { delivery: { expected: boolean; state?: string | null } }) {
  return wake.delivery.expected && !SETTLED.has(wake.delivery.state ?? '')
}

/**
 * Who this task woke, and what came of it (AWD-283): whether the wake
 * reached them, whether a claim took it, and whether they left a result or
 * a blocker. Shows nothing until the task has woken someone.
 */
export function TaskWakes({ projectId, taskId }: { projectId: string; taskId: string }) {
  const query = useQuery({
    queryKey: queryKeys.workItemWakes(projectId, taskId),
    queryFn: () => callOp('task_wake_list', { taskId }),
    // How a delivery went is no task change, so nothing announces it: look again while one is on its way.
    refetchInterval: (current) => ((current.state.data?.wakes ?? []).some(onItsWay) ? 15_000 : false),
  })
  const wakes = query.data?.wakes ?? []
  if (wakes.length === 0) return null
  return (
    <Section id={`task-wakes-${taskId}`} title="Wake-ups">
      <RowList label="Wake-ups">
        {wakes.map((wake) => {
          const outcome = outcomeStep(wake)
          const why = wake.kind === 'delegated' ? 'Delegated' : 'Assigned'
          return (
            <Row
              className="aw-taskwakes__row"
              key={`${wake.eventId}:${wake.account.id}`}
              leading={<Icon name="activity" size={16} />}
              meta={
                <span className="aw-taskwakes__meta">
                  {wake.askedBy ? `${why} by ${wake.askedBy.name}` : why}{' '}
                  <time dateTime={wake.at} title={formatFullDate(wake.at)}>
                    {formatRelative(wake.at)}
                  </time>
                </span>
              }
              title={wake.account.name}
            >
              <span className="aw-taskwakes__steps">
                <Chip step={deliveryStep(wake)} />
                <Chip step={claimStep(wake)} />
                {outcome ? <Chip step={outcome} /> : null}
              </span>
            </Row>
          )
        })}
      </RowList>
    </Section>
  )
}
