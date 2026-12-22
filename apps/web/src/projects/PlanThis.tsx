import { useState } from 'react'
import { useMutation, useQueryClient } from '@tanstack/react-query'
import { useNavigate } from 'react-router-dom'

import { queryKeys } from '../api/queryKeys'
import { here, spaceHref } from '../app/href'
import { useWorkspace } from '../app/workspace'
import { can } from '../auth/can'
import { Button, ButtonLink, SelectField, describeError } from '../ui'
import { askToPlan, usePlanners } from './planWith'
import './planThis.css'

/** In a project's chat before anyone has said anything: ask an agent to plan it with you. */
export function PlanThis({ projectId }: { projectId: string }) {
  const workspace = useWorkspace()
  const workspaceId = workspace?.id ?? ''
  const queryClient = useQueryClient()
  const navigate = useNavigate()
  const { loaded, planners, suggestedId } = usePlanners(workspaceId)
  const [picked, setPicked] = useState<string | null>(null)
  const [requestId] = useState(() => crypto.randomUUID())
  const account = picked ?? suggestedId
  const planner = planners.find((candidate) => candidate.id === account)
  const ask = useMutation({
    mutationFn: () => askToPlan({ workspaceId, projectId, account, requestId }),
    // It's asked in the project's first channel, which may not be this one: go where the answer comes.
    onSuccess: (chat) => {
      navigate(spaceHref(projectId, `/channels/${encodeURIComponent(chat)}`))
      return queryClient.invalidateQueries({ queryKey: queryKeys.project(projectId) })
    },
  })
  if (!loaded) return null
  if (!planner) {
    return can(workspace, 'agents.create') ? (
      <ButtonLink icon="bot" size="sm" to={here('/messages/agents?manage=1')}>
        Add an agent to plan it with
      </ButtonLink>
    ) : null
  }
  return (
    <div className="aw-plan" data-part="plan-this">
      {planners.length > 1 ? (
        <SelectField
          aria-label="Plan it with"
          compact
          disabled={ask.isPending}
          id="plan-this-with"
          onChange={(event) => setPicked(event.target.value)}
          value={account}
        >
          {planners.map((candidate) => (
            <option key={candidate.id} value={candidate.id}>
              {candidate.name}
            </option>
          ))}
        </SelectField>
      ) : null}
      <Button busy={ask.isPending} icon="bot" onClick={() => ask.mutate()} size="sm" variant="primary">
        {`Plan this with ${planner.name}`}
      </Button>
      {ask.isError ? (
        <p className="aw-plan__problem" role="alert">
          {`${planner.name} wasn’t asked. ${describeError(ask.error).message}`}
        </p>
      ) : null}
    </div>
  )
}
