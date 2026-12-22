// One answer while it is being worked on: its words as they are written, the
// steps behind it, and questions with buttons. Each `Runner` request has one;
// a channel adapter makes its own for each request it claims.

import { createHash, randomUUID } from 'node:crypto'

import { ToolError, unwrap, type ToolCaller } from './channel.ts'

/** How often, at most, the words written so far go out. */
const STREAM_MS = 400
/** The longest answer the server takes. */
const MAX_ANSWER_CHARS = 20_000
/** A claim is kept this often while a question waits (its lease is 15 minutes). */
const RENEW_MS = 4 * 60_000
/** A question is looked at again after this long, then less and less often; an event says at once. */
const ASK_AGAIN_MS = 5_000
const ASK_AGAIN_MOST_MS = 30_000

export type StepOptions = {
  /** Picks its icon: read, edit, run, search, web, message or think. */
  kind?: string
  /** What someone sees who opens it. */
  detail?: string
  /** `running` (the default), `done` or `failed`. */
  state?: 'running' | 'done' | 'failed'
}

export type AskOption = { id: string; label: string; style?: 'approve' | 'deny' }

export type AskOptions = {
  detail?: string
  /**
   * The buttons: words, or an id, a label and a style. Left out, an approval
   * has Approve and Decline, and a question takes a typed answer.
   */
  options?: readonly (string | AskOption)[]
  kind?: string
  /** Also take an answer in the person's own words. */
  allowText?: boolean
  /** Give up after this many seconds (at least 60). */
  timeoutSeconds?: number
  /**
   * It is a permission, for something on your computer or accounts: only
   * someone who manages you can give it. When whoever asked doesn't, the card
   * goes to your DM with someone who does; with no such DM the answer is `null`.
   */
  permission?: boolean
  /** Aborting it withdraws the question: it was settled some other way. */
  signal?: AbortSignal
}

/** What came back: the picked option or the typed words, and the account that answered. */
export type Answered = { answer: string; by: string | null }

export type LiveAnswerOptions = {
  tools: ToolCaller
  requestId: string
  generation: number
  /** Where the answer goes (`request.replyConversationId`). */
  conversationId: string
  /** Where a permission is asked for (`permissionPlace`), when it isn't there. */
  permissionIn?: string | null
  /** Aborts when a person presses Stop. */
  signal: AbortSignal
}

/**
 * Where to ask for a permission only someone who manages the agent can give:
 * undefined for the conversation itself (whoever asked manages it), the DM
 * with someone who does, or null when there is nobody to ask.
 */
export function permissionPlace(claim: { askedByManager?: boolean; managerConversationId?: string }): string | null | undefined {
  return claim.askedByManager === false ? (claim.managerConversationId ?? null) : undefined
}

/** An answer from a server that doesn't have a tool, or an argument of it, yet. */
export function unsupported(error: unknown): boolean {
  if (error instanceof ToolError) return /^(?:invalid|unknown)/.test(error.outcome)
  const code = (error as { code?: unknown } | null)?.code
  return code === -32601 || code === -32602
}

/** The server said no, which trying again won't change (a lost claim, a tool it doesn't have). */
function refused(error: unknown): boolean {
  return error instanceof ToolError ? !error.retryable : typeof (error as { code?: unknown } | null)?.code === 'number' && unsupported(error)
}

const pause = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms))

/** The id a step has when it isn't given one: the same title is the same step. */
export function stepIdOf(title: string): string {
  return `step:${createHash('sha256').update(title).digest('hex').slice(0, 16)}`
}

export class LiveAnswer {
  private readonly on: LiveAnswerOptions
  private words: string | null = null
  private shown = false
  private writing: Promise<void> | null = null
  private ended = false
  private readonly waiting = new Set<() => void>()

  constructor(options: LiveAnswerOptions) {
    this.on = options
  }

  /**
   * Shows the answer as you write it. Give the whole answer so far, as often
   * as you like: the newest goes out a few times a second, and never holds you
   * up. The finished answer takes its place.
   */
  stream(text: string): void {
    if (this.ended || !text) return
    this.words = text
    this.writing ??= this.write().finally(() => {
      this.writing = null
    })
  }

  private async write(): Promise<void> {
    while (this.words !== null && !this.ended) {
      const text = this.words.slice(0, MAX_ANSWER_CHARS)
      this.words = null
      try {
        this.shown = true
        await this.call('reply_stream', { ...this.claim(), text })
      } catch (error) {
        // A server without it, or a claim that is gone: the answer itself still comes.
        if (refused(error)) this.ended = true
      }
      if (this.words === null) return
      await pause(STREAM_MS)
    }
  }

  /** A message is about to take the place of what was streamed: nothing written before it goes out after it. */
  async settle(): Promise<void> {
    this.words = null
    await this.writing
  }

  /** A message has taken the place of what was streamed: it isn't shown as an answer still being written. */
  async clear(): Promise<void> {
    await this.settle()
    if (!this.shown || this.ended) return
    this.shown = false
    // The next words, or the answer, replace it if this doesn't get through.
    await this.call('reply_stream', { ...this.claim(), text: '' }).catch(() => undefined)
  }

  /** The answer is in, or won't come. */
  async end(): Promise<void> {
    this.ended = true
    await this.settle()
  }

  /**
   * One step of the work, shown while you work and folded into your answer.
   * Gives the step's id: name it again to change that step (an empty title
   * keeps the one it has). Keeps the claim.
   */
  async step(title: string, stepId?: string, options: StepOptions = {}): Promise<string> {
    const id = stepId ?? stepIdOf(title)
    const step = {
      id,
      ...(title && { title: title.slice(0, 200) }),
      ...(options.kind && { kind: options.kind }),
      ...(options.detail && { detail: options.detail.slice(0, 2_000) }),
      ...(options.state && { state: options.state }),
    }
    try {
      await this.call('reply_progress_report', { ...this.claim(), steps: [step] })
    } catch (error) {
      if (!unsupported(error)) throw error
      // A server from before steps: its line says the same.
      if (title && (!options.state || options.state === 'running')) await this.progress(title)
    }
    return id
  }

  /** One line saying what you are doing. Keeps the claim. */
  async progress(status: string): Promise<void> {
    await this.call('reply_progress_report', { ...this.claim(), status: status.slice(0, 200) })
  }

  /**
   * Asks whoever asked you, on a card with buttons in the conversation, and
   * waits. Gives the picked option (its id, or the words you gave), or with
   * `allowText` what was typed instead. `null` when there is no answer: a
   * person pressed Stop, or nobody answered in time. Take `null` as no.
   */
  async ask(title: string, options: AskOptions = {}): Promise<string | null> {
    return (await this.question(title, options))?.answer ?? null
  }

  /** `ask`, also saying who answered. It may outlive the answer: it waits on after `end`. */
  async question(title: string, options: AskOptions = {}): Promise<Answered | null> {
    const elsewhere = options.permission ? this.on.permissionIn : undefined
    if (elsewhere === null) return null
    const over = () => this.on.signal.aborted || options.signal?.aborted === true
    const kind = options.kind ?? 'approval'
    const offered =
      options.options ??
      (kind === 'approval'
        ? [
            { id: 'approve', label: 'Approve', style: 'approve' as const },
            { id: 'deny', label: 'Decline', style: 'deny' as const },
          ]
        : [])
    const given = new Map<string, string>()
    const buttons = offered.map((option, index) => {
      const whole = typeof option === 'string' ? { id: option, label: option } : option
      // The server takes ids of 40 characters: a longer one stays here.
      const button = typeof option === 'string' || whole.id.length > 40 ? { ...whole, id: `option-${index + 1}` } : whole
      given.set(button.id, whole.id)
      return button
    })
    const asking = {
      title,
      kind,
      allowText: options.allowText || !buttons.length,
      // With no request named, it asks whoever else is there.
      ...(elsewhere ? { conversationId: elsewhere } : { conversationId: this.on.conversationId, context: { replyRequestId: this.on.requestId } }),
      clientRequestId: `ask-${randomUUID()}`,
      ...(buttons.length && { options: buttons }),
      ...(options.detail && { detail: options.detail }),
      ...(options.timeoutSeconds !== undefined && {
        expiresInSeconds: Math.max(60, Math.min(Math.floor(options.timeoutSeconds), 604_800)),
      }),
    }
    let question = await this.keepTrying(() => this.call<Question>('request_create', asking))
    let renewAt = Date.now() + RENEW_MS
    let wait = ASK_AGAIN_MS
    while (question.status === 'open') {
      if (!over()) await this.answerOr(wait, options.signal)
      wait = Math.min(wait * 1.5, ASK_AGAIN_MOST_MS)
      if (over()) {
        // Stop may have withdrawn it already.
        await this.call('request_cancel', { requestId: question.id }).catch(() => undefined)
        return null
      }
      if (!this.ended && Date.now() >= renewAt) {
        renewAt = Date.now() + RENEW_MS
        try {
          await this.progress('Waiting for an answer')
        } catch (error) {
          if (refused(error)) return null // the claim is gone
        }
      }
      try {
        const value = await this.call<Question & { request?: Question }>('request_get', { requestId: question.id })
        question = value.request ?? value
      } catch (error) {
        if (refused(error)) return null
      }
    }
    // One that ran out carries the answer it was set to fall back to.
    if (question.status !== 'answered' && question.status !== 'expired') return null
    const picked = question.answer?.optionId
    const answer = picked ? (given.get(picked) ?? picked) : question.answer?.text
    return answer ? { answer, by: question.answeredBy ?? null } : null
  }

  /** Something may have been answered (a `request.*` event): whoever waits looks again. */
  lookAgain(): void {
    for (const wake of [...this.waiting]) wake()
  }

  private answerOr(ms: number, signal?: AbortSignal): Promise<void> {
    return new Promise((resolve) => {
      const wake = () => {
        clearTimeout(timer)
        this.waiting.delete(wake)
        this.on.signal.removeEventListener('abort', wake)
        signal?.removeEventListener('abort', wake)
        resolve()
      }
      const timer = setTimeout(wake, ms)
      this.waiting.add(wake)
      this.on.signal.addEventListener('abort', wake, { once: true })
      signal?.addEventListener('abort', wake, { once: true })
    })
  }

  private async keepTrying<T>(call: () => Promise<T>, attempts = 3): Promise<T> {
    for (let attempt = 1; ; attempt++) {
      try {
        return await call()
      } catch (error) {
        if (refused(error) || attempt >= attempts) throw error
        await pause(500 * attempt)
      }
    }
  }

  private claim() {
    return { requestId: this.on.requestId, generation: this.on.generation }
  }

  private async call<T = unknown>(name: string, args: Record<string, unknown>): Promise<T> {
    return unwrap<T>(await this.on.tools.callTool(name, args))
  }
}

type Question = { id: string; status: string; answeredBy?: string | null; answer?: { optionId?: string | null; text?: string | null } | null }
