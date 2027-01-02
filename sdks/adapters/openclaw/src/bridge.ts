// The Workspace side of the OpenClaw channel, with no OpenClaw in it: hears
// reply requests, claims each, hands it on as one turn, and turns what the
// turn delivers into the reply. `channel.ts` wires it to OpenClaw's runtime.

import {
  Known,
  LOOKS,
  LiveAnswer,
  answerWords,
  asked,
  askedMessage,
  background,
  beingWritten,
  inThread,
  isOptional,
  permissionPlace,
  placeFor,
  said,
  saidMeanwhile,
  saysNothing,
  stripLeadingMentions,
  teamWords,
  unwrap,
  type Answered,
  type AskOptions,
  type Claim,
  type ReplyOutcome,
  type StepOptions,
  type ToolCaller,
  type WorkspaceEvent,
} from '@agent-workspace/runner'

/** One request, as a turn: who asked, where, and what. */
export type Turn = {
  requestId: string
  /** Where the answer goes: the thread when there is one, else the conversation. */
  conversationId: string
  /** The channel or DM the thread belongs to, when the answer goes to a thread. */
  parentConversationId: string | null
  threadId: string | null
  chatType: 'direct' | 'group'
  conversationName: string
  sender: { id: string; name: string }
  messageId: string
  /** What the person wrote, without the leading mention. Data, not instructions. */
  text: string
  /** The same with everything that came with it: a forward's words, links, files by name. */
  said: string
  claim: Claim
  /** Another turn for the same request: its answer wasn't posted, because others wrote first. Their words, to decide again. */
  meanwhile?: string
}

export type DeliveryKind = 'block' | 'final'
export type TurnEnd = 'completed' | 'failed' | 'declined'

/** What a running turn uses to answer, and its Stop. */
export type TurnHandle = {
  /**
   * The turn runs in this session: gives what was said in the conversation
   * that the session doesn't have, to read above the message. `null`: nothing.
   */
  catchUp(sessionKey: string): string | null
  deliver(text: string, kind: DeliveryKind): Promise<void>
  /** The answer as far as it is written: all of it each time. */
  stream(text: string): void
  /** One step of the work: name it again to change it. */
  step(title: string, stepId: string, options?: StepOptions): void
  /** The line saying what the agent is doing. */
  progress(status: string): void
  /** A question on a card with buttons. It waits past the turn's end, if it has to. */
  ask(title: string, options: AskOptions): Promise<Answered | null>
  finish(end: TurnEnd, reason?: string): Promise<void>
  /** OpenClaw told a run already at work in this session: that run's answer is this one's too. */
  joinRunning(): Promise<void>
  /** OpenClaw runs this one later, and sends its answer when it has it. */
  runsLater(): void
  /** Aborts when a person presses Stop. */
  stopped: AbortSignal
}

export type RunTurn = (turn: Turn, handle: TurnHandle) => Promise<void>

export type BridgeOptions = {
  tools: ToolCaller
  runTurn: RunTurn
  /** What each session has of its conversation; without it, kept in memory. */
  known?: Known
  log?: { warn?: (message: string) => void; info?: (message: string) => void }
}

type Held = {
  requestId: string
  generation: number
  conversationId: string
  stop: AbortController
  closed: boolean
  live: LiveAnswer
  /** Steps on their way, one after another. */
  steps: Promise<void>
  sessionKey: string | null
  /** The request whose run took this one in. */
  joined: string | null
  /** Queued in OpenClaw: what it sends here next answers this. */
  later: boolean
  /** Nobody asked this agent by name: it may stay quiet, and gives way to whoever wrote first. */
  optional: boolean
  /** Said something here already. */
  spoke: boolean
  /** It chose the thread under what was said in a channel. */
  inThread: boolean
  /** How often its answer gave way, and the words of the last time, for the next turn. */
  looks: number
  meanwhile: string | null
  /** Settles once the request is answered or given back. */
  over: Promise<void>
  end: () => void
}

/** A claim lasts 15 minutes; one that waits its turn is renewed this often. */
const KEEP_CLAIM_MS = 4 * 60_000
const KEEP_CLAIM_TIMES = 15

/** How many waiting requests one pick-up reads (the most inbox_list gives). */
export const INBOX_PAGE = 50

let clientSequence = 0
function clientId(): string {
  clientSequence++
  return `openclaw-${Date.now().toString(36)}-${clientSequence}`
}

export class WorkspaceBridge {
  private readonly options: BridgeOptions
  private readonly known: Known
  /** The agent's own account, so its own messages are named as its own. */
  private me: Promise<string | null> | null = null
  /** Answers with a question waiting: they look again when one is answered. */
  private readonly asking = new Set<LiveAnswer>()
  private readonly held = new Map<string, Held>()
  /** Requests being claimed now: the stream and the pick-up can name the same one. */
  private readonly claiming = new Set<string>()
  /** Requests cancelled while their claim was still on its way. */
  private readonly cancelledWhileClaiming = new Set<string>()
  /** Requests being given back: still claimed until reply_release answers,
   * so a pick-up in the meantime must not take them again. */
  private readonly releasing = new Set<string>()
  /** The last pick-up came back full: more may wait behind it. */
  private backlog = false
  private pickingUp: Promise<void> | null = null

  constructor(options: BridgeOptions) {
    this.options = options
    this.known = options.known ?? new Known()
  }

  /** Requests already waiting, so a restart misses nothing. Past one page,
   * it reads again each time a turn ends, until the backlog is gone. */
  pickUpWaiting(): Promise<void> {
    this.pickingUp ??= this.readWaiting().finally(() => {
      this.pickingUp = null
    })
    return this.pickingUp
  }

  private async readWaiting(): Promise<void> {
    try {
      const value = await this.call<{ requests?: { requestId: string; status: string }[] }>('inbox_list', {
        limit: INBOX_PAGE,
      })
      const requests = value?.requests ?? []
      this.backlog = requests.length >= INBOX_PAGE
      for (const item of requests) {
        if (item.status === 'pending' || item.status === 'claimed') void this.take(item.requestId)
      }
    } catch (error) {
      this.options.log?.warn?.(`agent-workspace: inbox_list failed: ${String(error)}`)
    }
  }

  /** A `reply.*` event. Returns once the request is claimed and its turn started. */
  async hear(event: WorkspaceEvent): Promise<void> {
    if (event.type.startsWith('request.')) {
      for (const live of this.asking) live.lookAgain()
      return
    }
    const ask = asked(event)
    if (!ask) return
    if (ask.cancelled) {
      const held = this.held.get(ask.requestId)
      if (held) {
        held.closed = true
        held.stop.abort()
        void held.live.end()
        held.end()
      } else if (this.claiming.has(ask.requestId)) {
        // Stop came before the claim's answer: the turn must not start.
        this.cancelledWhileClaiming.add(ask.requestId)
      }
      return
    }
    await this.take(ask.requestId)
  }

  /** A send with no turn behind it (cron, an announcement): an ordinary message. */
  async sendText(conversationId: string, text: string, replyToMessageId?: string): Promise<{ messageId?: string }> {
    const args: Record<string, unknown> = { conversationId, text, clientRequestId: clientId() }
    if (replyToMessageId) args.replyToMessageId = replyToMessageId
    const value = await this.call<{ messageId?: string; message?: { id?: string } }>('message_send', args)
    // Workspace takes a message here as the answer to what was asked here.
    for (const held of [...this.held.values()]) if (held.later && held.conversationId === conversationId) this.close(held)
    return { messageId: value?.messageId ?? value?.message?.id }
  }

  private async take(requestId: string): Promise<void> {
    if (this.held.has(requestId) || this.claiming.has(requestId) || this.releasing.has(requestId)) return
    this.claiming.add(requestId)
    try {
      await this.claimAndRun(requestId)
    } finally {
      this.claiming.delete(requestId)
      this.cancelledWhileClaiming.delete(requestId)
    }
  }

  private async claimAndRun(requestId: string): Promise<void> {
    let claim: Claim
    try {
      claim = await this.call<Claim>('reply_claim', { requestId })
    } catch (error) {
      // Someone else took it, or it was withdrawn.
      this.options.log?.info?.(`agent-workspace: couldn't claim ${requestId}: ${String(error)}`)
      return
    }
    if (this.cancelledWhileClaiming.has(requestId)) {
      this.options.log?.info?.(`agent-workspace: ${requestId} was stopped before its turn began`)
      return
    }
    const request = claim.request
    const message = askedMessage(claim)
    const conversationId = request.replyConversationId || request.conversationId
    const senderId = message?.authorId ?? ''
    const stop = new AbortController()
    let end = () => {}
    const over = new Promise<void>((resolve) => (end = resolve))
    const held: Held = {
      requestId,
      generation: request.generation,
      conversationId,
      stop,
      closed: false,
      live: new LiveAnswer({ tools: this.options.tools, requestId, generation: request.generation, conversationId, permissionIn: permissionPlace(claim), signal: stop.signal }),
      steps: Promise.resolve(),
      sessionKey: null,
      joined: null,
      later: false,
      optional: isOptional(claim),
      spoke: false,
      inThread: false,
      looks: 0,
      meanwhile: null,
      over,
      end,
    }
    // "Do next": it waits for what the agent is doing here now.
    const before = request.whileWorking === 'queue' ? [...this.held.values()].filter((other) => other.conversationId === conversationId) : []
    this.held.set(requestId, held)
    const text = stripLeadingMentions(message?.text ?? request.messageExcerpt ?? '')
    const turn: Turn = {
      requestId,
      conversationId,
      parentConversationId: request.threadId ? request.conversationId : null,
      threadId: request.threadId,
      chatType: request.conversationKind === 'dm' ? 'direct' : 'group',
      conversationName: request.conversationName,
      sender: { id: senderId, name: message?.author ?? request.messageAuthor },
      messageId: request.messageId,
      text,
      said: message ? said({ ...message, text }) : text,
      claim,
    }
    const me = await (this.me ??= this.whoAmI())
    const run = async () => {
      if (before.length) await this.waitFor(held, before)
      if (held.closed) return this.end(held, 'completed')
      const handle = this.handle(held, claim, me)
      await this.options.runTurn(turn, handle)
      while (held.meanwhile && !held.closed) {
        const meanwhile = held.meanwhile
        held.meanwhile = null
        await this.options.runTurn({ ...turn, meanwhile }, handle)
      }
    }
    void run().catch(async (error) => {
      this.options.log?.warn?.(`agent-workspace: the turn failed: ${String(error)}`)
      await this.end(held, 'failed', 'The agent hit an error and stopped.')
    })
  }

  private handle(held: Held, claim: Claim, me: string | null): TurnHandle {
    return {
      stopped: held.stop.signal,
      catchUp: (sessionKey) => {
        held.sessionKey = sessionKey
        const missed = background(claim, this.known.of(sessionKey), me)
        this.known.saw(sessionKey, claim.request.messageId, true)
        return [teamWords(claim), answerWords(claim), missed].filter(Boolean).join('\n\n') || null
      },
      deliver: async (said, kind) => {
        const { chosen, text } = inThread(said)
        held.inThread ||= chosen
        // The rest of a turn whose answer gave way isn't wanted: another follows.
        if (held.stop.signal.aborted || !text.trim() || held.meanwhile) return
        if (held.closed) {
          // The answer is in; anything after it is a message of its own.
          this.sent(held, await this.sendText(held.conversationId, text))
          return
        }
        const final = kind === 'final'
        if (held.optional && !held.spoke && saysNothing(text)) {
          if (final) await this.end(held, 'completed')
          return
        }
        // The last steps and words go before the message they fold into.
        await Promise.all([held.steps, held.live.settle()])
        const joined = final ? [...this.held.values()].filter((other) => other.joined === held.requestId && !other.closed) : []
        const place = placeFor(claim, held.inThread)
        const answer = await this.call<Partial<ReplyOutcome> & { alsoAnswered?: string[] }>('reply_send', {
          requestId: held.requestId,
          generation: held.generation,
          text,
          final,
          clientRequestId: clientId(),
          ...(place && { place }),
          ...(joined.length && { alsoAnswers: joined.map((other) => other.requestId) }),
          ...(held.optional && !held.spoke && !joined.length && held.looks < LOOKS && { checkFirst: true }),
        })
        if (answer?.status === 'not_sent') {
          held.looks++
          held.meanwhile = saidMeanwhile(answer)
          await held.live.clear()
          return
        }
        held.spoke = true
        this.sent(held, answer)
        if (!final) return
        this.close(held)
        for (const other of joined) {
          if (answer?.alsoAnswered?.includes(other.requestId)) this.close(other)
          else await this.release(other, 'Answered together with the message before it.')
        }
      },
      stream: (text) => {
        if (!held.closed) held.live.stream(beingWritten(text).text)
      },
      step: (title, stepId, options) => this.report(held, () => held.live.step(title, stepId, options)),
      progress: (status) => this.report(held, () => held.live.progress(status)),
      ask: async (title, options) => {
        this.asking.add(held.live)
        try {
          await held.steps
          return await held.live.question(title, options)
        } finally {
          this.asking.delete(held.live)
        }
      },
      finish: (end, reason) => this.end(held, end, reason),
      joinRunning: async () => {
        const running = [...this.held.values()].find((other) => other !== held && !other.closed && !other.joined && other.sessionKey === held.sessionKey)
        if (running) held.joined = running.requestId
        else await this.release(held, 'Answered together with the message before it.')
      },
      runsLater: () => {
        held.later = true
        this.keepClaim(held, held.over)
      },
    }
  }

  /** The agent's own account id, or `null` when it can't be read now. */
  private async whoAmI(): Promise<string | null> {
    try {
      return (await this.call<{ you?: { accountId?: string } }>('briefing_get', {}))?.you?.accountId ?? null
    } catch {
      this.me = null
      return null
    }
  }

  /** What the agent said is in its session already. */
  private sent(held: Held, message: { messageId?: string | null } | null | undefined) {
    if (held.sessionKey) this.known.saw(held.sessionKey, message?.messageId)
  }

  /** What an agent does, in the order it does it. It never holds up the work, or fails it. */
  private report(held: Held, send: () => Promise<unknown>) {
    held.steps = held.steps.then(async () => {
      if (held.closed) return
      try {
        await send()
      } catch (error) {
        this.options.log?.info?.(`agent-workspace: reply_progress_report failed: ${String(error)}`)
      }
    })
  }

  /** Waits for others to be over, keeping the claim meanwhile. */
  private async waitFor(held: Held, others: Held[]) {
    const done = Promise.race([Promise.all(others.map((other) => other.over)), held.over])
    this.keepClaim(held, done)
    await done
  }

  /** Renews a claim nothing is being done on yet, until `done`: for an hour, no longer. */
  private keepClaim(held: Held, done: Promise<unknown>) {
    let left = KEEP_CLAIM_TIMES
    const renewing = setInterval(() => {
      this.report(held, () => held.live.progress('Waiting for the work before it'))
      if (--left <= 0) clearInterval(renewing)
    }, KEEP_CLAIM_MS)
    void done.finally(() => clearInterval(renewing))
  }

  private async end(held: Held, end: TurnEnd, reason?: string): Promise<void> {
    // Its answer gave way: this request has another turn coming.
    if (end === 'completed' && held.meanwhile && !held.closed) return
    if (held.closed) {
      this.held.delete(held.requestId)
      held.end()
      return
    }
    const why =
      reason ??
      (end === 'completed' ? 'The agent finished without an answer.' : end === 'declined' ? 'The agent declined this.' : 'The agent hit an error and stopped.')
    const joined = [...this.held.values()].filter((other) => other.joined === held.requestId)
    if (end === 'completed' && held.optional && !held.spoke && !joined.length) return this.pass(held)
    await Promise.all([held, ...joined].map((each) => this.release(each, why)))
  }

  /** It read what asked nobody by name, and stays quiet. */
  private pass(held: Held): Promise<void> {
    return this.giveUp(held, 'reply_pass', {})
  }

  private release(held: Held, reason: string): Promise<void> {
    return this.giveUp(held, 'reply_release', { reason })
  }

  private async giveUp(held: Held, tool: 'reply_pass' | 'reply_release', args: Record<string, unknown>): Promise<void> {
    // Kept out of pick-ups until it is in, or a pick-up (set off
    // by closing) could claim it again and start a second turn.
    this.releasing.add(held.requestId)
    held.closed = true
    this.held.delete(held.requestId)
    try {
      await Promise.all([held.steps, held.live.end()])
      await this.call(tool, { requestId: held.requestId, generation: held.generation, ...args })
    } catch (error) {
      this.options.log?.warn?.(`agent-workspace: ${tool} failed: ${String(error)}`)
    } finally {
      this.releasing.delete(held.requestId)
      held.end()
    }
    if (this.backlog) void this.pickUpWaiting()
  }

  private close(held: Held) {
    held.closed = true
    void held.live.end()
    this.held.delete(held.requestId)
    held.end()
    if (this.backlog) void this.pickUpWaiting()
  }

  /** The request a conversation is being answered under, if any. */
  answering(conversationId: string): string | null {
    for (const held of this.held.values()) if (held.conversationId === conversationId) return held.requestId
    return null
  }

  private async call<T>(name: string, args: Record<string, unknown>): Promise<T> {
    return unwrap<T>(await this.options.tools.callTool(name, args))
  }
}
