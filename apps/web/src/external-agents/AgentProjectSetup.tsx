import { useState, type FormEvent } from 'react'
import { useQuery } from '@tanstack/react-query'

import { useWorkspaceId } from '../app/workspace'
import { opQuery, useOp } from '../api/ops'
import type { SetupRepository } from '../api/generated/operations'
import { Banner, Button, StatusChip, TextField, describeError, formatFullDate, showToast } from '../ui'

const ACCESS: Record<string, string> = { verified: 'works', refused: 'refused', not_tested: 'not tested' }

function repositoryLine(repository: SetupRepository) {
  const read = ACCESS[repository.read] ?? repository.read
  const write = ACCESS[repository.write] ?? repository.write
  return `read ${read}, write ${write}`
}

/**
 * One project's side of an agent's setup (AWD-285, AWD-338): which
 * repositories it should be able to reach for this project's work, whether
 * all of that is ready, and the prompt to save in whatever its start call
 * starts. A second project is set up the same way.
 */
export function AgentProjectSetup({ accountId, name, projectId, projectName }: { accountId: string; name: string; projectId: string; projectName: string }) {
  const workspaceId = useWorkspaceId() ?? undefined
  const setup = useQuery({ ...opQuery('agent_setup_get', { account: accountId, space: projectId }, { workspaceId }), retry: false })
  const [editing, setEditing] = useState(false)
  const [copied, setCopied] = useState(false)
  const headingId = `agent-setup-heading-${accountId}-${projectId}`

  if (!setup.data) return null
  const view = setup.data
  const copy = () => {
    void navigator.clipboard?.writeText(view.startPrompt).then(
      () => {
        setCopied(true)
        showToast({ tone: 'success', title: 'Prompt copied' })
      },
      () => showToast({ tone: 'danger', title: 'The prompt wasn’t copied', description: 'Select it and copy it instead.' }),
    )
  }

  return (
    <section aria-labelledby={headingId} className="aw-webhook">
      <div className="aw-row__metaline">
        <h3 className="aw-row__title" id={headingId}>
          {projectName}
        </h3>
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
      <details className="aw-agentpage__prompt">
        <summary>Prompt to save</summary>
        <p className="aw-quiet">
          Paste this as the saved prompt of whatever {name}’s start call starts. It is the same for every agent, written for this
          project; copy it again after changing the repositories.
        </p>
        <pre className="aw-agentpage__prompt-text">{view.startPrompt}</pre>
        <div className="aw-card__actions">
          <Button icon={copied ? 'check' : 'copy'} onClick={copy} size="sm">
            {copied ? 'Copied' : 'Copy prompt'}
          </Button>
        </div>
      </details>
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
