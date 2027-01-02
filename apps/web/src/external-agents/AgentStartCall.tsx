import { useState, type FormEvent } from 'react'
import { useQuery } from '@tanstack/react-query'

import { toastError } from '../app/mutations'
import { useWorkspaceId } from '../app/workspace'
import { opQuery, useOp } from '../api/ops'
import type { ConnectionView } from '../api/generated/operations'
import {
  Banner,
  Button,
  ConfirmDialog,
  ErrorState,
  ListSkeleton,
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
 * secret in a header, whenever the agent is asked for a reply or given a
 * task. For an agent that isn't running until it's called. The agent's own
 * settings (Speaks up, Who can ask) decide when it is asked; the call has
 * no rules of its own. Only someone who manages the agent sees it.
 */
export function AgentStartCall({ accountId, name }: { accountId: string; name: string }) {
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
  if (list.isError) return <ErrorState title="Couldn’t load start calls" error={list.error} onRetry={() => void list.refetch()} />
  if (!list.data) return <ListSkeleton rows={2} />
  const calls = list.data.connections.filter((connection) => connection.webhookShape === 'call' && connection.webhookUrl)
  const call = calls.find((item) => item.id === selected) ?? calls[0]
  const stopped = call ? call.state !== 'active' : false

  return (
    <div className="aw-agentcard__form">
      {calls.length > 1 ? (
        <SelectField label="Start call" disabled={editing} value={call?.id ?? ''} onChange={(event) => setSelected(event.target.value)}>
          {calls.map((item) => (
            <option key={item.id} value={item.id}>
              {item.name} · {item.webhookUrl}
            </option>
          ))}
        </SelectField>
      ) : null}
      {call?.madeThroughApp ? <Banner tone="warning">This call also depends on the connected app’s current grant.</Banner> : null}
      <div>
        <section aria-labelledby={headingId} className="aw-webhook">
          <h3 className="aw-row__title" id={headingId}>
            Start call
          </h3>
          <p className="aw-quiet">
            For an agent that only runs when called. The workspace calls this address whenever {name} is asked for a reply or
            given a task, with event IDs only; {name} reads the work with its own access. A call that answers only confirms
            delivery.
          </p>
          {editing ? (
            <StartCallForm accountId={accountId} call={call} onClose={() => setEditing(false)} />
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

/**
 * The address and secret of a start call. `plain` asks for those two only:
 * the step of setting up an app that says where it shows them.
 */
export function StartCallForm({
  accountId,
  call,
  onClose,
  onSaved,
  plain = false,
}: {
  accountId: string
  call: ConnectionView | undefined
  onClose?: () => void
  /** It was saved, said by whoever asked for it instead of a toast. */
  onSaved?: () => void
  plain?: boolean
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
    if (onSaved) onSaved()
    else showToast({ tone: 'success', title: 'Start call saved' })
    onClose?.()
  }
  const invalidates = ['connection_list' as const, 'agent_settings_get' as const, 'agent_connection_get' as const]
  const create = useOp('connection_create', { workspaceId, invalidates, onSuccess: done })
  const update = useOp('connection_update', { workspaceId, invalidates, onSuccess: done })
  const busy = create.isPending || update.isPending
  const headers = parseHeaders(others)
  const moved = Boolean(call) && url.trim() !== savedUrl
  // A kept secret only ever goes to the address it was given for.
  const secretNeeded = !call || moved
  const ready =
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
      {plain ? null : (
        <>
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
        </>
      )}
      {error ? <Banner tone="danger">{error}</Banner> : null}
      <div className="aw-card__actions">
        <Button busy={busy} disabled={!ready || !headers} size="sm" type="submit" variant="primary">
          Save start call
        </Button>
        {onClose ? (
          <Button disabled={busy} onClick={onClose} size="sm">
            Cancel
          </Button>
        ) : null}
      </div>
    </form>
  )
}
