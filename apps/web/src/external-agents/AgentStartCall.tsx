import { useState, type FormEvent } from 'react'
import { useQuery } from '@tanstack/react-query'

import { toastError } from '../app/mutations'
import { useWorkspaceId } from '../app/workspace'
import { opQuery, useOp } from '../api/ops'
import type { ConnectionView } from '../api/generated/operations'
import { AgentWakeRules } from './AgentWakeRules'
import { AgentProjectSetup } from './AgentProjectSetup'
import {
  Banner,
  Button,
  Checkbox,
  ConfirmDialog,
  ErrorState,
  ListSkeleton,
  SegmentedControl,
  SelectField,
  TextArea,
  TextField,
  describeError,
  formatFullDate,
  formatRelative,
  showToast,
} from '../ui'
import '../styles/pages.css'

const DEFAULT_HEADER = 'Authorization'

/** "Name: value" lines as a map; null when a line isn't one. */
function parseHeaders(text: string): Record<string, string> | null {
  const headers: Record<string, string> = {}
  for (const line of text.split('\n')) {
    if (!line.trim()) continue
    const colon = line.indexOf(':')
    const name = line.slice(0, colon).trim()
    const value = line.slice(colon + 1).trim()
    if (colon < 1 || !name || !value) return null
    headers[name] = value
  }
  return headers
}

function headerLines(headers: Record<string, string> | undefined) {
  return Object.entries(headers ?? {})
    .map(([name, value]) => `${name}: ${value}`)
    .join('\n')
}

/**
 * The start call on one agent: an address the workspace calls, with a
 * secret in a header, when someone mentions the agent or needs its reply,
 * and, in a project that turns it on, when it is assigned a task. For an
 * agent that isn't running until it's called. Only someone who manages the
 * agent sees it.
 */
export function AgentStartCall({ accountId, name, projectId }: { accountId: string; name: string; projectId?: string }) {
  const workspaceId = useWorkspaceId() ?? undefined
  const list = useQuery({ ...opQuery('connection_list', { account: accountId }, { workspaceId }), retry: false })
  const [editing, setEditing] = useState(false)
  const [removing, setRemoving] = useState(false)
  const invalidates = ['connection_list' as const]
  const test = useOp('connection_test', {
    workspaceId,
    invalidates,
    onSuccess: () =>
      showToast({ tone: 'success', title: 'Test call sent', description: 'What the address answered shows here in a moment.' }),
  })
  const remove = useOp('connection_remove', {
    workspaceId,
    invalidates,
    onSuccess: () => {
      setRemoving(false)
      showToast({ title: `Start call for ${name} removed` })
    },
  })
  const headingId = `start-call-heading-${accountId}`

  const [selected, setSelected] = useState('')
  const [tab, setTab] = useState<'rules' | 'activity' | 'setup'>('rules')
  if (list.isError) return <ErrorState title="Couldn’t load start calls" error={list.error} onRetry={() => void list.refetch()} />
  if (!list.data) return <ListSkeleton rows={2} />
  const calls = list.data.connections.filter(
    (connection) =>
      connection.webhookShape === 'call' &&
      connection.webhookUrl &&
      (!projectId || connection.reachesAll || !workspaceId || connection.homeWorkspaceId === workspaceId),
  )
  const call = calls.find((item) => item.id === selected) ?? calls[0]
  const stopped = call ? call.state !== 'active' : false

  return (
    <div className="aw-agentcard__form">
      {projectId && call ? (
        <>
          {calls.length > 1 ? (
            <SelectField
              label="Start call"
              disabled={editing}
              value={call.id}
              onChange={(event) => setSelected(event.target.value)}
            >
              {calls.map((item) => (
                <option key={item.id} value={item.id}>
                  {item.name} · {item.webhookUrl}
                </option>
              ))}
            </SelectField>
          ) : null}
          <SegmentedControl
            label="Manage wakes"
            onChange={setTab}
            options={[
              { value: 'rules', label: 'Chat rules' },
              { value: 'activity', label: 'Activity' },
              { value: 'setup', label: 'Setup & tasks' },
            ]}
            value={tab}
          />
          {stopped ? <Banner tone="danger">Calls stopped. Review the address in Setup &amp; tasks.</Banner> : null}
          {call.madeThroughApp ? (
            <Banner tone="warning">This call also depends on the connected app’s current grant.</Banner>
          ) : null}
          <AgentWakeRules key={call.id} call={call} name={name} projectId={projectId} tab={tab} />
        </>
      ) : null}
      <div hidden={Boolean(call && projectId && tab !== 'setup')}>
        <section aria-labelledby={headingId} className="aw-webhook">
          <h3 className="aw-row__title" id={headingId}>
            Start call
          </h3>
          <p className="aw-quiet">
            Connect {name} to a routine that can receive a start call. It gets event IDs and reads the work with its own access.
            You choose chat rules and assigned tasks separately. A successful call only confirms delivery.
          </p>
          {editing ? (
            <StartCallForm accountId={accountId} projectId={projectId} call={call} onClose={() => setEditing(false)} />
          ) : call ? (
            <>
              <p className="aw-row__metaline aw-wrap">
                <code className="aw-inline-code">{call.webhookUrl}</code>
                <span title={call.lastDeliveredAt ? formatFullDate(call.lastDeliveredAt) : undefined}>
                  {call.lastDeliveredAt ? `Last called ${formatRelative(call.lastDeliveredAt)}` : 'Not called yet'}
                </span>
                {call.lastTest ? (
                  <span title={formatFullDate(call.lastTest.at)}>
                    {call.lastTest.ok
                      ? `Test answered ${call.lastTest.status ?? 'OK'}`
                      : `Test failed${call.lastTest.status ? ` (HTTP ${call.lastTest.status})` : ''}${call.lastTest.error ? `: ${call.lastTest.error}` : ''}`}
                  </span>
                ) : null}
              </p>
              {stopped ? (
                <Banner tone="danger">
                  {`Calls stopped${call.disabledReason ? `: ${call.disabledReason}` : ' after failing too often'}. Save the start call again to turn them back on.`}
                </Banner>
              ) : call.lastError ? (
                <Banner tone="danger">{`The last call failed: ${call.lastError}. It is tried again.`}</Banner>
              ) : null}
              <div className="aw-card__actions">
                <Button icon="pencil" onClick={() => setEditing(true)} size="sm">
                  Change
                </Button>
                <Button
                  busy={test.isPending}
                  onClick={() =>
                    test.mutate(
                      { connectionId: call.id },
                      { onError: (reason) => toastError('The test call wasn’t sent', reason) },
                    )
                  }
                  size="sm"
                  variant="ghost"
                >
                  Send a test call
                </Button>
                <Button onClick={() => setRemoving(true)} size="sm" variant="ghost">
                  Remove
                </Button>
              </div>
              <p className="aw-quiet">A test is a real call, so whatever the address starts, starts once.</p>
              {projectId ? (
                <AgentProjectSetup accountId={accountId} connectionId={call.id} name={name} projectId={projectId} />
              ) : null}
            </>
          ) : (
            <div className="aw-card__actions">
              <Button icon="plus" onClick={() => setEditing(true)} size="sm">
                Set up a start call
              </Button>
            </div>
          )}
          {call ? (
            <ConfirmDialog
              busy={remove.isPending}
              confirmLabel="Remove start call"
              onClose={() => setRemoving(false)}
              onConfirm={() =>
                remove.mutate(
                  { connectionId: call.id },
                  { onError: (reason) => toastError('The start call wasn’t removed', reason) },
                )
              }
              open={removing}
              title={`Remove the start call for ${name}?`}
            >
              Nothing calls the address after this, and the secret kept for it is deleted.
            </ConfirmDialog>
          ) : null}
        </section>
      </div>
    </div>
  )
}

function StartCallForm({
  accountId,
  call,
  onClose,
  projectId,
}: {
  accountId: string
  projectId?: string
  call: ConnectionView | undefined
  onClose: () => void
}) {
  const workspaceId = useWorkspaceId() ?? undefined
  const savedUrl = call?.webhookUrl ?? ''
  const savedHeader = call?.startCall?.authHeader ?? ''
  const [url, setUrl] = useState(savedUrl)
  const [secret, setSecret] = useState('')
  const [header, setHeader] = useState(savedHeader && savedHeader !== DEFAULT_HEADER.toLowerCase() ? savedHeader : DEFAULT_HEADER)
  const [others, setOthers] = useState(headerLines(call?.startCall?.headers))
  const [error, setError] = useState<string | null>(null)
  const done = () => {
    showToast({ tone: 'success', title: 'Start call saved' })
    onClose()
  }
  const create = useOp('connection_create', { workspaceId, invalidates: ['connection_list'], onSuccess: done })
  const update = useOp('connection_update', { workspaceId, invalidates: ['connection_list'], onSuccess: done })
  const busy = create.isPending || update.isPending
  const headers = parseHeaders(others)
  const moved = Boolean(call) && url.trim() !== savedUrl
  // A kept secret only ever goes to the address it was given for.
  const secretNeeded = !call || moved
  const [confirmed, setConfirmed] = useState(false)
  const ready =
    (!projectId || call || confirmed) &&
    Boolean(url.trim()) &&
    Boolean(header.trim()) &&
    (!secretNeeded || Boolean(secret.trim()))

  const submit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault()
    if (!ready || !headers) return
    setError(null)
    const onError = (reason: unknown) => setError(`The start call wasn’t saved. ${describeError(reason).message}`)
    const startCall = { authHeader: header.trim(), headers, ...(secret.trim() ? { secret: secret.trim() } : {}) }
    if (call) {
      update.mutate({ connectionId: call.id, expectedVersion: call.version, webhookUrl: url.trim(), startCall }, { onError })
    } else {
      create.mutate(
        {
          account: accountId,
          name: 'Start call',
          webhookUrl: url.trim(),
          webhookShape: 'call',
          startCall,
          ...(projectId
            ? {
                reachesAll: false,
                subscriptions: [
                  {
                    kinds: ['reply.requested', 'reply.followup'],
                    reasons: ['reply_required'],
                    spaceIds: [projectId],
                    includesDms: false,
                  },
                ],
              }
            : {}),
        },
        { onError },
      )
    }
  }

  return (
    <form className="aw-agentcard__form" onSubmit={submit}>
      <TextField
        disabled={busy}
        hint="A public https address that starts the agent when it is posted to."
        id={`start-call-url-${accountId}`}
        label="Address to call"
        onChange={(event) => setUrl(event.target.value)}
        placeholder="https://…"
        spellCheck={false}
        type="url"
        value={url}
      />
      <TextField
        autoComplete="off"
        disabled={busy}
        hint={
          secretNeeded
            ? moved
              ? 'A new address needs the secret again: the one we keep is only sent where it was given for.'
              : 'Kept encrypted and never shown again.'
            : 'Kept. Leave it empty to keep it, or enter a new one.'
        }
        id={`start-call-secret-${accountId}`}
        label="Secret"
        onChange={(event) => setSecret(event.target.value)}
        spellCheck={false}
        type="password"
        value={secret}
      />
      <TextField
        disabled={busy}
        hint="The header the secret is sent in. Under Authorization, a secret with no scheme goes as a Bearer token."
        id={`start-call-header-${accountId}`}
        label="Secret header"
        onChange={(event) => setHeader(event.target.value)}
        spellCheck={false}
        value={header}
      />
      <TextArea
        disabled={busy}
        error={headers ? undefined : 'Write each header as Name: value, one to a line.'}
        hint="Sent as written with every call, one Name: value to a line. Nothing secret here: these are shown again."
        id={`start-call-headers-${accountId}`}
        label="Other headers (optional)"
        onChange={(event) => setOthers(event.target.value)}
        rows={2}
        spellCheck={false}
        value={others}
      />
      {projectId && !call ? (
        <Checkbox
          checked={confirmed}
          label="Start with required replies in this project"
          description="Includes direct tags from anyone with access in current and future channels, subject to the account rule. No direct messages or assignments. Adjust chat rules after saving."
          onChange={setConfirmed}
        />
      ) : null}
      {error ? <Banner tone="danger">{error}</Banner> : null}
      <div className="aw-card__actions">
        <Button busy={busy} disabled={!ready || !headers} size="sm" type="submit" variant="primary">
          Save start call
        </Button>
        <Button disabled={busy} onClick={onClose} size="sm">
          Cancel
        </Button>
      </div>
    </form>
  )
}
