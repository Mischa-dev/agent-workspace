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

type Answer = {
  apiOrigin?: unknown
  liveOrigin?: unknown
  sourceUrl?: unknown
  signIn?: { methods?: unknown; providers?: unknown; automatic?: unknown }
} | null

/** A way in the server lists on its sign-in page (AWD-336). */
export type SignInProvider = {
  id: string
  /** `oidc` or `workos`. */
  kind: 'oidc' | 'workos'
  name: string
  /** The button's words, such as "Continue with Home". */
  label: string
  /** An image for the button, from the server's own configuration. */
  icon: string | null
  /** Whether someone new gets an account through it. */
  signup: boolean
}

/**
 * What the server said about itself at start (W1.38), beyond where it
 * answers: the ways in it offers. Unknown (null) with no answer, so a reader
 * falls back to asking the server as it always did.
 */
export const started: {
  signInMethods: readonly string[] | null
  providers: readonly SignInProvider[]
  /** The provider signing in goes straight to, when there is one. */
  automatic: string | null
  /** Where the source code of what this server runs is, when its operator says. */
  sourceUrl: string | null
} = { signInMethods: null, providers: [], automatic: null, sourceUrl: null }

/** Whether the server offers this way in; true while it isn't known. */
export function offersSignIn(method: string) {
  return started.signInMethods?.includes(method) ?? true
}

const text = (value: unknown, limit: number) =>
  typeof value === 'string' && value.trim() ? value.trim().slice(0, limit) : null

function providersFrom(value: unknown): SignInProvider[] {
  if (!Array.isArray(value)) return []
  return value.flatMap((entry: Record<string, unknown> | null) => {
    const id = text(entry?.id, 32)
    const kind = entry?.kind === 'oidc' || entry?.kind === 'workos' ? entry.kind : null
    const name = text(entry?.name, 60)
    if (!id || !kind || !name) return []
    return [{ id, kind, name, label: text(entry?.label, 80) ?? `Continue with ${name}`, icon: text(entry?.icon, 2048), signup: entry?.signup === true }]
  })
}

// A static host may serve the file with any type, and a missing one as the
// app's index.html: whatever doesn't parse is no answer.
const read = (url: string, asked?: Promise<Response>): Promise<Answer> =>
  (asked ?? fetch(url, { credentials: 'omit', signal: AbortSignal.timeout(4000) }))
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

/** A page to link to, or nothing: never another scheme. */
function page(value: unknown): string | null {
  try {
    const url = new URL(value as string)
    return url.protocol === 'https:' || url.protocol === 'http:' ? url.href : null
  } catch {
    return null
  }
}

/** Reads the configuration and points the API client at it. Never throws. */
export async function load(): Promise<{ apiOrigin: string | null; liveOrigin: string | null }> {
  const local = await read('/client-config', window.awStart?.config)
  let api = origin(local?.apiOrigin)
  if (api === window.location.origin) api = null
  const answer = (api && (await read(`${api}/client-config`))) || local
  const live = origin(answer?.liveOrigin) ?? origin(local?.liveOrigin)
  origins.api = api ?? undefined
  origins.live = live ?? api ?? undefined
  origins.csrf = api ? csrfFrom(api) : undefined
  const methods = answer?.signIn?.methods
  started.signInMethods = Array.isArray(methods) ? methods.filter((method): method is string => typeof method === 'string') : null
  started.providers = providersFrom(answer?.signIn?.providers)
  started.sourceUrl = page(answer?.sourceUrl)
  const automatic = text(answer?.signIn?.automatic, 32)
  started.automatic = started.providers.some((provider) => provider.id === automatic) ? automatic : null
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
