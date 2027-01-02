import { render, screen } from '@testing-library/react'
import { afterEach, describe, expect, it } from 'vitest'

import { App } from '../app/App'
import { started } from '../app/clientConfig'
import { installAppShellLifecycle, installStandardApi, signedOutSession } from '../test/appHarness'

const home = { id: 'home', kind: 'oidc' as const, name: 'Home', label: 'Continue with Home', icon: null, signup: false }
const friends = { id: 'friends', kind: 'oidc' as const, name: 'Friends', label: 'Continue with Friends', icon: null, signup: true }

describe('sign-in providers (AWD-336)', () => {
  installAppShellLifecycle()
  afterEach(() => Object.assign(started, { signInMethods: null, providers: [], automatic: null }))

  it('lists every provider, and no password form when the server takes none', async () => {
    Object.assign(started, { signInMethods: ['oidc'], providers: [home, friends], automatic: 'home' })
    window.history.replaceState({}, '', '/sign-in?signedOut=1&returnTo=%2Fw%2F-%2Fhome')
    installStandardApi(signedOutSession)
    render(<App />)

    const homeLink = await screen.findByRole('link', { name: 'Continue with Home' })
    expect(homeLink.getAttribute('href')).toBe('/auth/oidc/start?provider=home&returnTo=%2Fw%2F-%2Fhome')
    expect(screen.getByRole('link', { name: 'Continue with Friends' })).toHaveClass('aw-btn--secondary')
    // Signed out on purpose: Home waits for a click.
    expect(homeLink).toHaveClass('aw-btn--primary')
    expect(screen.queryByText(/Taking you to/)).not.toBeInTheDocument()
    expect(screen.queryByLabelText('Password')).not.toBeInTheDocument()
    expect(screen.queryByText(/Forgot your password/)).not.toBeInTheDocument()
  })

  it('still lets someone new pick a WorkOS username when passwords are off', async () => {
    const workos = { id: 'workos', kind: 'workos' as const, name: 'WorkOS', label: 'Continue with WorkOS', icon: null, signup: true }
    Object.assign(started, { signInMethods: ['workos'], providers: [workos], automatic: null })
    window.history.replaceState({}, '', '/sign-in?signedOut=1')
    installStandardApi(signedOutSession)
    render(<App />)

    expect(await screen.findByLabelText('New username')).toBeVisible()
    expect(screen.getByRole('button', { name: 'Create account with this username' })).toBeDisabled()
    expect(screen.queryByLabelText('Password')).not.toBeInTheDocument()
  })

  it('says why a provider sign-in came back without a session', async () => {
    Object.assign(started, { signInMethods: ['password', 'oidc'], providers: [home], automatic: 'home' })
    window.history.replaceState({}, '', '/sign-in?oidcError=not_allowed')
    installStandardApi(signedOutSession)
    render(<App />)

    expect(await screen.findByText(/isn’t allowed to sign in here/)).toBeVisible()
    expect(screen.getByLabelText('Password')).toBeVisible()
    expect(screen.getByRole('link', { name: 'Continue with Home' })).toHaveClass('aw-btn--secondary')
  })
})
