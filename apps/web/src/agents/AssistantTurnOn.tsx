import { useState, type FormEvent } from 'react'
import { useMutation, useQueryClient } from '@tanstack/react-query'

import { queryKeys } from '../api/queryKeys'
import { useWorkspaceId } from '../app/workspace'
import { directQueryKey } from '../direct/api'
import { useProjects } from '../projects/hooks'
import { Banner, Button, Checkbox, describeError, showToast } from '../ui'
import { assistantKey, turnOnAssistant, type AssistantStatus } from './assistant'
import './agents.css'

/**
 * Turns the workspace's assistant on, in the projects picked here (each one
 * you manage, all picked to start): it reads and works only where it's a
 * member, like anyone.
 */
export function AssistantTurnOn({
  onDone,
  status,
}: {
  onDone: (accountId: string) => void
  status: AssistantStatus
}) {
  const workspaceId = useWorkspaceId()
  const queryClient = useQueryClient()
  const projects = useProjects()
  const places = (projects.data?.projects ?? []).filter(
    (project) => project.organizationId === workspaceId && !project.archivedAt && project.capabilities.manage,
  )
  // Every project starts picked; unticking one leaves it out.
  const [left, setLeft] = useState<ReadonlySet<string>>(new Set())
  const picked = places.filter((project) => !left.has(project.id)).map((project) => project.id)
  // One setup request for this form: trying again after an unclear answer
  // finds the assistant the first try made instead of adding another.
  const [requestId] = useState(() => crypto.randomUUID())
  const turnOn = useMutation({
    mutationFn: () => turnOnAssistant(status, workspaceId, picked, requestId),
    onSuccess: ({ accountId, missed }) => {
      if (missed.length) {
        const names = places.filter((project) => missed.includes(project.id)).map((project) => project.name)
        showToast({
          tone: 'danger',
          title: `The assistant is on, but wasn’t added to ${names.join(', ') || 'every project you picked'}`,
          description: 'Add it from each project’s members to work there.',
        })
      }
      void queryClient.invalidateQueries({ queryKey: assistantKey(workspaceId) })
      void queryClient.invalidateQueries({ queryKey: directQueryKey })
      void queryClient.invalidateQueries({ queryKey: queryKeys.projects })
      onDone(accountId)
    },
  })
  const submit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault()
    if (!turnOn.isPending) turnOn.mutate()
  }
  return (
    <form className="aw-assistant-on" onSubmit={submit}>
      <p className="aw-assistant-on__lead">
        It joins as a member, so it sees only the projects it’s in. Add it to more later from each project’s members.
      </p>
      {places.length ? (
        <fieldset className="aw-assistant-on__places">
          <legend className="aw-field__label">Works in</legend>
          {places.map((project) => (
            <Checkbox
              checked={!left.has(project.id)}
              key={project.id}
              label={project.name}
              onChange={(keep) => {
                setLeft((current) => {
                  const next = new Set(current)
                  if (keep) next.delete(project.id)
                  else next.add(project.id)
                  return next
                })
              }}
            />
          ))}
        </fieldset>
      ) : null}
      {turnOn.isError ? <Banner tone="danger">{describeError(turnOn.error).message}</Banner> : null}
      <div>
        <Button busy={turnOn.isPending} icon="bot" type="submit" variant="primary">
          Turn on the assistant
        </Button>
      </div>
    </form>
  )
}
