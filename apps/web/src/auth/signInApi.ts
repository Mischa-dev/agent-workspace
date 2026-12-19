// An account's ways in (AWD-336): the person's own linked identities, and
// the server operator's view of everyone's. These are sign-in routes beside
// the sign-in ceremony, not workspace operations, so they aren't in the
// generated client.

import { requestJson } from '../api/client'

/** A provider as the account page shows it. */
export type ProviderView = {
  id: string
  kind: 'oidc' | 'workos'
  name: string
  label: string
  icon: string | null
}

/** One identity linked to an account: an issuer's subject. */
export type LinkedIdentity = {
  /** The configured provider that takes this issuer, or null when none does any more. */
  provider: string | null
  issuer: string
  providerId: string
  email: string | null
  emailVerified: boolean
  linkedBy: 'account_settings' | 'verified_email' | 'sign_up' | 'operator' | 'migrated'
  createdAt: string
  lastSignInAt: string | null
}

export type AccountSignIn = {
  passwordOffered: boolean
  hasPassword: boolean
  providers: ProviderView[]
  identities: LinkedIdentity[]
}

/** A provider as configured, for the server's operators. */
export type ConfiguredProvider = ProviderView & {
  issuer: string
  allowSignup: boolean
  trustEmail: boolean
  emailDomains: string[]
  require: string[]
  joins: string[]
  automatic: boolean
  logoutAtProvider: boolean | null
}

export type PersonSignIn = {
  userId: string
  accountId: string
  loginName: string
  displayName: string
  status: string
  hasPassword: boolean
  verifiedEmails: string[]
  identities: LinkedIdentity[]
  offers: { issuer: string; expiresAt: string }[]
}

export type ServerSignIn = {
  password: boolean
  providers: ConfiguredProvider[]
  people: PersonSignIn[]
  more: boolean
}

export const signInKeys = {
  mine: ['account-sign-in'] as const,
  server: (workspaceId: string, missing: string, query: string) => ['server-sign-in', workspaceId, missing, query] as const,
}

export function accountSignIn() {
  return requestJson<AccountSignIn>('/api/v1/account/sign-in')
}

/** Off to the provider to link it; it comes back to Account › Profile. */
export async function linkProvider(provider: string, method?: 'GoogleOAuth') {
  const started = await requestJson<{ url: string }>('/api/v1/account/sign-in/link', {
    method: 'POST',
    json: method ? { provider, method } : { provider },
  })
  window.location.assign(started.url)
}

export function unlinkIdentity(issuer: string) {
  return requestJson<{ unlinked: boolean }>('/api/v1/account/sign-in/unlink', { method: 'POST', json: { issuer } })
}

const server = (workspaceId: string) => `/api/v1/organizations/${encodeURIComponent(workspaceId)}/server/sign-in`

export function serverSignIn(workspaceId: string, missing: string, query: string) {
  const search = new URLSearchParams()
  if (missing) search.set('missing', missing)
  if (query.trim()) search.set('query', query.trim())
  const suffix = search.size ? `?${search}` : ''
  return requestJson<ServerSignIn>(`${server(workspaceId)}${suffix}`)
}

/** Lets one account link `provider` by its verified email, for seven days. */
export function offerLink(workspaceId: string, userId: string, provider: string) {
  return requestJson(`${server(workspaceId)}/offers`, { method: 'POST', json: { userId, provider } })
}

export function withdrawOffer(workspaceId: string, userId: string, provider: string) {
  return requestJson(`${server(workspaceId)}/offers/withdraw`, { method: 'POST', json: { userId, provider } })
}

export function unlinkFor(workspaceId: string, userId: string, issuer: string) {
  return requestJson(`${server(workspaceId)}/unlink`, { method: 'POST', json: { userId, issuer } })
}
