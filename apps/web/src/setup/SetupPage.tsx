import { useEffect, useRef, useState, type FormEvent } from 'react'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Navigate } from 'react-router-dom'

import { isApiError } from '../api/errors'
import { AuthLayout } from '../auth/AuthLayout'
import { installAuthenticatedSession, isAuthenticatedSession } from '../auth/session'
import { here } from '../app/href'
import { formatBytes } from '../files/model'
import { StepPath } from '../onboarding/StepPath'
import { Banner, Button, SelectField, TextField } from '../ui'
import { setUp, setupKeys, setupStatus, uploadArchive, type SetupShape } from './api'
import { takeCodeFromLink } from './link'
import '../auth/auth.css'

// First run in the browser (H1.14): the setup code from the server's data
// folder and the first account, which is step one of three: your name, your
// first agent, say hi (onboarding/). What most people never change waits
// behind "More choices": what the workspace is for, or an archive from
// another server instead of a new one. The server checks everything; this
// page only asks.

type Way = 'new' | 'import'

const describe = (reason: unknown, fallback: string) => {
  if (isApiError(reason) && reason.code === 'rate_limited') return 'Too many attempts. Wait a moment, then try again.'
  return isApiError(reason) ? reason.message : fallback
}

const FIRST_STEPS = [
  { id: 'name', done: false, skipped: false },
  { id: 'agent', done: false, skipped: false },
  { id: 'hello', done: false, skipped: false },
] as const

/** A sign-in name to start from: "Sam Okafor" becomes "sam". */
const loginFor = (name: string) =>
  (name.trim().toLowerCase().split(/\s+/)[0] ?? '').normalize('NFKD').replace(/[^a-z0-9._-]/g, '').slice(0, 64)

/** Opens the app afresh, so the new session and workspace load whole. */
const openApp = (path = '/') => window.location.assign(path)

export function SetupPage() {
  const status = useQuery({ queryKey: setupKeys.status, queryFn: setupStatus })
  if (status.isPending) return null
  if (status.isError) {
    return (
      <AuthLayout title="Set up this server" titleId="setup-heading">
        <Banner tone="danger">{describe(status.error, 'The server didn’t answer. Reload to try again.')}</Banner>
      </AuthLayout>
    )
  }
  if (status.data.awaitingImport) return <ImportStep maxBytes={status.data.maxArchiveBytes} />
  if (!status.data.needed) return <Navigate replace to="/sign-in" />
  return <FirstAccount shapes={status.data.shapes} />
}

function FirstAccount({ shapes }: { shapes: SetupShape[] }) {
  const queryClient = useQueryClient()
  const errorRef = useRef<HTMLDivElement>(null)
  const [linkCode] = useState(takeCodeFromLink)
  const [code, setCode] = useState(linkCode)
  // A link brings the code with it; the field shows only when there's one to type or correct.
  const [askForCode, setAskForCode] = useState(!linkCode)
  const [displayName, setDisplayName] = useState('')
  const [typedLogin, setLoginName] = useState<string | null>(null)
  const [password, setPassword] = useState('')
  const [way, setWay] = useState<Way>('new')
  const [typedWorkspace, setWorkspaceName] = useState<string | null>(null)
  const [shape, setShape] = useState(shapes[0]?.id ?? '')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)

  // Both start from your name, until you type your own.
  const loginName = typedLogin ?? loginFor(displayName)
  const workspaceName = typedWorkspace ?? (displayName.trim() ? `${displayName.trim()}’s workspace` : '')

  useEffect(() => {
    if (error) errorRef.current?.focus()
  }, [error])

  const ready =
    code.trim() && displayName.trim() && loginName.trim() && password.length >= 12 && (way === 'import' || workspaceName.trim())
  const chosen = shapes.find((candidate) => candidate.id === shape)

  const submit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault()
    if (!ready) return
    setBusy(true)
    setError(null)
    try {
      const session = await setUp({
        code: code.trim(),
        person: { displayName: displayName.trim(), loginName: loginName.trim(), password },
        workspace: way === 'new' ? { name: workspaceName.trim(), shape: shape || undefined } : undefined,
      })
      setPassword('')
      if (isAuthenticatedSession(session)) installAuthenticatedSession(queryClient, session)
      if (way === 'new') openApp(here('/welcome'))
      else await queryClient.invalidateQueries({ queryKey: setupKeys.status })
    } catch (reason) {
      setAskForCode(true)
      setError(describe(reason, 'Setup didn’t go through. Try again.'))
    } finally {
      setBusy(false)
    }
  }

  return (
    <AuthLayout
      intro={
        linkCode
          ? 'Nobody has an account on this server yet. Yours is the first, and it runs this server.'
          : 'Nobody has an account on this server yet. On the server, run “agent-workspace-server setup-link” for a link that fills in the code, or copy it from the file named setup-code in the server’s data folder.'
      }
      title="Set up this server"
      titleId="setup-heading"
    >
      {error && (
        <div className="aw-auth__error" ref={errorRef} role="alert" tabIndex={-1}>
          <Banner tone="danger">{error}</Banner>
        </div>
      )}
      {way === 'new' ? <StepPath active="name" steps={[...FIRST_STEPS]} /> : null}
      <form className="aw-auth__form" onSubmit={submit}>
        {askForCode ? (
          <TextField
            autoComplete="off"
            autoFocus
            disabled={busy}
            id="setup-code"
            label="Setup code"
            maxLength={128}
            mono
            onChange={(event) => setCode(event.target.value)}
            required
            spellCheck={false}
            value={code}
          />
        ) : null}
        <TextField
          autoComplete="name"
          autoFocus={Boolean(linkCode)}
          disabled={busy}
          id="setup-display-name"
          label="Your name"
          maxLength={120}
          onChange={(event) => setDisplayName(event.target.value)}
          required
          value={displayName}
        />
        <TextField
          autoComplete="username"
          disabled={busy}
          hint="What you sign in with."
          id="setup-login-name"
          label="Sign-in name"
          maxLength={64}
          onChange={(event) => setLoginName(event.target.value)}
          required
          spellCheck={false}
          value={loginName}
        />
        <TextField
          autoComplete="new-password"
          disabled={busy}
          hint="At least 12 characters."
          id="setup-password"
          label="Password"
          minLength={12}
          onChange={(event) => setPassword(event.target.value)}
          required
          type="password"
          value={password}
        />
        {way === 'new' ? (
          <TextField
            disabled={busy}
            id="setup-workspace-name"
            label="Workspace name"
            maxLength={120}
            onChange={(event) => setWorkspaceName(event.target.value)}
            required
            value={workspaceName}
          />
        ) : (
          <p className="aw-auth__intro">Make your account first. Next you send the archive exported from the other server.</p>
        )}
        <details className="aw-auth__more">
          <summary>More choices</summary>
          <fieldset className="aw-auth__mode">
            <legend className="sr-only">What to start with</legend>
            <label>
              <input checked={way === 'new'} disabled={busy} name="setup-way" onChange={() => setWay('new')} type="radio" />
              A new workspace
            </label>
            <label>
              <input checked={way === 'import'} disabled={busy} name="setup-way" onChange={() => setWay('import')} type="radio" />
              Bring one from another server
            </label>
          </fieldset>
          {way === 'new' && shapes.length > 0 ? (
            <SelectField
              disabled={busy}
              hint={chosen?.description}
              id="setup-shape"
              label="What it’s for"
              onChange={(event) => setShape(event.target.value)}
              value={shape}
            >
              {shapes.map((candidate) => (
                <option key={candidate.id} value={candidate.id}>
                  {candidate.name}
                </option>
              ))}
            </SelectField>
          ) : null}
        </details>
        <Button busy={busy} className="aw-auth__submit" disabled={!ready} size="lg" type="submit" variant="primary">
          {way === 'new' ? 'Next' : 'Make the account'}
        </Button>
      </form>
    </AuthLayout>
  )
}

function ImportStep({ maxBytes }: { maxBytes: number }) {
  const errorRef = useRef<HTMLDivElement>(null)
  const [archive, setArchive] = useState<File | null>(null)
  const [busy, setBusy] = useState(false)
  const [started, setStarted] = useState(false)
  const [error, setError] = useState<string | null>(null)

  useEffect(() => {
    if (error) errorRef.current?.focus()
  }, [error])

  const submit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault()
    if (!archive) return
    if (archive.size > maxBytes) {
      setError(`That archive is larger than this server takes (${formatBytes(maxBytes)}).`)
      return
    }
    setBusy(true)
    setError(null)
    try {
      await uploadArchive(archive)
      setStarted(true)
    } catch (reason) {
      setError(describe(reason, 'The archive didn’t upload. Try again.'))
    } finally {
      setBusy(false)
    }
  }

  if (started) {
    return (
      <AuthLayout
        intro="The server is bringing in the workspace now. It opens as it was once the import finishes; Settings › Export shows how far it got."
        title="Import started"
        titleId="setup-heading"
      >
        <Button className="aw-auth__submit" onClick={() => openApp()} size="lg" variant="primary">
          Open the workspace
        </Button>
      </AuthLayout>
    )
  }

  return (
    <AuthLayout
      intro="Choose the archive exported from the other server (Settings › Export there). It is checked whole before anything is written."
      title="Bring in a workspace"
      titleId="setup-heading"
    >
      {error && (
        <div className="aw-auth__error" ref={errorRef} role="alert" tabIndex={-1}>
          <Banner tone="danger">{error}</Banner>
        </div>
      )}
      <form className="aw-auth__form" onSubmit={submit}>
        <div className="field">
          <label htmlFor="setup-archive">Archive</label>
          <input
            accept=".awx,.zip,application/zip"
            disabled={busy}
            id="setup-archive"
            onChange={(event) => setArchive(event.target.files?.[0] ?? null)}
            required
            type="file"
          />
        </div>
        <Button busy={busy} className="aw-auth__submit" disabled={!archive} size="lg" type="submit" variant="primary">
          {busy ? 'Uploading…' : 'Import'}
        </Button>
      </form>
    </AuthLayout>
  )
}
