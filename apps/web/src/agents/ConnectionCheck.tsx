import { useQuery } from '@tanstack/react-query'

import { here } from '../app/href'
import { useWorkspaceId } from '../app/workspace'
import { opQuery, type OpOutput } from '../api/ops'
import { Button, ButtonLink, Icon, type IconName } from '../ui'
import './agents.css'

type View = OpOutput<'agent_connection_get'>
type Check = View['checks'][number]

const MARKS: Record<Check['state'], { icon: IconName; word: string }> = {
  ok: { icon: 'circle-check', word: 'Done' },
  waiting: { icon: 'clock', word: 'Waiting' },
  problem: { icon: 'circle-alert', word: 'Needs fixing' },
}

/**
 * The steps between an agent and its first answer, watched live: what's
 * done, what it's waiting for, and what to do about whatever stopped it.
 * Only its owner and managers may read it; for anyone else this is nothing.
 */
export function ConnectionCheck({
  accountId,
  name,
  onNewSetupMessage,
}: {
  accountId: string
  name: string
  /** Makes a new setup message where one can be shown; otherwise the agent's settings do. */
  onNewSetupMessage?: () => void
}) {
  const workspaceId = useWorkspaceId() ?? undefined
  const check = useQuery({
    ...opQuery('agent_connection_get', { agent: accountId }, { workspaceId }),
    refetchInterval: (query) => (query.state.status === 'error' ? false : query.state.data?.state === 'ok' ? 30_000 : 4_000),
    retry: false,
  })
  if (!check.data) return null
  return (
    <ul aria-label={`${name}’s connection`} aria-live="polite" className="aw-connection" data-part="connection-check">
      {check.data.checks.map((step) => (
        <li className="aw-connection__step" data-state={step.state} key={step.id}>
          <Icon name={MARKS[step.state].icon} size={18} />
          <span className="aw-connection__words">
            <span className="aw-sr-only">{MARKS[step.state].word}: </span>
            <span className="aw-connection__says">{step.says}</span>
            {step.fix ? <span className="aw-connection__fix">{step.fix}</span> : null}
          </span>
          <Fix accountId={accountId} onNewSetupMessage={onNewSetupMessage} step={step} />
        </li>
      ))}
    </ul>
  )
}

function Fix({ accountId, onNewSetupMessage, step }: { accountId: string; onNewSetupMessage?: () => void; step: Check }) {
  if (!step.remedy) return null
  if (step.remedy === 'new_setup_message' && onNewSetupMessage) {
    return (
      <Button onClick={onNewSetupMessage} size="sm">
        New setup message
      </Button>
    )
  }
  return (
    <ButtonLink size="sm" to={here(step.remedy === 'settings' ? `/messages/agents/${encodeURIComponent(accountId)}` : '/messages/agents?manage=1')}>
      {step.remedy === 'turn_on' ? 'Turn it on' : step.remedy === 'settings' ? 'Open settings' : 'Set it up again'}
    </ButtonLink>
  )
}
