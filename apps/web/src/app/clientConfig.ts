// Where the API and the live connection answer (H1.41). The build has no
// origin in it, so the same `dist/` works served by the server itself or from
// a static host.
//
// The app first asks its own origin for `/client-config`. Served by the
// server, that is the server's answer, with no API origin: the app stays on
// the origin it was loaded from. On a static host it is a small file the
// operator put next to `index.html`, `{"apiOrigin": "https://api.example.com"}`,
// and the app then asks that origin for the rest. With no answer (offline,
// or an older server) the app keeps to its own origin, as it always has.

import { origins } from '../api/client'

type Answer = { apiOrigin?: unknown; liveOrigin?: unknown; signIn?: { methods?: unknown; oidcName?: unknown } } | null

/**
 * What the server said about itself at start (W1.38), beyond where it
 * answers: the ways in it offers. Unknown (null) with no answer, so a reader
 * falls back to asking the server as it always did.
 */
export const started: { signInMethods: readonly string[] | null; oidcName: string | null } = { signInMethods: null, oidcName: null }

/** Whether the server offers this way in; true while it isn't known. */
export function offersSignIn(method: string) {
  return started.signInMethods?.includes(method) ?? true
}

// Sign-in policy is enforced by the host. An absent answer still uses the
// standard sign-in screen, as on older deployments.
export function oidcOnly() {
  return started.signInMethods?.length === 1 && started.signInMethods[0] === 'oidc'
}

// A static host may serve the file with any type, and a missing one as the
// app's index.html: whatever doesn't parse is no answer.
const read = (url: string): Promise<Answer> =>
  fetch(url, { credentials: 'omit', signal: AbortSignal.timeout(4000) })
    .then((response) => (response.ok ? response.text() : 'null'))
    .then((text) => JSON.parse(text) as Answer)
    .catch(() => null)

function origin(value: unknown): string | null {
  try {
    const url = new URL(value as string)
    return url.protocol.startsWith('http') ? url.origin : null
  } catch {
    return null
  }
}

/** Reads the configuration and points the API client at it. Never throws. */
export async function load(): Promise<{ apiOrigin: string | null; liveOrigin: string | null }> {
  const local = await read('/client-config')
  let api = origin(local?.apiOrigin)
  if (api === window.location.origin) api = null
  const answer = (api && (await read(`${api}/client-config`))) || local
  const live = origin(answer?.liveOrigin) ?? origin(local?.liveOrigin)
  origins.api = api ?? undefined
  origins.live = live ?? api ?? undefined
  origins.csrf = api ? csrfFrom(api) : undefined
  const methods = answer?.signIn?.methods
  started.signInMethods = Array.isArray(methods) ? methods.filter((method): method is string => typeof method === 'string') : null
  const oidcName = answer?.signIn?.oidcName
  started.oidcName = typeof oidcName === 'string' && oidcName.trim() ? oidcName.trim().slice(0, 60) : null
  return { apiOrigin: api, liveOrigin: live }
}

/**
 * The API's request token for a page on another origin, which can't read
 * the API's cookie: read from `/api/v1/auth/csrf` before each write, so it
 * is the current one after signing in or out.
 */
const csrfFrom = (api: string) => (): Promise<string | null> =>
  fetch(`${api}/api/v1/auth/csrf`, { credentials: 'include', headers: { accept: 'application/json' } })
    .then((response) => (response.ok ? response.json() : null))
    .then((body: { csrfToken?: string | null } | null) => body?.csrfToken ?? null)
    .catch(() => null)
