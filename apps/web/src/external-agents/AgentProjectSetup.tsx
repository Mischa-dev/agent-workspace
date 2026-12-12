import { useState, type FormEvent } from 'react'
import { useQuery } from '@tanstack/react-query'

import { toastError } from '../app/mutations'
import { useWorkspaceId } from '../app/workspace'
import { opQuery, useOp } from '../api/ops'
import type { SetupRepository } from '../api/generated/operations'
import { Banner, Button, ConfirmDialog, StatusChip, Switch, TextField, describeError, formatFullDate } from '../ui'

const ACCESS: Record<string, string> = { verified: 'works', refused: 'refused', not_tested: 'not tested' }

function repositoryLine(repository: SetupRepository) {
  const read = ACCESS[repository.read] ?? repository.read
  const write = ACCESS[repository.write] ?? repository.write
  return `read ${read}, write ${write}`
}

/**
 * One project's side of an agent's start call (AWD-284, AWD-285): whether
 * an assigned task here starts it, which repositories it should be able to
 * reach for this project's work, and whether all of that is ready. A
 * second project is set up the same way, from its own settings.
 */
export function AgentProjectSetup({
  accountId,
  connectionId,
  name,
  projectId,
}: {
  accountId: string
  connectionId: string
  name: string
  projectId: string
}) {
  const workspaceId = useWorkspaceId() ?? undefined
  const setup = useQuery({ ...opQuery('agent_setup_get', { account: accountId, space: projectId }, { workspaceId }), retry: false })
  const [editing, setEditing] = useState(false)
  const [stoppingEverywhere, setStoppingEverywhere] = useState(false)
  const invalidates = ['agent_setup_get' as const, 'connection_list' as const]
  const assignments = useOp('start_call_assignments_set', { workspaceId, invalidates })
  const headingId = `agent-setup-heading-${accountId}`

  if (!setup.data) return null
  const view = setup.data
  // The switch sets this start call; another of the account's may hear assigned tasks too.
  const call = view.wakes.calls.find((entry) => entry.connectionId === connectionId)
  const assigned = call?.assignments ?? false
  const everywhere = call?.assignmentsEverywhere ?? false
  const switchTo = (enabled: boolean) =>
    assignments.mutate(
      { connectionId, space: projectId, enabled },
      {
        onSuccess: () => setStoppingEverywhere(false),
        onError: (reason) => toastError(enabled ? 'Assigned tasks weren’t turned on' : 'Assigned tasks weren’t turned off', reason),
      },
    )

  return (
    <section aria-labelledby={headingId} className="aw-webhook">
      <h3 className="aw-row__title" id={headingId}>
        In this project
      </h3>
      <div className="aw-row__metaline">
        <StatusChip icon={view.ready ? 'circle-check' : 'circle-alert'} tone={view.ready ? 'success' : 'warning'}>
          {view.ready ? 'Ready' : 'Not ready'}
        </StatusChip>
      </div>
      {view.notReadyBecause.length ? (
        <ul className="aw-quiet">
          {view.notReadyBecause.map((why) => (
            <li key={why}>{why}</li>
          ))}
        </ul>
      ) : null}
      <Switch
        checked={assigned}
        description={
          everywhere
            ? `${name} is started for tasks assigned or handed to it in any project it is in, by a setting that names no project.`
            : assigned
              ? `A task assigned to ${name} in this project starts it, once per assignment.`
              : `Off by default: mentions and replies still start ${name}. This changes tasks in this project only.`
        }
        disabled={assignments.isPending || !call || (!view.member && !assigned)}
        label="Start it when it’s assigned a task here"
        onChange={(enabled) => {
          // That setting can't leave one project out: turning it off here turns it off everywhere.
          if (!enabled && everywhere) setStoppingEverywhere(true)
          else switchTo(enabled)
        }}
      />
      <ConfirmDialog
        busy={assignments.isPending}
        confirmLabel="Turn off everywhere"
        onClose={() => setStoppingEverywhere(false)}
        onConfirm={() => switchTo(false)}
        open={stoppingEverywhere}
        title={`Stop assigned tasks starting ${name} in every project?`}
      >
        Its start call hears assigned tasks by a setting that names no project, so this turns them off in every project it is
        in. Turn them back on project by project afterwards. Mentions and replies still start it.
      </ConfirmDialog>
      <div>
        <p className="aw-row__meta">Repositories for this project’s work</p>
        {view.repositories.length ? (
          <ul className="aw-quiet">
            {view.repositories.map((repository) => (
              <li key={repository.repository}>
                <code className="aw-inline-code">{repository.repository}</code>{' '}
                <span title={repository.reportedAt ? `Reported ${formatFullDate(repository.reportedAt)}` : `${name} hasn’t reported yet`}>
                  {repositoryLine(repository)}
                </span>
              </li>
            ))}
          </ul>
        ) : (
          <p className="aw-quiet">None named. {name} reports what it can reach for each repository named here.</p>
        )}
      </div>
      {editing ? (
        <RepositoriesForm accountId={accountId} name={name} onClose={() => setEditing(false)} projectId={projectId} repositories={view.repositories.map((repository) => repository.repository)} />
      ) : (
        <div className="aw-card__actions">
          <Button icon="pencil" onClick={() => setEditing(true)} size="sm">
            {view.repositories.length ? 'Change repositories' : 'Name repositories'}
          </Button>
        </div>
      )}
    </section>
  )
}

function RepositoriesForm({
  accountId,
  name,
  onClose,
  projectId,
  repositories,
}: {
  accountId: string
  name: string
  onClose: () => void
  projectId: string
  repositories: string[]
}) {
  const workspaceId = useWorkspaceId() ?? undefined
  const [text, setText] = useState(repositories.join(', '))
  const [error, setError] = useState<string | null>(null)
  const save = useOp('agent_setup_set', { workspaceId, invalidates: ['agent_setup_get'], onSuccess: onClose })
  const names = text
    .split(/[\s,]+/)
    .map((part) => part.trim())
    .filter(Boolean)

  const submit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault()
    setError(null)
    save.mutate(
      { account: accountId, space: projectId, repositories: names },
      { onError: (reason) => setError(`The repositories weren’t saved. ${describeError(reason).message}`) },
    )
  }

  return (
    <form className="aw-agentcard__form" onSubmit={submit}>
      <TextField
        disabled={save.isPending}
        hint={`owner/name, separated by commas. ${name} checks each and reports whether it can read and push.`}
        id={`agent-setup-repositories-${accountId}`}
        label="Repositories"
        onChange={(event) => setText(event.target.value)}
        placeholder="owner/name"
        spellCheck={false}
        value={text}
      />
      {error ? <Banner tone="danger">{error}</Banner> : null}
      <div className="aw-card__actions">
        <Button busy={save.isPending} disabled={names.length > 10} size="sm" type="submit" variant="primary">
          Save repositories
        </Button>
        <Button disabled={save.isPending} onClick={onClose} size="sm">
          Cancel
        </Button>
      </div>
    </form>
  )
}
