import { useState, type FormEvent } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { useNavigate } from 'react-router-dom'

import { opQuery, useOp } from '../api/ops'
import { queryKeys } from '../api/queryKeys'
import { here } from '../app/href'
import { toastError } from '../app/mutations'
import { useWorkspaceId } from '../app/workspace'
import { useHomeExperience } from '../experience/layout'
import { OneTimeValue } from '../settings/OneTimeValue'
import {
  Banner,
  Button,
  ConfirmDialog,
  ErrorState,
  Icon,
  ListSkeleton,
  SelectField,
  TextField,
  describeError,
  formatFullDate,
  formatRelative,
  formatShortDate,
  showToast,
} from '../ui'
import { AgentBudgets } from './AgentBudgets'
import { AgentScopeDialog } from './AgentScopeDialog'
import { AgentStartCall } from './AgentStartCall'
import { WorkOsAgentSettings } from './WorkOsAgentSettings'
import {
  listExternalAgents,
  removeExternalAgent,
  rotateExternalAgentCredential,
  setExternalAgentWebhook,
  testExternalAgentWebhook,
  updateExternalAgent,
  type ExternalAgentConnection,
  type ExternalAgentRole,
  type ExternalAgentScope,
  type OneTimeCredential,
} from './api'
import '../styles/pages.css'

const memberScopes: ExternalAgentScope[] = ['read', 'write', 'events', 'worker_request']
const viewerScopes: ExternalAgentScope[] = ['read', 'events']

const SCOPE_LABELS: Record<ExternalAgentScope, string> = {
  read: 'Read conversations',
  write: 'Post messages',
  events: 'Receive live events',
  worker_request: 'Ask for runs',
}

/**
 * The parts of an agent's sign-in only some people need: what it may do
 * with it, how it is woken by hand, its token, spending, and turning it off
 * or removing it. One place, on the agent's own page (AWD-351).
 */
export function AgentAccess({ accountId, connectionId, name, spaceId }: { accountId: string; connectionId: string; name: string; spaceId: string }) {
  const connections = useQuery({ queryKey: queryKeys.externalAgents(spaceId), queryFn: () => listExternalAgents(spaceId) })
  const experience = useHomeExperience()
  const [scoping, setScoping] = useState(false)
  const [secret, setSecret] = useState<string | null>(null)
  if (connections.isError) return <ErrorState error={connections.error} onRetry={() => void connections.refetch()} title="Its sign-in didn’t load" />
  if (!connections.data) return <ListSkeleton label="Loading its sign-in" rows={2} />
  const connection = connections.data.connections.find((candidate) => candidate.id === connectionId)
  if (!connection) return <p className="aw-quiet">Its sign-in is kept in a project you don’t manage.</p>
  const active = connection.status === 'active'
  return (
    <div className="aw-agentcard__edit" data-part="agent-access">
      {secret ? (
        <OneTimeValue copyLabel="Copy secret" onDone={() => setSecret(null)} title={`Signing secret for ${name}`} value={secret}>
          Give it to the runner now so it can check each wakeup. It can’t be shown again after you close this.
        </OneTimeValue>
      ) : null}
      {active ? (
        <>
          <AgentEditForm connection={connection} key={connection.version} onSecret={setSecret} projectId={spaceId} />
          {experience.shows('workspace.start_calls') ? (
            <section aria-label="Start calls" className="aw-webhook">
              <h3 className="aw-row__title">Start calls</h3>
              <p className="aw-quiet">For an agent that only runs when it’s called: the address called whenever {name} is asked or given a task.</p>
              <AgentStartCall accountId={accountId} name={name} />
            </section>
          ) : null}
          <WorkOsAgentSettings connection={connection} />
          {experience.shows('workspace.budgets') ? <AgentBudgets accountId={accountId} name={name} /> : null}
        </>
      ) : null}
      <SignIn connection={connection} name={name} onReach={() => setScoping(true)} spaceId={spaceId} />
      {scoping ? <AgentScopeDialog accountId={accountId} name={name} onClose={() => setScoping(false)} /> : null}
    </div>
  )
}

/** Its token, pausing it, turning it off and removing it. */
function SignIn({ connection, name, onReach, spaceId }: { connection: ExternalAgentConnection; name: string; onReach: () => void; spaceId: string }) {
  const workspaceId = useWorkspaceId() ?? undefined
  const queryClient = useQueryClient()
  const navigate = useNavigate()
  const [confirming, setConfirming] = useState<'rotate' | 'remove' | null>(null)
  const [credential, setCredential] = useState<OneTimeCredential | null>(null)
  const active = connection.status === 'active'
  const refresh = async () => {
    await queryClient.invalidateQueries({ queryKey: queryKeys.externalAgents(spaceId) })
    await queryClient.invalidateQueries({ queryKey: opQuery('agent_settings_get', { agent: connection.actorId }, { workspaceId }).queryKey })
  }
  const statuses = useQuery({ ...opQuery('status_list', { accounts: [connection.actorId] }, { workspaceId }), enabled: active })
  const paused = statuses.data?.statuses.some((status) => status.state === 'paused') ?? false
  const pause = useOp('agent_pause', {
    workspaceId,
    invalidates: ['status_list', 'agent_settings_get'],
    onSuccess: () => showToast({ title: `${name} paused`, description: 'It’s asked nothing new and its changes do nothing until you resume it.' }),
  })
  const resume = useOp('agent_resume', {
    workspaceId,
    invalidates: ['status_list', 'agent_settings_get'],
    onSuccess: () => showToast({ title: `${name} resumed`, description: 'What it missed arrives now, in order.' }),
  })
  const enable = useMutation({
    mutationFn: (enabled: boolean) => updateExternalAgent(spaceId, connection.id, { expectedVersion: connection.version, enabled }),
    onSuccess: (_result, enabled) => showToast({ title: enabled ? `${name} turned back on` : `${name} turned off` }),
    onError: (reason, enabled) => toastError(enabled ? `${name} wasn’t turned back on` : `${name} wasn’t turned off`, reason),
    onSettled: refresh,
  })
  const confirmed = useMutation({
    mutationFn: async (kind: 'rotate' | 'remove') =>
      kind === 'rotate'
        ? (await rotateExternalAgentCredential(spaceId, connection.id, connection.version)).oneTimeCredential
        : removeExternalAgent(spaceId, connection.id, connection.version).then(() => null),
    onSuccess: async (made, kind) => {
      setConfirming(null)
      setCredential(made)
      await refresh()
      if (kind !== 'remove') return
      showToast({ title: `${name} removed` })
      void navigate(here('/messages/agents'))
    },
  })
  const busy = pause.isPending || resume.isPending || enable.isPending || confirmed.isPending
  return (
    <>
      {credential ? (
        <OneTimeValue copyLabel="Copy token" onDone={() => setCredential(null)} title={`New token for ${name}`} value={credential.token}>
          Copy it into the agent’s secret file now. It works until{' '}
          <span title={formatFullDate(credential.expiresAt)}>{formatShortDate(credential.expiresAt)}</span> and can’t be shown again after you close
          this.
        </OneTimeValue>
      ) : null}
      <div className="aw-card__actions">
        <Button icon="shield-check" onClick={onReach} size="sm" variant="ghost">
          What it can reach
        </Button>
        {active ? (
          <>
            <Button disabled={busy} icon="key" onClick={() => setConfirming('rotate')} size="sm" variant="ghost">
              New token
            </Button>
            <Button
              busy={pause.isPending || resume.isPending}
              disabled={busy}
              icon={paused ? 'play' : 'stop'}
              onClick={() =>
                (paused ? resume : pause).mutate(
                  { account: connection.actorId },
                  { onError: (reason) => toastError(paused ? `${name} wasn’t resumed` : `${name} wasn’t paused`, reason) },
                )
              }
              size="sm"
              variant="ghost"
            >
              {paused ? 'Resume' : 'Pause'}
            </Button>
          </>
        ) : null}
        <Button busy={enable.isPending} disabled={busy} icon={active ? 'circle-minus' : 'circle-check'} onClick={() => enable.mutate(!active)} size="sm" variant="ghost">
          {active ? 'Turn off' : 'Turn back on'}
        </Button>
        <Button disabled={busy} icon="trash" onClick={() => setConfirming('remove')} size="sm" variant="ghost">
          Remove
        </Button>
      </div>
      <ConfirmDialog
        busy={confirmed.isPending}
        confirmLabel={confirming === 'rotate' ? 'Make a new token' : 'Remove'}
        error={
          confirmed.isError
            ? `${confirming === 'remove' ? 'It wasn’t removed.' : 'No new token was made.'} ${describeError(confirmed.error).message}`
            : null
        }
        onClose={() => {
          setConfirming(null)
          confirmed.reset()
        }}
        onConfirm={() => confirming && confirmed.mutate(confirming)}
        open={confirming !== null}
        title={confirming === 'rotate' ? `Make a new token for ${name}?` : `Remove ${name}?`}
        tone={confirming === 'remove' ? 'danger' : 'primary'}
      >
        {confirming === 'rotate'
          ? `${name} stops working until you give it the new one. The old token stops working right away.`
          : 'Its token stops working and it can’t connect here again. What it already posted stays.'}
      </ConfirmDialog>
    </>
  )
}

function RoleOptions() {
  return (
    <>
      <option value="member">Reads and posts</option>
      <option value="viewer">Reads only</option>
    </>
  )
}

function ScopeFields({
  disabled,
  onChange,
  role,
  scopes,
}: {
  disabled: boolean
  onChange: (scopes: ExternalAgentScope[]) => void
  role: ExternalAgentRole
  scopes: ExternalAgentScope[]
}) {
  const allowed = role === 'viewer' ? viewerScopes : memberScopes
  return (
    <fieldset className="aw-scopes">
      <legend className="aw-scopes__legend">What it can do</legend>
      {allowed.map((scope) => (
        <label className="aw-scope" key={scope}>
          <input
            checked={scopes.includes(scope)}
            disabled={disabled || scope === 'read'}
            onChange={(event) =>
              onChange(event.target.checked ? [...scopes, scope] : scopes.filter((candidate) => candidate !== scope))
            }
            type="checkbox"
          />
          <span className="aw-scope__box" aria-hidden="true">
            <Icon name="check" size={12} />
          </span>
          {SCOPE_LABELS[scope]}
        </label>
      ))}
    </fieldset>
  )
}

/** Access, what it can do and where wakeups go, saved together. */
function AgentEditForm({
  connection,
  onSecret,
  projectId,
}: {
  connection: ExternalAgentConnection
  onSecret: (secret: string | null) => void
  projectId: string
}) {
  const queryClient = useQueryClient()
  const [role, setRole] = useState<ExternalAgentRole>(connection.role)
  const [scopes, setScopes] = useState<ExternalAgentScope[]>(connection.scopes)
  const [url, setUrl] = useState(connection.webhookUrl ?? '')
  const [test, setTest] = useState<{ tone: 'success' | 'danger'; text: string } | null>(null)
  const savedUrl = connection.webhookUrl ?? ''
  const roleChanged = role !== connection.role
  const scopesChanged = scopes.length !== connection.scopes.length || scopes.some((scope) => !connection.scopes.includes(scope))
  const urlChanged = url.trim() !== savedUrl
  const dirty = roleChanged || scopesChanged || urlChanged
  const refresh = () => queryClient.invalidateQueries({ queryKey: queryKeys.externalAgents(projectId) })

  const save = useMutation({
    mutationFn: async () => {
      let secret: string | null = null
      if (roleChanged || scopesChanged) {
        await updateExternalAgent(projectId, connection.id, {
          expectedVersion: connection.version,
          ...(roleChanged ? { role } : {}),
          ...(scopesChanged ? { scopes } : {}),
        })
      }
      if (urlChanged) {
        const result = await setExternalAgentWebhook(projectId, connection.id, url.trim() || null)
        secret = result.webhookSecret
      }
      return secret
    },
    onSuccess: (secret) => {
      showToast({ tone: 'success', title: 'Changes saved' })
      if (secret) onSecret(secret)
    },
    onSettled: refresh,
  })
  const sendTest = useMutation({
    mutationFn: () => testExternalAgentWebhook(projectId, connection.id),
    onMutate: () => setTest(null),
    onSuccess: (result) =>
      setTest(
        result.ok
          ? { tone: 'success', text: `The runner answered ${result.status ?? 'OK'} in ${result.elapsedMs} ms.` }
          : { tone: 'danger', text: `The test wakeup didn’t get through: ${result.error ?? 'no answer'}.` },
      ),
    onError: (reason) => setTest({ tone: 'danger', text: `The test wakeup wasn’t sent. ${describeError(reason).message}` }),
  })
  const changeRole = (next: ExternalAgentRole) => {
    setRole(next)
    setScopes(next === 'viewer' ? viewerScopes : next === connection.role ? connection.scopes : memberScopes)
  }
  const submit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault()
    if (dirty) save.mutate()
  }
  const busy = save.isPending
  return (
    <form className="aw-agentcard__form" onSubmit={submit}>
      <SelectField
        disabled={busy}
        id={`agent-role-${connection.id}`}
        label="Access"
        onChange={(event) => changeRole(event.target.value as ExternalAgentRole)}
        value={role}
      >
        <RoleOptions />
      </SelectField>
      <ScopeFields disabled={busy} onChange={setScopes} role={role} scopes={scopes} />
      <div className="aw-webhook">
        <TextField
          disabled={busy}
          hint={
            connection.lastWakeupAt ? (
              <>
                <span title={formatFullDate(connection.lastWakeupAt)}>Last wakeup {formatRelative(connection.lastWakeupAt)}</span>
                {connection.lastWakeupError ? `, which failed: ${connection.lastWakeupError}` : ''}. Leave it empty to stop wakeups.
              </>
            ) : (
              'We call this when someone asks the agent for a reply, follows up, or stops it. Leave it empty for agents that check in on a schedule.'
            )
          }
          id={`webhook-${connection.id}`}
          label="Wakeup webhook (optional)"
          onChange={(event) => setUrl(event.target.value)}
          placeholder="https://…"
          spellCheck={false}
          type="url"
          value={url}
        />
        {test ? <Banner tone={test.tone}>{test.text}</Banner> : null}
      </div>
      {save.isError ? <Banner tone="danger">{`Your changes weren’t saved. ${describeError(save.error).message}`}</Banner> : null}
      <div className="aw-card__actions">
        <Button busy={busy} disabled={!dirty} type="submit">
          Save changes
        </Button>
        {connection.webhookUrl ? (
          <Button busy={sendTest.isPending} disabled={busy || urlChanged} onClick={() => sendTest.mutate()} variant="ghost">
            Send a test wakeup
          </Button>
        ) : null}
      </div>
    </form>
  )
}
