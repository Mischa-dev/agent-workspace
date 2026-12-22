import { requestJson } from '../api/client'

/** Sign-in's own query keys. */
export const authKeys = {
  passwordResetAvailable: ['password-reset-available'] as const,
  passwordReset: (token: string) => ['password-reset', token] as const,
  verifyEmail: (token: string) => ['verify-email', token] as const,
}
/**
 * Off to WorkOS to sign in. `returnTo` is the app connect screen to come
 * back to; the server keeps it with the sign-in. The server sets an HttpOnly
 * cookie and answers with the address, as sign-in plumbing (agent_parity.rs)
 * outside the workspace operation registry.
 */
export async function startWorkOs(options: { username?: string; provider?: 'GoogleOAuth'; returnTo?: string } = {}) {
  const result = await requestJson<{ url: string }>('/api/v1/auth/workos/start', { method: 'POST', json: options })
  window.location.assign(result.url)
}
