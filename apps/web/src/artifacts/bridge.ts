// The viewer's side of the host interface (version 1): what the page around
// an artifact's frame answers. The bundle is code someone made, so nothing
// it sends is trusted: a message is read only when it came from the frame
// this viewer made, every request is one of a short list, and each is
// answered by asking the server as the person looking, for the design on
// screen. Nothing here hands the bundle a credential or an address.

export const MARK = 'workspace-artifact'
export const HOST_INTERFACE = 1

/** The most requests one frame may make in ten seconds; more are refused, not queued. */
export const REQUEST_BUDGET = 60
const BUDGET_WINDOW_MS = 10_000
/** A frame is as tall as its bundle asks, within these. */
export const MIN_FRAME_HEIGHT = 120
export const MAX_FRAME_HEIGHT = 6000

export type BridgeError = { code: string; message: string }
export type BridgeRequest = { id: number; method: string; params: Record<string, unknown> }
export type BridgeAnswer = { id: number; ok: true; result: unknown } | { id: number; ok: false; error: BridgeError }

/** What the viewer does for a bundle; each asks the server as the viewer. */
export type BridgeHost = {
  read: (name: string) => Promise<unknown>
  stateGet: (key: string) => Promise<unknown>
  stateSet: (key: string, value: unknown) => Promise<unknown>
  respond: (channel: string, payload: unknown) => Promise<unknown>
  vote: (poll: string, choice: string) => Promise<unknown>
  polls: () => Promise<unknown>
  open: (name: string) => Promise<unknown>
  resize: (height: number) => Promise<unknown>
}

function record(value: unknown): Record<string, unknown> | null {
  return value && typeof value === 'object' && !Array.isArray(value) ? (value as Record<string, unknown>) : null
}

/** Whether a frame's first message is the hello of a bundle this viewer can speak with. */
export function isHello(data: unknown): boolean {
  const hello = record(data)
  return hello?.mark === MARK && hello.type === 'hello' && hello.interface === HOST_INTERFACE
}

/** A request as the bundle's script sends it, or null for anything else. */
export function parseRequest(data: unknown): BridgeRequest | null {
  const request = record(data)
  if (!request) return null
  const { id, method } = request
  if (typeof id !== 'number' || !Number.isSafeInteger(id) || typeof method !== 'string' || method.length > 40) return null
  return { id, method, params: record(request.params) ?? {} }
}

function text(params: Record<string, unknown>, key: string, max: number): string {
  const value = params[key]
  if (typeof value !== 'string' || value.length === 0 || value.length > max) {
    throw refusal('invalid_request', `${key} must be text of 1 to ${max} characters.`)
  }
  return value
}

function refusal(code: string, message: string): BridgeError & Error {
  return Object.assign(new Error(message), { code })
}

/** A frame's height as it is applied: what was asked, within the limits. */
export function frameHeight(asked: unknown): number | null {
  if (typeof asked !== 'number' || !Number.isFinite(asked)) return null
  return Math.min(MAX_FRAME_HEIGHT, Math.max(MIN_FRAME_HEIGHT, Math.ceil(asked)))
}

/** Counts a frame's requests so a runaway bundle can't spend the viewer's own allowance. */
export function requestBudget(limit = REQUEST_BUDGET, windowMs = BUDGET_WINDOW_MS, now: () => number = Date.now) {
  let times: number[] = []
  return {
    take(): boolean {
      const cutoff = now() - windowMs
      times = times.filter((time) => time > cutoff)
      if (times.length >= limit) return false
      times.push(now())
      return true
    },
  }
}

function toError(reason: unknown): BridgeError {
  const error = record(reason)
  const code = typeof error?.code === 'string' && error.code ? error.code : 'failed'
  const message = typeof error?.message === 'string' && error.message ? error.message : 'The workspace couldn’t do that.'
  // Only an outcome and its sentence go back: never a stack or a response body.
  return { code: code.slice(0, 60), message: message.slice(0, 400) }
}

/** Answers one request. Resizing is free; everything else spends from `budget`. */
export async function answer(host: BridgeHost, request: BridgeRequest, budget: { take: () => boolean }): Promise<BridgeAnswer> {
  const { id, method, params } = request
  try {
    if (method === 'resize') {
      const height = frameHeight(params.height)
      if (height === null) throw refusal('invalid_request', 'height must be a number.')
      return { id, ok: true, result: await host.resize(height) }
    }
    if (!budget.take()) throw refusal('rate_limited', 'This artifact is asking too often. Try again in a moment.')
    switch (method) {
      case 'read':
        return { id, ok: true, result: await host.read(text(params, 'name', 60)) }
      case 'state.get':
        return { id, ok: true, result: await host.stateGet(text(params, 'key', 100)) }
      case 'state.set':
        return { id, ok: true, result: await host.stateSet(text(params, 'key', 100), params.value ?? null) }
      case 'respond':
        return { id, ok: true, result: await host.respond(text(params, 'channel', 40), params.payload ?? null) }
      case 'vote':
        return { id, ok: true, result: await host.vote(text(params, 'poll', 40), text(params, 'choice', 60)) }
      case 'polls':
        return { id, ok: true, result: await host.polls() }
      case 'open':
        return { id, ok: true, result: await host.open(text(params, 'name', 60)) }
      default:
        throw refusal('unknown_method', 'The workspace has no such request.')
    }
  } catch (reason) {
    return { id, ok: false, error: toError(reason) }
  }
}

/** The colours a bundle may follow, by the names the built-in templates read. */
export const TOKEN_SOURCES: Readonly<Record<string, string>> = {
  bg: '--content-bg',
  surface: '--surface-sunken',
  text: '--content-fg',
  muted: '--content-fg-muted',
  border: '--content-border',
  accent: '--accent',
  'accent-text': '--on-accent',
  danger: '--danger',
}

/** The viewer's colours as plain values, read from the page's own tokens. */
export function readTokens(style: Pick<CSSStyleDeclaration, 'getPropertyValue'>): Record<string, string> {
  const tokens: Record<string, string> = {}
  for (const [name, source] of Object.entries(TOKEN_SOURCES)) {
    const value = style.getPropertyValue(source).trim()
    // A colour only: nothing that could carry a url() or an expression into the bundle's styles.
    if (/^(#[0-9a-f]{3,8}|(rgb|rgba|hsl|hsla|oklch|oklab|lab|lch|color)\([^()]*\))$/i.test(value)) tokens[name] = value
  }
  return tokens
}

/** The page's theme and colours as a frame is told them. */
export function frameLook() {
  const style = getComputedStyle(document.documentElement)
  return { theme: style.colorScheme.includes('dark') ? 'dark' : 'light', tokens: readTokens(style) }
}
