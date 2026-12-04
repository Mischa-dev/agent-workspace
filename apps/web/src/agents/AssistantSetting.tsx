import { useNavigate } from 'react-router-dom'

import { here } from '../app/href'
import { useWorkspace } from '../app/workspace'
import { can } from '../auth/can'
import { ButtonLink, Icon, Row, RowList, StatusChip } from '../ui'
import { useAssistant } from './assistant'
import { AssistantTurnOn } from './AssistantTurnOn'

/**
 * The assistant in the workspace model's settings: on, with where it works
 * and a way to it, or a one-step turn-on once the model is ready.
 */
export function AssistantSetting() {
  const navigate = useNavigate()
  const status = useAssistant()
  const canAddAgents = can(useWorkspace(), 'agents.create')
  if (!status.data) return null
  const assistant = status.data.assistant
  return (
    <div className="aw-subsection">
      <div>
        <h3 className="aw-subsection__title">Assistant</h3>
        <p className="aw-quiet">A teammate on this model: message it, mention it anywhere, or assign it a task.</p>
      </div>
      {assistant ? (
        <RowList label="Assistant">
          <Row
            actions={
              <ButtonLink size="sm" to={here('/assistant')} variant="ghost">
                Message
              </ButtonLink>
            }
            leading={
              <span className="aw-row__tile">
                <Icon name="bot" size={16} />
              </span>
            }
            meta={
              assistant.spaces.length
                ? `Works in ${assistant.spaces.map((space) => space.name).join(', ')}. Add or remove it in each project’s members.`
                : 'Works in the workspace only. Add it to a project from the project’s members to work there.'
            }
            title={
              <span className="aw-row__titleline">
                {assistant.name}
                {assistant.handle ? <span className="aw-quiet">@{assistant.handle}</span> : null}
                <StatusChip tone="success">On</StatusChip>
              </span>
            }
          />
        </RowList>
      ) : canAddAgents ? (
        <AssistantTurnOn onDone={() => navigate(here('/assistant'))} status={status.data} />
      ) : (
        <p className="aw-quiet">It isn’t on yet. Someone who can add agents to this workspace can turn it on.</p>
      )}
    </div>
  )
}
