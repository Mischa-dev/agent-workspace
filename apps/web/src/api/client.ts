import { ApiError, type ApiErrorBody } from './errors'

declare global {
  interface Window {
    /** `public/start.js`: the reads of a page, asked for together. Missing in tests. */
    awStart?: {
      /** Ask for a page's reads; `from` is the page it's opened from, whose reads the app has. Settles once they are listed. */
      open: (path: string, from: string) => Promise<void> | undefined
      /** One request's answer, if it is held or on its way. `onScreen` is the workspace it was asked from, for an operation that names none. */
      take: (method: string, path: string, input: unknown, onScreen?: string | null) => Promise<Response | null> | null
      /** Forget what is held. */
      drop: () => void
      config: Promise<Response>
    }
  }
}

const unsafeMethods = new Set(['POST', 'PUT', 'PATCH', 'DELETE'])
const csrfCookieNames = ['__Host-agent_workspace_csrf', 'agent_workspace_csrf']

export type ApiRequestOptions = Omit<RequestInit, 'body'> & {
  body?: BodyInit | null
  json?: unknown
  idempotencyKey?: string
}

function readCookie(name: string): string | null {
  if (typeof document === 'undefined') return null
  for (const part of document.cookie.split(';')) {
    const [candidate, ...value] = part.trim().split('=')
    if (candidate === name) {
      try {
        return decodeURIComponent(value.join('='))
      } catch {
        // Cookies are ambient, user-controlled input. A malformed percent
        // escape must not prevent every state-changing API request from being
        // sent; treat that cookie as absent and let the server reject a
        // request that has no valid CSRF token.
        return null
      }
    }
  }
  return null
}

export function readCsrfToken(): string | null {
  for (const name of csrfCookieNames) {
    const value = readCookie(name)
    if (value) return value
  }
  return null
}

// Where the API and the live connection answer, when not the origin the app
// was loaded from, and how a page on another origin gets the API's request
// token: set at start by app/clientConfig (H1.41).
export const origins: {
  api?: string
  live?: string
  csrf?: () => Promise<string | null>
} = {}

/** An API path as the browser should ask for it. */
export const apiUrl = (path: string) => (origins.api ?? '') + path

function dispatchAuthenticationRequired() {
  if (typeof window !== 'undefined') {
    window.dispatchEvent(new Event('agent-workspace:authentication-required'))
  }
}

/**
 * An operation's refusal (the v2 envelope): its outcome is the error's code,
 * and its details carry the field or reason it names.
 */
function envelopeError(payload: unknown): ApiErrorBody | undefined {
  if (!payload || typeof payload !== 'object' || !('outcome' in payload)) return undefined
  const envelope = payload as {
    outcome?: unknown
    message?: unknown
    field?: unknown
    code?: unknown
    details?: Record<string, unknown>
  }
  if (typeof envelope.outcome !== 'string' || envelope.outcome === 'ok') return undefined
  return {
    code: envelope.outcome,
    message: typeof envelope.message === 'string' ? envelope.message : undefined,
    details: { ...envelope.details, field: envelope.field, reason: envelope.code },
  }
}

export async function requestJson<T>(
  path: string,
  options: ApiRequestOptions = {},
): Promise<T> {
  const { idempotencyKey, json, ...requestOptions } = options
  const method = (requestOptions.method ?? 'GET').toUpperCase()
  const headers = new Headers(requestOptions.headers)
  headers.set('accept', 'application/json')

  let body = requestOptions.body
  if (json !== undefined) {
    headers.set('content-type', 'application/json')
    body = JSON.stringify(json)
  }

  if (unsafeMethods.has(method)) {
    const csrfToken = await (origins.csrf ?? readCsrfToken)()
    if (csrfToken) headers.set('x-csrf-token', csrfToken)
  }
  if (idempotencyKey) headers.set('idempotency-key', idempotencyKey)

  // The page's first reads were asked for together, before this code loaded.
  const early = window.awStart?.take(method, path, json, path.startsWith('/api/v2/ops/') ? headers.get('x-current-workspace') : null)
  const response =
    (early && (await early)) ??
    (await fetch(apiUrl(path), {
      ...requestOptions,
      method,
      body,
      credentials: origins.api ? 'include' : 'same-origin',
      headers,
    }))
  const requestId = response.headers.get('x-request-id')
  const contentType = response.headers.get('content-type') ?? ''
  const isJson = contentType.includes('application/json')
  const payload = isJson
    ? ((await response.json().catch(() => null)) as
        | { error?: ApiErrorBody }
        | T
        | null)
    : null

  if (!response.ok) {
    const bodyError =
      payload && typeof payload === 'object' && 'error' in payload
        ? payload.error
        : envelopeError(payload)
    const code = bodyError?.code ?? 'request_failed'
    if (response.status === 401 && code === 'authentication_required') {
      dispatchAuthenticationRequired()
    }
    throw new ApiError({
      status: response.status,
      code,
      message: bodyError?.message ?? `Request failed (${response.status}).`,
      details: bodyError?.details,
      requestId,
    })
  }

  if (response.status === 204) return undefined as T
  if (!isJson || payload === null) {
    throw new ApiError({
      status: response.status,
      code: 'invalid_response',
      message: 'The server returned an invalid response.',
      requestId,
    })
  }
  return payload as T
}
