import { useCallback, useEffect, useRef, useState, type FormEvent } from 'react'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Link, useLocation, useNavigate } from 'react-router-dom'

import { apiUrl, requestJson } from '../api/client'
import { isApiError } from '../api/errors'
import { Banner, Button, TextField } from '../ui'
import { offersSignIn, started, type SignInProvider } from '../app/clientConfig'
import { authKeys, startWorkOs } from './workos'
import { AuthLayout } from './AuthLayout'
import { setupKeys, setupStatus } from '../setup/api'
import {
  installAuthenticatedSession,
  isAuthenticatedSession,
  type SessionResponse,
  useSession,
} from './session'
import { isTwoFactorChallenge, login, loginTwoFactor } from './login'
import './auth.css'
import { CURRENT_WORKSPACE, workspaceHref } from '../app/href'

/** Home in the workspace used last (the server's links say `/w/-/` where they don't name one). */
const HOME = workspaceHref(CURRENT_WORKSPACE)

function safeReturnTo(search: string) {
  const candidate = new URLSearchParams(search).get('returnTo')
  if (!candidate?.startsWith('/') || candidate.startsWith('//')) return HOME
  try {
    const url = new URL(candidate, window.location.origin)
    if (url.origin !== window.location.origin || url.pathname === '/sign-in') {
      return HOME
    }
    return `${url.pathname}${url.search}${url.hash}`
  } catch {
    return HOME
  }
}

/** Why a sign-in through a provider came back without a session. */
function failureMessage(reason: string, passwordOffered: boolean) {
  switch (reason) {
    case 'unlinked':
      return passwordOffered
        ? 'There’s no account here for that sign-in yet. Sign in below another way, then link it in Account settings, or ask whoever runs this server.'
        : 'There’s no account here for that sign-in yet. Ask whoever runs this server to link it to your account.'
    case 'linked_elsewhere':
      return 'That sign-in is already linked to another account here.'
    case 'not_allowed':
      return 'That account isn’t allowed to sign in here. Ask whoever runs this server for access.'
    default:
      return 'Sign-in didn’t finish. Try again.'
  }
}

/** An OpenID Connect provider is a plain address: the server starts it with a redirect. */
const oidcStart = (provider: SignInProvider, returnTo: string) =>
  apiUrl(`/auth/oidc/start?provider=${encodeURIComponent(provider.id)}&returnTo=${encodeURIComponent(returnTo)}`)

function ProviderIcon({ provider }: { provider: SignInProvider }) {
  return provider.icon ? <img alt="" className="aw-auth__provider-icon" height={18} src={provider.icon} width={18} /> : null
}

export function SignInPage() {
  const passwordOffered = offersSignIn('password')
  // Whether this server can email a reset link; without email the operator resets it.
  const resetByEmail = useQuery({
    queryKey: authKeys.passwordResetAvailable,
    enabled: passwordOffered,
    queryFn: () => requestJson<{ available: boolean }>('/api/v1/auth/password-reset'),
  })
  // A server nobody has signed in to yet is set up first (H1.14).
  const setup = useQuery({ queryKey: setupKeys.status, queryFn: setupStatus, retry: false })
  const session = useSession()
  const queryClient = useQueryClient()
  const navigate = useNavigate()
  const location = useLocation()
  const errorRef = useRef<HTMLDivElement>(null)
  const [loginName, setLoginName] = useState('')
  const [password, setPassword] = useState('')
  // Which way in is under way (`password`, `code`, `google`, `signup` or a
  // provider's id), so only that button spins.
  const [busy, setBusy] = useState<string | null>(null)
  const submitting = busy !== null
  const [error, setError] = useState<string | null>(null)
  // Set once the password was right and the account asks for a second step.
  const [challenge, setChallenge] = useState<string | null>(null)
  const [code, setCode] = useState('')
  const returnTo = safeReturnTo(location.search)
  const goBack = useCallback(() => {
    // An app's connect screen is served by the server, not this app.
    if (returnTo.startsWith('/oauth/')) window.location.replace(returnTo)
    else navigate(returnTo, { replace: true })
  }, [navigate, returnTo])

  useEffect(() => {
    if (isAuthenticatedSession(session.data)) goBack()
  }, [goBack, session.data])

  useEffect(() => {
    if (error) errorRef.current?.focus()
  }, [error])

  useEffect(() => {
    if (setup.data?.needed || setup.data?.awaitingImport) navigate('/setup', { replace: true })
  }, [navigate, setup.data])

  const params = new URLSearchParams(location.search)
  const failure = params.get('oidcError') ?? params.get('workosError')
  // Back from a failure, signed out on purpose, or asked for the list: the
  // automatic provider waits for a click.
  const stay = failure !== null || params.has('signedOut') || params.has('choose')
  const automatic = started.providers.find((provider) => provider.id === started.automatic) ?? null
  const workosProvider = started.providers.find((provider) => provider.kind === 'workos') ?? null
  const google = workosProvider !== null && offersSignIn('google')

  const workOsSignIn = async (way: string, options: { username?: string; provider?: 'GoogleOAuth' } = {}) => {
    setBusy(way)
    setError(null)
    try {
      // An app's connect screen can be too long for the server's cookie, so
      // the sign-in carries it (AWD-248).
      const back = returnTo.startsWith('/oauth/authorize?') ? { returnTo } : {}
      await startWorkOs({ ...options, ...back })
    } catch {
      setError(way === 'google' ? 'Google sign-in didn’t open. Try again.' : 'Sign-in didn’t open. Try again.')
      setBusy(null)
    }
  }

  // The automatic provider starts by itself once the page knows nobody is
  // signed in and the server is set up.
  const leaving = useRef(false)
  const settled =
    !session.isPending &&
    !isAuthenticatedSession(session.data) &&
    !setup.isPending &&
    !setup.data?.needed &&
    !setup.data?.awaitingImport
  useEffect(() => {
    if (!automatic || stay || leaving.current || !settled) return
    leaving.current = true
    if (automatic.kind === 'oidc') {
      window.location.assign(oidcStart(automatic, returnTo))
      return
    }
    startWorkOs(returnTo.startsWith('/oauth/authorize?') ? { returnTo } : {}).catch(() =>
      setError('Sign-in didn’t open. Try again.'),
    )
  }, [automatic, returnTo, settled, stay])

  const finish = (nextSession: SessionResponse) => {
    if (!isAuthenticatedSession(nextSession)) {
      throw new Error('Sign-in completed without an authenticated session.')
    }
    installAuthenticatedSession(queryClient, nextSession)
    goBack()
  }

  const describeFailure = (reason: unknown) => {
    if (isApiError(reason) && reason.code === 'rate_limited') return 'Too many attempts. Wait a moment, then try again.'
    return isApiError(reason) ? reason.message : 'Sign-in didn’t go through. Try again.'
  }

  const submit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault()
    if (!loginName.trim() || password.length < 12) return
    setBusy('password')
    setError(null)
    try {
      const response = await login(loginName.trim(), password)
      setPassword('')
      if (isTwoFactorChallenge(response)) {
        setCode('')
        setChallenge(response.challenge)
        return
      }
      finish(response)
    } catch (reason) {
      setPassword('')
      setError(describeFailure(reason))
    } finally {
      setBusy(null)
    }
  }

  const submitCode = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault()
    const trimmed = code.trim()
    if (!challenge || !trimmed) return
    setBusy('code')
    setError(null)
    try {
      finish(await loginTwoFactor(challenge, trimmed))
    } catch (reason) {
      setCode('')
      if (isApiError(reason) && reason.status === 404) {
        // Too many wrong codes, or five minutes went by: start again.
        setChallenge(null)
        setError('That sign-in expired. Enter your password again.')
      } else if (isApiError(reason) && reason.code === 'invalid_credentials') {
        setError('That code didn’t work. Check your authenticator app and try again.')
      } else {
        setError(describeFailure(reason))
      }
    } finally {
      setBusy(null)
    }
  }

  if (challenge) {
    return (
      <AuthLayout
        intro="Enter the 6-digit code from your authenticator app, or one of your recovery codes."
        title="Two-factor authentication"
        titleId="two-factor-heading"
      >
        {error && (
          <div className="aw-auth__error" ref={errorRef} role="alert" tabIndex={-1}>
            <Banner tone="danger">{error}</Banner>
          </div>
        )}
        <form className="aw-auth__form" onSubmit={submitCode}>
          <TextField
            autoComplete="one-time-code"
            autoFocus
            disabled={submitting}
            hint="Recovery codes look like xxxxx-xxxxx and work once."
            id="two-factor-code"
            label="Code"
            maxLength={32}
            mono
            onChange={(event) => setCode(event.target.value)}
            required
            spellCheck={false}
            value={code}
          />
          <Button
            busy={busy === 'code'}
            className="aw-auth__submit"
            disabled={!code.trim()}
            size="lg"
            type="submit"
            variant="primary"
          >
            {submitting ? 'Checking…' : 'Verify'}
          </Button>
          <Button
            disabled={submitting}
            onClick={() => {
              setChallenge(null)
              setCode('')
              setError(null)
            }}
            variant="ghost"
          >
            Use a different account
          </Button>
        </form>
      </AuthLayout>
    )
  }

  if (automatic && !stay && !error) {
    return (
      <AuthLayout title="Sign in" titleId="sign-in-heading">
        <p className="aw-auth__status" role="status">
          Taking you to {automatic.name}…
        </p>
        <Link className="aw-auth__other" to={`/sign-in?choose=1&returnTo=${encodeURIComponent(returnTo)}`}>
          Sign in another way
        </Link>
      </AuthLayout>
    )
  }

  const providerButton = (provider: SignInProvider, primary: boolean) =>
    provider.kind === 'oidc' ? (
      <a
        aria-disabled={submitting || undefined}
        className={`aw-btn aw-btn--${primary ? 'primary' : 'secondary'} aw-btn--lg aw-auth__submit`}
        href={oidcStart(provider, returnTo)}
        key={provider.id}
        onClick={() => setBusy(provider.id)}
      >
        <ProviderIcon provider={provider} />
        <span className="aw-btn__label">{provider.label}</span>
      </a>
    ) : (
      <Button
        busy={busy === provider.id}
        className="aw-auth__submit"
        disabled={submitting && busy !== provider.id}
        key={provider.id}
        onClick={() => void workOsSignIn(provider.id)}
        size="lg"
        variant={primary ? 'primary' : 'secondary'}
      >
        <ProviderIcon provider={provider} />
        {provider.label}
      </Button>
    )
  const providerButtons = (
    <>
      {google ? (
        <Button
          busy={busy === 'google'}
          className="aw-auth__submit"
          disabled={submitting && busy !== 'google'}
          onClick={() => void workOsSignIn('google', { provider: 'GoogleOAuth' })}
          size="lg"
        >
          Continue with Google
        </Button>
      ) : null}
      {started.providers.map((provider, index) =>
        providerButton(provider, !passwordOffered && (automatic ? provider.id === automatic.id : index === 0)),
      )}
    </>
  )

  return (
    <AuthLayout
      footer={
        passwordOffered ? (
          <>
            {started.providers.length > 0
              ? 'Signed up with a password? Link another way in under Account settings after signing in. '
              : null}
            {resetByEmail.data?.available ? (
              <Link to="/forgot-password">Forgot your password?</Link>
            ) : (
              'Forgot your password? Whoever runs this server can reset it for you.'
            )}
          </>
        ) : undefined
      }
      title="Sign in"
      titleId="sign-in-heading"
    >
      {failure !== null ? <Banner tone="danger">{failureMessage(failure, passwordOffered)}</Banner> : null}
      {error && (
        <div className="aw-auth__error" ref={errorRef} role="alert" tabIndex={-1}>
          <Banner tone="danger">{error}</Banner>
        </div>
      )}
      {passwordOffered ? (
        <form className="aw-auth__form" onSubmit={submit}>
          <TextField
            autoComplete="username"
            autoFocus
            disabled={submitting}
            id="login-name"
            label="Username"
            maxLength={64}
            onChange={(event) => setLoginName(event.target.value)}
            required
            value={loginName}
          />
          <TextField
            autoComplete="current-password"
            disabled={submitting}
            id="password"
            label="Password"
            minLength={12}
            onChange={(event) => setPassword(event.target.value)}
            required
            type="password"
            value={password}
          />
          <Button
            busy={busy === 'password'}
            className="aw-auth__submit"
            disabled={!loginName.trim() || password.length < 12 || (submitting && busy !== 'password')}
            size="lg"
            type="submit"
            variant="primary"
          >
            {busy === 'password' ? 'Signing in…' : 'Sign in'}
          </Button>
          {workosProvider?.signup && (
            <Button
              busy={busy === 'signup'}
              disabled={(submitting && busy !== 'signup') || loginName.trim().length < 3}
              onClick={() => void workOsSignIn('signup', { username: loginName.trim() })}
            >
              Create account with this username
            </Button>
          )}
        </form>
      ) : null}
      {/* Below the form, so the field you're typing in doesn't move when these arrive. */}
      {google || started.providers.length > 0 ? (
        passwordOffered ? (
          <div className="aw-auth__sso">
            <p className="aw-auth__divider">
              <span>or</span>
            </p>
            {providerButtons}
          </div>
        ) : (
          <div className="aw-auth__form">{providerButtons}</div>
        )
      ) : null}
      {/* Without passwords there's no form above: someone new still picks the
          username their new account gets (AWD-336 review). */}
      {!passwordOffered && workosProvider?.signup ? (
        <form
          className="aw-auth__form"
          onSubmit={(event) => {
            event.preventDefault()
            void workOsSignIn('signup', { username: loginName.trim() })
          }}
        >
          <TextField
            autoComplete="username"
            disabled={submitting}
            hint="New here? Pick a username, and your account is made when you continue."
            id="signup-name"
            label="New username"
            maxLength={64}
            onChange={(event) => setLoginName(event.target.value)}
            value={loginName}
          />
          <Button
            busy={busy === 'signup'}
            disabled={(submitting && busy !== 'signup') || loginName.trim().length < 3}
            type="submit"
          >
            Create account with this username
          </Button>
        </form>
      ) : null}
    </AuthLayout>
  )
}
