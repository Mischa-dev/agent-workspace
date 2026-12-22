import { useQuery } from '@tanstack/react-query'

import { opQuery } from '../../api/ops'
import { useWorkspaceId } from '../../app/workspace'
import { formatFullDate, formatRelative } from '../../ui'
import { Answered, ControlPart } from './ControlPart'
import { changeWords } from './model'
import './controls.css'

/** What was changed about an agent, by whom and when (AWD-324). Only for whoever manages it. */
export function AgentHistory({ accountId }: { accountId: string }) {
  return (
    <ControlPart id="history" title="What was changed">
      {() => <Changes accountId={accountId} />}
    </ControlPart>
  )
}

function Changes({ accountId }: { accountId: string }) {
  const workspaceId = useWorkspaceId() ?? undefined
  const history = useQuery(opQuery('agent_history_list', { agent: accountId }, { workspaceId }))
  return (
    <Answered asked={history} label="Loading what was changed">
      {({ changes }) => {
        const told = changes.flatMap((change) => {
          const words = changeWords(change)
          return words ? [{ ...change, words }] : []
        })
        if (!told.length) return <p className="aw-quiet">Nothing has been changed yet.</p>
        return (
          <ul aria-label="What was changed" className="aw-changes">
            {told.map((change) => (
              <li key={change.id}>
                <span>{change.words}</span>
                <span className="aw-quiet" title={formatFullDate(change.at)}>
                  {[change.byName, formatRelative(change.at)].filter(Boolean).join(' · ')}
                </span>
              </li>
            ))}
          </ul>
        )
      }}
    </Answered>
  )
}
