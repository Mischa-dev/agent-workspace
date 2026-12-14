import { requestJson } from '../api/client'

export type WorkOsStatus = { enabled: boolean; signupEnabled: boolean; googleEnabled: boolean; linked: boolean; email: string | null }
/** Sign-in's own query keys. */
export const authKeys = {
  workOsStatus: ['workos-status'] as const,
  passwordResetAvailable: ['password-reset-available'] as const,
  passwordReset: (token: string) => ['password-reset', token] as const,
  verifyEmail: (token: string) => ['verify-email', token] as const,
}
export function workOsStatus() { return requestJson<WorkOsStatus>('/api/v1/auth/workos') }
/** `returnTo` is the app connect screen to come back to; the server keeps it with the sign-in. */
export function startWorkOs(options: { link?: boolean; username?: string; provider?: 'GoogleOAuth'; returnTo?: string } = {}) {
  return redirectToProvider('/api/v1/auth/workos/start', options)
}
export function startOidcLink() {
  return redirectToProvider('/api/v1/auth/oidc/link')
}
// Both redirects use the same browser sign-in protocol. They set an HttpOnly
// cookie and return a URL. The server classifies both as sign-in plumbing
// (agent_parity.rs), outside the workspace operation registry.
async function redirectToProvider(path: '/api/v1/auth/workos/start' | '/api/v1/auth/oidc/link', options?: object) {
  const result = await requestJson<{ url: string }>(path, { method: 'POST', json: options })
  window.location.assign(result.url)
}
