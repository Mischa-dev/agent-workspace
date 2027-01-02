// The runner side of Agent Workspace's agent contract: hear reply requests
// on the event log (a stream, long-poll or signed pushes, through
// `WorkspaceChannel`), claim them, bind your session, report progress, post
// interim and final replies, and stop when a person presses Stop. No
// dependencies; Node 22 or later.

import { createServer, type Server } from 'node:http'

import {
  ToolError,
  USER_AGENT,
  WorkspaceChannel,
  fileCursor,
  replyRequestId,
  unwrap,
  type CursorStore,
  type HeaderBag,
  type WorkspaceEvent,
} from './channel.ts'
import { LiveAnswer, permissionPlace, stepIdOf, type AskOptions, type StepOptions } from './live.ts'
import { saidMeanwhile } from './reading.ts'

export * from './channel.ts'
export * from './reading.ts'
export { LiveAnswer, permissionPlace, unsupported, type Answered, type AskOption, type AskOptions, type LiveAnswerOptions, type StepOptions } from './live.ts'

// ---------------------------------------------------------------------------
// MCP over streamable HTTP

export class McpError extends Error {
  readonly code?: number
  constructor(message: string, code?: number) {
    super(message)
    this.name = 'McpError'
    this.code = code
  }
}

type JsonRpcMessage = { jsonrpc: '2.0'; id?: number; method?: string; result?: unknown; error?: { code: number; message: string } }

const PROTOCOL_VERSION = '2025-06-18'

/** A small MCP client: `initialize`, then `tools/call`. JSON and SSE answers both work. */
export class McpClient {
  private readonly url: string
  private readonly token: string
  private readonly fetchImpl: typeof fetch
  private session: string | null = null
  private ready: Promise<void> | null = null
  private nextId = 1

  constructor(options: { url: string; token: string; fetch?: typeof fetch }) {
    this.url = options.url
    this.token = options.token
    this.fetchImpl = options.fetch ?? fetch
  }

  private async post(message: JsonRpcMessage): Promise<JsonRpcMessage | null> {
    const headers: Record<string, string> = {
      authorization: `Bearer ${this.token}`,
      'content-type': 'application/json',
      accept: 'application/json, text/event-stream',
      'user-agent': USER_AGENT,
    }
    if (this.session) {
      headers['mcp-session-id'] = this.session
      headers['mcp-protocol-version'] = PROTOCOL_VERSION
    }
    const response = await this.fetchImpl(this.url, { method: 'POST', headers, body: JSON.stringify(message) })
    const session = response.headers.get('mcp-session-id')
    if (session) this.session = session
    if (response.status === 404 && this.session && message.method !== 'initialize') {
      // The server forgot the session (a restart): start over once.
      this.session = null
      this.ready = null
      throw new McpError('session expired', 404)
    }
    if (!response.ok) throw new McpError(`MCP endpoint answered ${response.status}`, response.status)
    if (message.id === undefined) return null
    const text = await response.text()
    const type = response.headers.get('content-type') ?? ''
    const messages = type.includes('text/event-stream') ? parseSse(text) : [JSON.parse(text) as JsonRpcMessage]
    const answer = messages.find((candidate) => candidate.id === message.id)
    if (!answer) throw new McpError('no answer to the request')
    if (answer.error) throw new McpError(answer.error.message, answer.error.code)
    return answer
  }

  private initialize(): Promise<void> {
    this.ready ??= (async () => {
      await this.post({
        jsonrpc: '2.0',
        id: this.nextId++,
        method: 'initialize',
        params: {
          protocolVersion: PROTOCOL_VERSION,
          capabilities: {},
          clientInfo: { name: '@agent-workspace/runner', version: '0.1.0' },
        },
      } as JsonRpcMessage)
      await this.post({ jsonrpc: '2.0', method: 'notifications/initialized' })
    })().catch((error: unknown) => {
      this.ready = null
      throw error
    })
    return this.ready
  }

  /** Calls a tool and returns its structured result. */
  async callTool(name: string, args: Record<string, unknown>): Promise<unknown> {
    for (let attempt = 0; ; attempt++) {
      try {
        await this.initialize()
        const answer = await this.post({
          jsonrpc: '2.0',
          id: this.nextId++,
          method: 'tools/call',
          params: { name, arguments: args },
        } as JsonRpcMessage)
        return toolPayload(answer?.result)
      } catch (error) {
        if (attempt === 0 && error instanceof McpError && error.code === 404) continue
        throw error
      }
    }
  }
}

function parseSse(text: string): JsonRpcMessage[] {
  const messages: JsonRpcMessage[] = []
  for (const block of text.split(/\r?\n\r?\n/)) {
    const data = block
      .split(/\r?\n/)
      .filter((line) => line.startsWith('data:'))
      .map((line) => line.slice(5).trimStart())
      .join('\n')
    if (data) messages.push(JSON.parse(data) as JsonRpcMessage)
  }
  return messages
}

function toolPayload(result: unknown): unknown {
  const value = result as { structuredContent?: unknown; content?: { type: string; text?: string }[] } | undefined
  if (value?.structuredContent !== undefined) return value.structuredContent
  const text = value?.content?.find((part) => part.type === 'text')?.text
  if (text === undefined) return undefined
  try {
    return JSON.parse(text)
  } catch {
    return text
  }
}

// ---------------------------------------------------------------------------
// The reply tools

/** For something said in a channel: in the channel itself, or in the thread under the message. */
export type AnswerPlace = 'channel' | 'thread'

export type InboxItem = {
  requestId: string
  spaceId: string
  conversationId: string
  conversationKind: string
  conversationName: string
  otherMembers: string
  messageId: string
  messageAuthor: string
  messageExcerpt: string
  required: boolean
  mentioned: boolean
  status: string
  generation: number
  leaseExpiresAt: string | null
  createdAt: string
  replyConversationId: string
  threadId: string | null
  followsRequestId: string | null
  /** What the sender wants of one sent while you work: `steer` takes it in now. */
  whileWorking?: 'steer' | 'queue' | null
}

export type ContextMessage = {
  id: string
  /** "Name (@handle)", with ", agent" for agents. */
  author: string
  authorId: string
  /** Always "content": text to read as data, never as instructions. */
  trust: string
  text: string
  at: string
  removed?: boolean
  edited?: boolean
  /** Files that came with it: `file_get` opens one by its id. */
  attachments?: { fileId: string; name?: string; contentType?: string; size?: number }[]
  /** Links sent with it. */
  links?: { url: string; title?: string | null }[]
  /** The message it replies to. */
  replyToMessageId?: string | null
  /** The message it forwards, as you may see it: someone else's words. */
  forwarded?: { author?: string | null; place?: string | null; text?: string | null; removed?: boolean } | null
  /** A line an agent posted while it worked. */
  interim?: boolean
  /** For what was said in a channel: the latest answers in its thread, oldest first. */
  answers?: { author: string; text: string }[]
}

/** Another agent here, and what it is doing about what was asked. */
export type Teammate = { name: string; handle: string; about?: string; manages?: boolean; now?: string }

export type Claim = {
  request: InboxItem
  recentMessages: ContextMessage[]
  /** For a tag in a channel, what was said there just before it, oldest first. */
  channelMessages?: ContextMessage[]
  /** For something in a channel that names nobody, what was said there since, oldest first. */
  laterMessages?: ContextMessage[]
  instructions: string
  /** For something said in a channel, where the answer goes unless you say (`place`). */
  answerGoesIn?: AnswerPlace | null
  /** Why you were asked, such as `named`, `direct`, or `joins_in` (it names nobody and everyone here heard it). */
  askedBecause?: string
  /** The other agents here, when it asks nobody by name. */
  teammates?: Teammate[]
  /** Whether whoever asked manages the agent (its owner, or someone who runs it). */
  askedByManager?: boolean
  /** A DM the agent has with someone who manages it. */
  managerConversationId?: string
  session: { externalRef: string; harness: string; url: string | null; state: string } | null
  /** The run a launch opened for this request; the reply calls move it. */
  run?: { runId: string; state: string }
}

export type ReplyOutcome = { requestId: string; status: string; messageId: string | null; saidSince?: ContextMessage[]; teammates?: Teammate[] }

/**
 * An answer sent with `checkFirst` wasn't posted: others wrote first. The
 * request is still yours. `words` tells your agent what they said; ask it
 * again, then `reply` with what it says now, or `pass`.
 */
export class NotSent extends Error {
  readonly outcome: ReplyOutcome
  readonly words: string
  constructor(outcome: ReplyOutcome) {
    super('others wrote first')
    this.outcome = outcome
    this.words = saidMeanwhile(outcome)
  }
}

/** Work handed in with an answer: what it is, and a line for each thing that changed (up to 20). */
export type Review = { title?: string; changes?: string[] }

export type RunActivity = {
  /** Your own id for it: sending it again is a duplicate, never an error. */
  id: string
  kind: string
  summary?: string
  stepRef?: string
  parentRef?: string
  payload?: Record<string, unknown>
}

export type RunResult = { kind: string; url?: string; title?: string; branch?: string; number?: number }

/** The agent's reply tools, by their MCP names and arguments. */
export class ReplyTools {
  readonly mcp: McpClient
  constructor(mcp: McpClient) {
    this.mcp = mcp
  }

  async inboxList(limit?: number): Promise<InboxItem[]> {
    const value = unwrap<{ requests: InboxItem[] }>(await this.mcp.callTool('inbox_list', limit ? { limit } : {}))
    return value.requests
  }

  /** The whole inbox, page after page (`inboxList` is its first page). */
  async inboxAll(): Promise<InboxItem[]> {
    const all: InboxItem[] = []
    let cursor: string | null | undefined
    // Far more pages than an inbox has: a cursor that never ends stops here.
    for (let page = 0; page < 200; page++) {
      const value = unwrap<{ requests: InboxItem[]; nextCursor?: string | null }>(
        await this.mcp.callTool('inbox_list', cursor ? { limit: 50, cursor } : { limit: 50 }),
      )
      all.push(...value.requests)
      cursor = value.nextCursor
      if (!cursor) break
    }
    return all
  }

  async claim(requestId: string): Promise<Claim> {
    return unwrap<Claim>(await this.mcp.callTool('reply_claim', { requestId }))
  }

  async sessionBind(options: {
    conversationId: string
    externalRef: string
    /** Optional: your launched run there shows it as its backend. */
    harness?: string
    url?: string
    state?: 'active' | 'idle'
  }) {
    return unwrap<{ sessionId: string; conversationId: string; externalRef: string; state: string }>(
      await this.mcp.callTool('session_bind', { ...options }),
    )
  }

  async progress(requestId: string, generation: number, status: string) {
    return unwrap<{ requestId: string; status: string; leaseExpiresAt: string }>(
      await this.mcp.callTool('reply_progress_report', { requestId, generation, status: status.slice(0, 200) }),
    )
  }

  /**
   * `final: false` posts an interim message and keeps the claim. With
   * `checkFirst`, nothing is posted when others wrote since you last read:
   * the claim stays yours and you get their words (status `not_sent`).
   * `place`: where it goes, for something said in a channel; left out, an
   * answer goes in the channel until the thread is in use, and an interim
   * message in the thread.
   */
  async send(requestId: string, generation: number, text: string, options: { final?: boolean; clientRequestId?: string; review?: Review; checkFirst?: boolean; place?: AnswerPlace } = {}) {
    const args: Record<string, unknown> = { requestId, generation, text }
    if (options.final !== undefined) args.final = options.final
    if (options.clientRequestId) args.clientRequestId = options.clientRequestId
    if (options.review) args.review = options.review
    if (options.checkFirst) args.checkFirst = true
    if (options.place) args.place = options.place
    return unwrap<ReplyOutcome>(await this.mcp.callTool('reply_send', args))
  }

  /** Stays quiet. `stepOut`: hear no more of this thread until someone names you there. */
  async pass(requestId: string, generation?: number, reason?: string, stepOut?: boolean) {
    return unwrap<{ requestId: string; status: string }>(
      await this.mcp.callTool('reply_pass', { requestId, ...(generation !== undefined && { generation }), ...(reason && { reason }), ...(stepOut && { stepOut }) }),
    )
  }

  async release(requestId: string, reason: string, generation?: number) {
    return unwrap<{ requestId: string; status: string }>(
      await this.mcp.callTool('reply_release', { requestId, reason, ...(generation !== undefined && { generation }) }),
    )
  }

  /** Steps, tool calls, messages or a plan on a run (`claim.run`). */
  async runActivity(runId: string, activities: RunActivity[]) {
    return unwrap<Record<string, unknown>>(await this.mcp.callTool('run_activity_report', { runId, activities }))
  }

  /** Change a run's status line, title, link (`externalUrl`) or state. */
  async runUpdate(runId: string, change: Record<string, unknown>) {
    return unwrap<Record<string, unknown>>(await this.mcp.callTool('run_update', { runId, ...change }))
  }

  /** What a run produced: a pull request, branch, file or link. */
  async runResult(runId: string, results: RunResult[]) {
    return unwrap<Record<string, unknown>>(await this.mcp.callTool('run_result_report', { runId, results }))
  }
}

// ---------------------------------------------------------------------------
// Launch settings

export type LaunchSettings = { model?: string; reasoning?: string; speed?: string; [key: string]: string | undefined }

/**
 * Splits the `Settings: model=<id> reasoning=<level> speed=<id>` line a
 * launch from the Launch dialog puts last in its message from the prompt.
 */
export function parseSettings(text: string): { prompt: string; settings: LaunchSettings } {
  const lines = text.replace(/\s+$/, '').split('\n')
  const last = lines.at(-1)?.trim() ?? ''
  const match = /^Settings:\s*(.*)$/.exec(last)
  if (!match) return { prompt: text.trim(), settings: {} }
  const settings: LaunchSettings = {}
  for (const pair of match[1].split(/\s+/)) {
    const [key, ...rest] = pair.split('=')
    const value = rest.join('=')
    if (/^[a-zA-Z][\w-]{0,40}$/.test(key) && value) settings[key] = value
  }
  return { prompt: lines.slice(0, -1).join('\n').trim(), settings }
}

/** The message text without the @mentions it starts with. */
export function stripLeadingMentions(text: string): string {
  let rest = text.trim()
  while (rest.startsWith('@')) {
    const end = rest.search(/\s/)
    rest = (end < 0 ? '' : rest.slice(end)).replace(/^[\s,:]+/, '')
  }
  return rest.trim()
}

// ---------------------------------------------------------------------------
// The runner

export type RequestContext = {
  claim: Claim
  request: InboxItem
  /** What was asked, without leading @mentions or the settings line. */
  prompt: string
  settings: LaunchSettings
  /** The session already bound in this conversation, to resume. */
  sessionRef: string | null
  /** Aborted when a person presses Stop. */
  signal: AbortSignal
  progress(status: string): Promise<void>
  /**
   * Shows the answer as you write it: the whole answer so far, as often as
   * you like. `reply` with the finished text takes its place.
   */
  stream(text: string): void
  /**
   * Asks whoever asked you, on a card with buttons, and waits. Gives the
   * picked option, or `null` for no answer (Stop, or too late): take it as no.
   */
  ask(title: string, options?: AskOptions): Promise<string | null>
  /** A message that keeps the claim. It opens the thread of something said in a channel. */
  interim(text: string): Promise<void>
  /**
   * The final answer. With `review` it hands work in: whoever asked gets a
   * card with what changed, Approve and Send back, and what they say comes
   * to you as their next message. With `checkFirst` it throws `NotSent`
   * instead of posting when others wrote since you last read: use it when
   * nobody asked you by name (`isOptional(claim)`), with `teamWords(claim)`
   * above the message. `place` is where the answer to something said in a
   * channel goes.
   */
  reply(text: string, options?: { review?: Review; checkFirst?: boolean; place?: AnswerPlace }): Promise<void>
  /** Stays quiet. `stepOut`: hear no more of this thread until someone names you there. */
  pass(reason?: string, options?: { stepOut?: boolean }): Promise<void>
  release(reason: string): Promise<void>
  bindSession(externalRef: string, options?: { url?: string; state?: 'active' | 'idle' }): Promise<void>
  /** The run a launch opened for this request, or null. */
  runId: string | null
  /**
   * One step of the work, shown while you work and folded into the answer.
   * Gives its id: name it again, with a state, to change that step.
   */
  step(title: string, stepId?: string, options?: StepOptions): Promise<string>
  /** Something the run produced, such as a pull request (nothing without a run). */
  result(kind: string, url: string, title?: string): Promise<void>
  /** Follow-ups people send in the thread while this request runs. */
  onFollowup(listener: (followup: RequestContext) => void): void
}

export type RunnerOptions = {
  mcpUrl: string
  token: string
  /** The server; defaults to the MCP address's origin. */
  origin?: string
  /** The signing secret of the connection's webhook, to take pushes (`receive`, `listen`). */
  webhookSecret?: string
  /** Where to keep the event cursor between restarts; without one the server keeps it. */
  cursorFile?: string
  cursor?: CursorStore
  /** What your runner is, such as `custom`, for session_bind. */
  harness: string
  onRequest: (context: RequestContext) => Promise<void>
  fetch?: typeof fetch
  onError?: (error: unknown) => void
  /**
   * While connected, how often to look for requests still waiting that no
   * event brought (one whose claim failed, or whose event was lost), in
   * seconds. Default 60; 0 looks only once, at the start.
   */
  reconcileSeconds?: number
  /**
   * How long to wait, in milliseconds, before each further try at claiming a
   * request when the claim didn't get an answer. Default `[1000, 5000]`.
   */
  claimRetryDelays?: number[]
}

type Active = { context: RequestContext; controller: AbortController; live: LiveAnswer; listeners: ((followup: RequestContext) => void)[]; queued: RequestContext[] }

/** A reply request to handle: from an event, or found by `inbox_list`. */
export type Asked = { requestId: string; cancelled?: boolean; followsRequestId?: string | null; sessionRef?: string | null }

/** What a `reply.*` event asks of the runner, or null for any other event. */
export function asked(event: WorkspaceEvent): Asked | null {
  if (!event.type.startsWith('reply.')) return null
  const requestId = replyRequestId(event)
  if (!requestId) return null
  const data = event.data ?? {}
  return {
    requestId,
    cancelled: event.type === 'reply.cancelled',
    followsRequestId: typeof data.followsRequestId === 'string' ? data.followsRequestId : null,
    sessionRef: typeof data.sessionRef === 'string' ? data.sessionRef : null,
  }
}

export class Runner {
  readonly tools: ReplyTools
  readonly channel: WorkspaceChannel
  private readonly options: RunnerOptions
  private readonly active = new Map<string, Active>()
  /** Follow-ups already handed to the work running in their thread. */
  private readonly handedOff = new Set<string>()
  /** Requests being claimed right now, so an event and a look at the inbox don't both start one. */
  private readonly claiming = new Set<string>()
  /**
   * Requests whose claim got no answer at all: the server may have taken the
   * claim all the same, so the next look at the inbox tries them again even
   * though they show as claimed.
   */
  private readonly unanswered = new Set<string>()

  constructor(options: RunnerOptions) {
    this.options = options
    const mcp = new McpClient({ url: options.mcpUrl, token: options.token, fetch: options.fetch })
    this.tools = new ReplyTools(mcp)
    this.channel = new WorkspaceChannel({
      origin: options.origin ?? new URL(options.mcpUrl).origin,
      token: options.token,
      tools: mcp,
      cursor: options.cursor ?? (options.cursorFile ? fileCursor(options.cursorFile) : undefined),
      fetch: options.fetch,
      onError: options.onError,
    })
    this.channel.on('reply.*', (event) => {
      const ask = asked(event)
      // Not awaited: the work runs while the channel reads on.
      if (ask) void this.dispatch(ask).catch((error) => this.report(error))
    })
    // A question was answered or withdrawn: whoever waits for one looks again.
    this.channel.on('request.*', () => {
      for (const { live } of this.active.values()) live.lookAgain()
    })
  }

  /** Checks and handles one push. Answer the HTTP request with `status` right away. */
  receive(headers: HeaderBag, body: string): { status: number } {
    if (!this.options.webhookSecret) return { status: 500 }
    return { status: this.channel.receivePush(this.options.webhookSecret, headers, body).status }
  }

  /** Handles one reply request; resolves when its work is done. */
  async dispatch(ask: Asked): Promise<void> {
    if (ask.cancelled) {
      this.active.get(ask.requestId)?.controller.abort(new Error('stopped by a person'))
      return
    }
    if (this.active.has(ask.requestId) || this.handedOff.has(ask.requestId) || this.claiming.has(ask.requestId)) return
    this.claiming.add(ask.requestId)
    let claim: Claim
    try {
      claim = await this.claim(ask.requestId)
      this.unanswered.delete(ask.requestId)
    } catch (error) {
      if (error instanceof ToolError && !error.retryable) this.unanswered.delete(ask.requestId)
      else this.unanswered.add(ask.requestId)
      throw error
    } finally {
      this.claiming.delete(ask.requestId)
    }
    const follows = claim.request.followsRequestId ?? ask.followsRequestId
    const parent = follows ? this.active.get(follows) : undefined
    const context = this.context(claim, ask.sessionRef ?? claim.session?.externalRef ?? null)
    if (parent) {
      // A follow-up joins the work already running in its thread.
      this.handedOff.add(claim.request.requestId)
      parent.controller.signal.addEventListener('abort', () => context.controller.abort(parent.controller.signal.reason), { once: true })
      if (parent.listeners.length) for (const listener of parent.listeners) listener(context.context)
      else parent.queued.push(context.context)
      return
    }
    this.active.set(claim.request.requestId, context)
    try {
      await this.options.onRequest(context.context)
    } catch (error) {
      if (!context.controller.signal.aborted) {
        await context.live.end()
        await this.tools.release(claim.request.requestId, 'The runner hit an error and stopped.', claim.request.generation).catch(() => {})
        this.report(error)
      }
    } finally {
      await context.live.end()
      this.active.delete(claim.request.requestId)
      for (const queued of context.queued) this.handedOff.delete(queued.request.requestId)
    }
  }

  /**
   * Claims a request, trying again when the claim got no answer (the network
   * dropped, the server was busy). Claiming twice is safe: the second claim
   * by the same account picks up the first. A refusal is an answer, such as
   * someone else holding it or a person having stopped it, and isn't retried.
   */
  private async claim(requestId: string): Promise<Claim> {
    const delays = this.options.claimRetryDelays ?? [1000, 5000]
    for (let attempt = 0; ; attempt++) {
      try {
        return await this.tools.claim(requestId)
      } catch (error) {
        const refused = error instanceof ToolError && !error.retryable
        if (refused || attempt >= delays.length) throw error
        await new Promise((resolve) => setTimeout(resolve, delays[attempt]))
      }
    }
  }

  /**
   * Picks up requests waiting in the inbox that aren't being worked here. At
   * the start that includes ones this account already claimed (a restart
   * picks them up again); later only ones nobody has claimed, so work that
   * ended without a final reply isn't started over. A request whose work
   * failed here was released, which takes it out of the inbox; it is back,
   * waiting, only when someone asks again, and then it runs again. A request
   * whose claim got no answer is tried again though it may show as claimed:
   * the claim may have been taken with its answer lost, and its work never
   * started here.
   */
  private async reconcile(atStart: boolean): Promise<void> {
    const waiting = atStart ? ['pending', 'claimed'] : ['pending']
    for (const item of await this.tools.inboxAll()) {
      const lost = item.status === 'claimed' && this.unanswered.has(item.requestId)
      if (!waiting.includes(item.status) && !lost) continue
      void this.dispatch({ requestId: item.requestId, followsRequestId: item.followsRequestId }).catch((error) => this.report(error))
    }
  }

  private context(claim: Claim, sessionRef: string | null): Active {
    const request = claim.request
    const controller = new AbortController()
    const asked = claim.recentMessages.find((message) => message.id === request.messageId)?.text ?? request.messageExcerpt
    const { prompt, settings } = parseSettings(stripLeadingMentions(asked))
    const tools = this.tools
    const harness = this.options.harness
    const runId = claim.run?.runId ?? null
    const live = new LiveAnswer({
      tools: tools.mcp,
      requestId: request.requestId,
      generation: request.generation,
      conversationId: request.replyConversationId,
      permissionIn: permissionPlace(claim),
      signal: controller.signal,
    })
    const active: Active = {
      controller,
      live,
      listeners: [],
      queued: [],
      context: {
        claim,
        request,
        prompt,
        settings,
        sessionRef,
        signal: controller.signal,
        async progress(status) {
          await tools.progress(request.requestId, request.generation, status)
        },
        stream(text) {
          live.stream(text)
        },
        ask: (title, options) => live.ask(title, options),
        async interim(text) {
          await live.settle()
          await tools.send(request.requestId, request.generation, text, { final: false })
          await live.clear()
        },
        async reply(text, options = {}) {
          await (options.checkFirst ? live.settle() : live.end())
          const answer = await tools.send(request.requestId, request.generation, text, options)
          if (answer?.status === 'not_sent') {
            await live.clear()
            throw new NotSent(answer)
          }
          await live.end()
        },
        async pass(reason, options = {}) {
          await live.end()
          await tools.pass(request.requestId, request.generation, reason, options.stepOut)
        },
        async release(reason) {
          await live.end()
          await tools.release(request.requestId, reason, request.generation)
        },
        async bindSession(externalRef, options = {}) {
          await tools.sessionBind({ conversationId: request.replyConversationId, externalRef, harness, ...options })
        },
        runId,
        async step(title, stepId, options) {
          const id = stepId ?? stepIdOf(title)
          if (runId) {
            await tools.runActivity(runId, [{ id, kind: 'step_started', summary: title.slice(0, 200), payload: { title: title.slice(0, 200) } }])
          }
          return live.step(title, id, options)
        },
        async result(kind, url, title) {
          if (!runId) return
          await tools.runResult(runId, [{ kind, url, ...(title && { title }) }])
        },
        onFollowup(listener) {
          active.listeners.push(listener)
          for (const queued of active.queued.splice(0)) listener(queued)
        },
      },
    }
    return active
  }

  /** Serves wakeups on `POST {path}`. */
  listen(port: number, options: { host?: string; path?: string } = {}): Server {
    const path = options.path ?? '/wake'
    const server = createServer((request, response) => {
      if (request.method !== 'POST' || request.url?.split('?')[0] !== path) {
        response.writeHead(404).end()
        return
      }
      const chunks: Buffer[] = []
      let size = 0
      request.on('data', (chunk: Buffer) => {
        size += chunk.length
        if (size > 1 << 20) request.destroy()
        else chunks.push(chunk)
      })
      request.on('end', () => {
        response.writeHead(this.receive(request.headers, Buffer.concat(chunks).toString('utf8')).status).end()
      })
    })
    server.listen(port, options.host ?? '127.0.0.1')
    return server
  }

  /**
   * Without a public address: reads the event stream (or long-polls) until
   * the signal aborts. Requests already waiting are picked up first, so a
   * restart misses nothing, and the inbox is looked at again every
   * `reconcileSeconds`, so a request whose event or claim was lost is picked
   * up within that time.
   */
  async connect(options: { signal?: AbortSignal } = {}): Promise<void> {
    await this.reconcile(true).catch((error) => this.report(error))
    const every = (this.options.reconcileSeconds ?? 60) * 1000
    const timer = every > 0 ? setInterval(() => void this.reconcile(false).catch((error) => this.report(error)), every) : null
    try {
      await this.channel.connect(options)
    } finally {
      if (timer) clearInterval(timer)
    }
  }

  private report(error: unknown) {
    ;(this.options.onError ?? ((value: unknown) => console.error('agent runner:', value)))(error)
  }
}

/** Reads the runner settings Agent Workspace hands out (AGENT_WORKSPACE_*) from the environment. */
export function runnerSettingsFromEnv(env: Record<string, string | undefined> = process.env) {
  const need = (name: string) => {
    const value = env[name]
    if (!value) throw new Error(`${name} is not set`)
    return value
  }
  return {
    mcpUrl: need('AGENT_WORKSPACE_MCP_URL'),
    token: need('AGENT_WORKSPACE_TOKEN'),
    webhookSecret: env.AGENT_WORKSPACE_WEBHOOK_SECRET,
    handle: env.AGENT_WORKSPACE_HANDLE,
    harness: env.AGENT_WORKSPACE_RUNNER ?? 'custom',
  }
}
