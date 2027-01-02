import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { test } from 'node:test'

import { INBOX_PAGE, WorkspaceBridge, type Turn, type TurnHandle } from '../src/bridge.ts'
import { CHANNEL, agentWorkspaceChannelPlugin, normalizeTarget, sendText, startAccount, type ResolvedAccount } from '../src/channel.ts'
import { calls } from './stubs/openclaw.ts'

const envelope = JSON.parse(readFileSync(new URL('../../../fixtures/delivery/envelope.json', import.meta.url), 'utf8'))
const CONVERSATION: string = envelope.data.conversationId
const MESSAGE: string = envelope.data.messageId
const ASKER: string = envelope.actor.accountId

let sequence = 0

/** The fixture's envelope as a `reply.*` event, the way the stream carries it. */
function replyEvent(type: string, requestId: string) {
  sequence++
  return {
    ...envelope,
    type,
    id: `evt-${sequence}`,
    cursor: `c-${sequence}`,
    reason: 'reply_required',
    data: { ...envelope.data, thing: { kind: 'reply_request', id: requestId } },
  }
}

class FakeWorkspace {
  calls: { name: string; args: Record<string, any> }[] = []
  readonly waiting: { requestId: string; status: string }[]
  /** Added to every claim: its request, and what was said. */
  asked: Record<string, unknown> = {}
  said: Record<string, any>[] = [{ id: MESSAGE, author: 'Ada', authorId: ASKER, text: '@helper what is left?' }]
  /** Added to every claim, beside its request. */
  claimed: Record<string, unknown> = {}
  /** What a card is answered with, once it is. */
  answer: Record<string, unknown> | null = null
  /** What others wrote before an answer that looks first, one look each. */
  wroteFirst: string[] = []
  constructor(waiting: { requestId: string; status: string }[] = []) {
    this.waiting = waiting
  }

  async callTool(name: string, args: Record<string, unknown>) {
    this.calls.push({ name, args: { ...args } })
    if (name === 'inbox_list') return ok({ requests: this.waiting })
    if (name === 'reply_claim') {
      return ok({
        request: {
          requestId: args.requestId,
          generation: 4,
          conversationId: CONVERSATION,
          replyConversationId: CONVERSATION,
          conversationKind: 'channel',
          conversationName: 'launch',
          messageId: MESSAGE,
          messageAuthor: 'Ada',
          messageExcerpt: '@helper what is left?',
          threadId: null,
          ...this.asked,
        },
        recentMessages: this.said,
        instructions: '',
        session: null,
        ...this.claimed,
      })
    }
    if (name === 'briefing_get') return ok({ you: { accountId: 'account-helper' } })
    if (name === 'file_link_get') return ok({ url: `data:text/plain,${args.fileId}`, name: 'board.png', contentType: 'image/png' })
    if (name === 'request_create') return ok({ id: 'question-1', status: 'open' })
    if (name === 'request_get') return ok({ id: 'question-1', ...(this.answer ?? { status: 'open' }) })
    if (name === 'reply_send' && args.checkFirst && this.wroteFirst.length) {
      const text = this.wroteFirst.shift()
      return ok({ requestId: args.requestId, status: 'not_sent', messageId: null, saidSince: [{ id: 'o', author: 'Rook', authorId: 'rook', text }] })
    }
    if (name === 'reply_send' && args.alsoAnswers) return ok({ messageId: `m${this.calls.length}`, alsoAnswered: args.alsoAnswers })
    if (name === 'reply_send' || name === 'message_send') return ok({ messageId: `m${this.calls.length}` })
    return ok({})
  }

  named(name: string) {
    return this.calls.filter((call) => call.name === name).map((call) => call.args)
  }
}

function ok(value: unknown) {
  return { outcome: 'ok', value }
}

const settle = () => new Promise((resolve) => setTimeout(resolve, 10))

function bridgeWith(runTurn: (turn: Turn, handle: TurnHandle) => Promise<void>) {
  const workspace = new FakeWorkspace()
  return { workspace, bridge: new WorkspaceBridge({ tools: workspace, runTurn }) }
}

test('a request becomes one turn from the person who asked', async () => {
  const turns: Turn[] = []
  const { workspace, bridge } = bridgeWith(async (turn) => {
    turns.push(turn)
    await new Promise(() => {}) // still running
  })
  await bridge.hear(replyEvent('reply.requested', 'r1'))
  await bridge.hear(replyEvent('reply.requested', 'r1'))
  await bridge.hear({ ...envelope, id: 'not-a-reply' })

  assert.equal(workspace.named('reply_claim').length, 1)
  assert.equal(turns.length, 1)
  assert.deepEqual(
    { text: turns[0].text, chatType: turns[0].chatType, sender: turns[0].sender, conversationId: turns[0].conversationId },
    { text: 'what is left?', chatType: 'group', sender: { id: ASKER, name: 'Ada' }, conversationId: CONVERSATION },
  )
  assert.equal(bridge.answering(CONVERSATION), 'r1')
})

test('a request heard twice at once (the stream and the pick-up) is claimed once', async () => {
  const turns: Turn[] = []
  const { workspace, bridge } = bridgeWith(async (turn) => {
    turns.push(turn)
    await new Promise(() => {}) // still running
  })
  await Promise.all([bridge.hear(replyEvent('reply.requested', 'r9')), bridge.hear(replyEvent('reply.requested', 'r9'))])

  assert.equal(workspace.named('reply_claim').length, 1)
  assert.equal(turns.length, 1)
})

test('blocks go out as they come, the final closes the request, the work shows before both', async () => {
  const { workspace, bridge } = bridgeWith(async (_turn, handle) => {
    handle.progress('Working')
    handle.step('Read the board', 't1', { kind: 'read' })
    await handle.deliver('Looking now.', 'block')
    await handle.deliver('Two tasks are left.', 'final')
    await handle.deliver('Also: one is blocked.', 'final')
    await handle.finish('completed')
  })
  await bridge.hear(replyEvent('reply.requested', 'r1'))
  await settle()

  assert.deepEqual(
    workspace.named('reply_send').map((a) => [a.text, a.final, a.requestId, a.generation]),
    [
      ['Looking now.', false, 'r1', 4],
      ['Two tasks are left.', true, 'r1', 4],
    ],
  )
  assert.deepEqual(workspace.named('message_send').map((a) => [a.conversationId, a.text]), [[CONVERSATION, 'Also: one is blocked.']])
  assert.deepEqual(workspace.named('reply_progress_report').map((a) => a.status ?? a.steps[0]), ['Working', { id: 't1', title: 'Read the board', kind: 'read' }])
  assert.ok(workspace.calls.findIndex((c) => c.args.steps) < workspace.calls.findIndex((c) => c.name === 'reply_send'))
  assert.deepEqual(workspace.named('reply_release'), [])
  assert.equal(bridge.answering(CONVERSATION), null)
})

test('a turn with no answer, a failure or a refusal gives the request back', async () => {
  const ends: ('completed' | 'failed' | 'declined')[] = ['completed', 'failed', 'declined']
  const { workspace, bridge } = bridgeWith(async (_turn, handle) => {
    await handle.finish(ends.shift()!)
  })
  for (const id of ['r1', 'r2', 'r3']) await bridge.hear(replyEvent('reply.requested', id))
  await settle()
  const { bridge: throwing, workspace: thrown } = bridgeWith(async () => {
    throw new Error('boom')
  })
  await throwing.hear(replyEvent('reply.requested', 'r4'))
  await settle()

  assert.deepEqual(
    workspace.named('reply_release').map((a) => a.requestId),
    ['r1', 'r2', 'r3'],
  )
  assert.equal(thrown.named('reply_release')[0].reason, 'The agent hit an error and stopped.')
})

test('what names nobody may be left alone, and an answer to it gives way to whoever wrote first', async () => {
  const answers = ['NOTHING_TO_ADD', 'The disk is full.', 'It fills up again on Sunday.']
  const heard: (string | null)[] = []
  const { workspace, bridge } = bridgeWith(async (turn, handle) => {
    heard.push(turn.meanwhile ?? handle.catchUp('s1'))
    await handle.deliver(answers.shift()!, 'final')
    await handle.finish('completed')
  })
  workspace.asked = { required: false }
  workspace.claimed = { instructions: 'Judge for yourself.' }
  await bridge.hear(replyEvent('reply.requested', 'r1'))
  await settle()
  assert.match(heard[0]!, /Judge for yourself\./)
  assert.deepEqual(workspace.named('reply_pass'), [{ requestId: 'r1', generation: 4 }])

  workspace.wroteFirst = ['The disk was full.']
  await bridge.hear(replyEvent('reply.requested', 'r2'))
  await settle()
  assert.match(heard[2]!, /The disk was full\./)
  assert.deepEqual(workspace.named('reply_send').map((a) => a.text), ['The disk is full.', 'It fills up again on Sunday.'])
  assert.deepEqual(workspace.named('reply_release'), [])
  assert.equal(bridge.answering(CONVERSATION), null)
})

test('it opens the thread for work and stays there', async () => {
  const turns = [['IN_THREAD I\'ll rework it.', 'Reworked.'], ['IN_THREAD The long version.'], ['Two are left.']]
  let heard: string | null = null
  const { workspace, bridge } = bridgeWith(async (_turn, handle) => {
    heard ??= handle.catchUp('s1')
    handle.stream('IN_THR')
    const said = turns.shift()!
    for (const text of said.slice(0, -1)) await handle.deliver(text, 'block')
    await handle.deliver(said.at(-1)!, 'final')
  })
  workspace.claimed = { answerGoesIn: 'channel' }
  for (const id of ['r1', 'r2', 'r3']) {
    await bridge.hear(replyEvent('reply.requested', id))
    await settle()
  }
  assert.match(heard!, /context: \{"replyRequestId": "r1"\}/)
  assert.deepEqual(
    workspace.named('reply_send').map((a) => [a.text, a.final, a.place]),
    [
      ["I'll rework it.", false, 'thread'],
      ['Reworked.', true, 'thread'],
      ['The long version.', true, 'thread'],
      ['Two are left.', true, undefined],
    ],
  )
  assert.deepEqual(workspace.named('reply_stream'), [])
})

test('Stop aborts the turn and nothing more is sent for it', async () => {
  let stopped: AbortSignal | undefined
  let late: (() => Promise<void>) | undefined
  const { workspace, bridge } = bridgeWith(async (_turn, handle) => {
    stopped = handle.stopped
    late = async () => {
      await handle.deliver('Too late', 'final')
      await handle.finish('completed')
    }
  })
  await bridge.hear(replyEvent('reply.requested', 'r1'))
  await bridge.hear(replyEvent('reply.cancelled', 'r1'))
  await late!()

  assert.equal(stopped!.aborted, true)
  assert.deepEqual(workspace.named('reply_send'), [])
  assert.deepEqual(workspace.named('message_send'), [])
  assert.deepEqual(workspace.named('reply_release'), [])
})

test('whoever Workspace asks it for is answered: it keeps no list of its own', async () => {
  const turns: Turn[] = []
  const { workspace, bridge } = bridgeWith(async (turn) => void turns.push(turn))
  await bridge.hear(replyEvent('reply.requested', 'r1'))
  assert.equal(turns.length, 1)
  assert.deepEqual(workspace.named('reply_release'), [])
})

// ---------------------------------------------------------------------------
// The OpenClaw side, against a stand-in host runtime.

function account(overrides: Partial<ResolvedAccount> = {}): ResolvedAccount {
  return {
    accountId: 'default',
    enabled: true,
    configured: true,
    mcpUrl: 'https://workspace.example/api/v1/mcp',
    token: 'test-token',
    cursorFile: null,
    ...overrides,
  }
}

function hostRuntime(admission = 'dispatch') {
  const seen: { ingress?: any; context?: any; dispatch?: any } = {}
  return {
    seen,
    runtime: {
      inbound: {
        ingress: {
          resolveStable: async (params: Record<string, unknown>) => {
            seen.ingress = params
            return { ingress: { admission } }
          },
        },
        buildContext: (params: Record<string, unknown>) => {
          seen.context = params
          return { built: true }
        },
        dispatch: async (params: any) => {
          seen.dispatch = params
          await params.delivery.deliver({ text: 'Thinking it over' }, { kind: 'block' })
          await params.delivery.deliver({ text: 'Two tasks are left.' }, { kind: 'final' })
          return { admission: { kind: 'dispatch' }, dispatched: true, dispatchResult: { deferredToActiveRun: false } }
        },
      },
    },
  }
}

type Run = (params: any) => Promise<Record<string, unknown> | void>

async function runAccount(admission = 'dispatch', waiting: { requestId: string; status: string }[] = [], run?: Run) {
  const workspace = new FakeWorkspace(waiting)
  const handlers: ((event: any) => unknown)[] = []
  const channel = {
    on: (_pattern: string, handler: (event: any) => unknown) => void handlers.push(handler),
    connect: ({ signal }: { signal?: AbortSignal }) => new Promise<void>((resolve) => signal?.addEventListener('abort', () => resolve())),
  }
  const statuses: Record<string, unknown>[] = []
  const abort = new AbortController()
  const { seen, runtime } = hostRuntime(admission)
  if (run) {
    runtime.inbound.dispatch = async (params: any) => {
      seen.dispatch = params
      return { admission: { kind: 'dispatch' }, dispatched: true, dispatchResult: {}, ...(await run(params)) }
    }
  }
  const running = startAccount(
    {
      cfg: {},
      accountId: 'default',
      account: account(),
      abortSignal: abort.signal,
      setStatus: (next) => void statuses.push(next),
      channelRuntime: runtime,
    },
    () => ({ tools: workspace, channel: channel as any }),
  )
  await settle()
  return { workspace, handlers, statuses, seen, abort, running }
}

test('a request runs as one OpenClaw turn and its final answers it', async () => {
  const { workspace, handlers, statuses, seen, abort, running } = await runAccount()
  await handlers[0](replyEvent('reply.requested', 'r1'))
  await settle()
  const sent = await sendText({ cfg: {}, to: `agent-workspace:${CONVERSATION}`, text: 'Daily summary' })
  abort.abort()
  await running

  assert.equal(seen.ingress.subject.stableId, ASKER)
  assert.equal(seen.ingress.dmPolicy, 'open')
  assert.match(seen.context.message.bodyForAgent, /\n\n\[New message\]\nwhat is left\?$/)
  assert.equal(seen.context.extra.CommandInterpretationSuppressed, true)
  assert.equal(seen.dispatch.channel, CHANNEL)
  assert.ok(seen.dispatch.replyOptions.abortSignal instanceof AbortSignal)
  assert.deepEqual(
    workspace.named('reply_send').map((a) => [a.text, a.final]),
    [
      ['Thinking it over', false],
      ['Two tasks are left.', true],
    ],
  )
  assert.deepEqual(workspace.named('reply_release'), [])
  assert.ok(sent.messageId)
  assert.equal(workspace.named('message_send')[0].text, 'Daily summary')
  assert.deepEqual(statuses.map((s) => s.lifecycle), ['starting', 'ready', 'stopped'])
})

test('a turn the host turns away gives the request back, and waiting ones are picked up', async () => {
  const { workspace, abort, running, handlers } = await runAccount('drop', [
    { requestId: 'w1', status: 'pending' },
    { requestId: 'w2', status: 'answered' },
  ])
  await handlers[0](replyEvent('reply.requested', 'r1'))
  await settle()
  abort.abort()
  await running

  assert.deepEqual(workspace.named('reply_claim').map((a) => a.requestId), ['w1', 'r1'])
  assert.deepEqual(workspace.named('reply_release').map((a) => a.requestId).sort(), ['r1', 'w1'])
  assert.deepEqual(workspace.named('reply_send'), [])
})

test('past one page of waiting requests, each finished turn reads the inbox again', async () => {
  // The inbox answers at most a page; answered requests leave it.
  const backlog = Array.from({ length: INBOX_PAGE + 3 }, (_, i) => ({ requestId: `w${i}`, status: 'pending' }))
  const workspace = new FakeWorkspace()
  const answered = new Set<string>()
  const callTool = workspace.callTool.bind(workspace)
  workspace.callTool = async (name: string, args: Record<string, unknown>) => {
    if (name === 'inbox_list') {
      workspace.calls.push({ name, args: { ...args } })
      return ok({ requests: backlog.filter((item) => !answered.has(item.requestId)).slice(0, Number(args.limit ?? 20)) })
    }
    return callTool(name, args)
  }
  const bridge = new WorkspaceBridge({
    tools: workspace,
    runTurn: async (turn, handle) => {
      await settle()
      answered.add(turn.requestId)
      await handle.deliver('Done.', 'final')
    },
  })
  await bridge.pickUpWaiting()
  for (let i = 0; i < 10 && answered.size < backlog.length; i++) await settle()

  assert.equal(workspace.named('inbox_list')[0].limit, INBOX_PAGE)
  assert.equal(answered.size, backlog.length)
  assert.equal(new Set(workspace.named('reply_claim').map((a) => a.requestId)).size, backlog.length)
})

test('a Stop that arrives while the claim is on its way starts no turn', async () => {
  const workspace = new FakeWorkspace([{ requestId: 'w1', status: 'pending' }])
  let answerClaim: () => void = () => {}
  const callTool = workspace.callTool.bind(workspace)
  workspace.callTool = async (name: string, args: Record<string, unknown>) => {
    if (name === 'reply_claim') await new Promise<void>((resolve) => (answerClaim = resolve))
    return callTool(name, args)
  }
  const turns: string[] = []
  const bridge = new WorkspaceBridge({ tools: workspace, runTurn: async (turn) => void turns.push(turn.requestId) })
  await bridge.pickUpWaiting()
  await settle()
  await bridge.hear(replyEvent('reply.cancelled', 'w1'))
  answerClaim()
  await settle()

  assert.deepEqual(turns, [])
  assert.deepEqual(workspace.named('reply_send'), [])
})

test('the plugin, its manifest and its package agree', () => {
  const manifest = JSON.parse(readFileSync(new URL('../openclaw.plugin.json', import.meta.url), 'utf8'))
  const pkg = JSON.parse(readFileSync(new URL('../package.json', import.meta.url), 'utf8'))
  assert.deepEqual(manifest.channels, [CHANNEL])
  assert.equal(pkg.openclaw.channel.id, CHANNEL)
  assert.equal((agentWorkspaceChannelPlugin as any).base.id, CHANNEL)
  assert.equal(normalizeTarget(`agent-workspace:${CONVERSATION.toUpperCase()}`), CONVERSATION)
  assert.equal(normalizeTarget('#general'), undefined)
})

test('a request being given back is not picked up again before the release is in', async () => {
  // A full page waits, so ending a turn reads the inbox again; the released
  // request is still listed as claimed until reply_release answers.
  const waiting = Array.from({ length: INBOX_PAGE }, (_, i) => ({ requestId: `w${i}`, status: 'claimed' }))
  const workspace = new FakeWorkspace(waiting)
  let answerRelease: () => void = () => {}
  const callTool = workspace.callTool.bind(workspace)
  workspace.callTool = async (name: string, args: Record<string, unknown>) => {
    if (name === 'reply_release' && args.requestId === 'w0') await new Promise<void>((resolve) => (answerRelease = resolve))
    return callTool(name, args)
  }
  const bridge = new WorkspaceBridge({
    tools: workspace,
    runTurn: async (turn, handle) => {
      if (turn.requestId === 'w0') await handle.finish('declined')
    },
  })
  await bridge.pickUpWaiting()
  for (let i = 0; i < 5; i++) await settle()
  await bridge.pickUpWaiting()
  for (let i = 0; i < 5; i++) await settle()
  assert.equal(workspace.named('reply_claim').filter((a) => a.requestId === 'w0').length, 1)
  answerRelease()
  await settle()
})

// ---------------------------------------------------------------------------
// Live answers, cards, and what comes with a request.

const toOpenClaw = (name: string) => calls.filter((call) => call.name === name).map((call) => call.args as any)

/** An exec approval as OpenClaw 2026.11.5 hands it to a channel. */
const APPROVAL = {
  text: 'Approval required.\n\nRun:\n\n```txt\n/approve ap-1 allow-once\n```\n\nPending command:\n\n```sh\ngit push origin main\n```\n\nHost: gateway\nCWD: ~/site\nExpires in: 30m\nFull id: `ap-1`',
  presentation: {
    blocks: [
      {
        type: 'buttons',
        buttons: (['allow-once', 'allow-always', 'deny'] as const).map((decision) => ({
          label: decision,
          action: { type: 'approval', approvalId: 'ap-1', approvalKind: 'exec', decision },
        })),
      },
    ],
  },
  channelData: { execApproval: { approvalId: 'ap-1' } },
}

/** A question of `ask_user`, the same way. */
const QUESTION = {
  text: 'Agent needs input:\n\nWhere should it go?',
  presentation: {
    blocks: [
      { type: 'text', text: 'Where should it go?' },
      { type: 'text', text: '- Staging: nobody sees it\n- Production\n\nReply with a number.' },
      {
        type: 'buttons',
        buttons: [
          { label: 'Staging', action: { type: 'question', questionId: 'ask-1', optionValue: 'staging' } },
          { label: 'Production', action: { type: 'question', questionId: 'ask-1', optionValue: 'production' } },
          { label: 'Other…', action: { type: 'question', questionId: 'ask-1', intent: 'custom-input' } },
        ],
      },
    ],
  },
}

test('words show as they are written and tools as steps, folded into the answer', async () => {
  const { workspace, handlers, seen, abort, running } = await runAccount('dispatch', [], async ({ delivery, replyOptions }) => {
    replyOptions.onToolStart({ toolCallId: 't1', name: 'exec', phase: 'start', args: { command: 'npm test' } })
    replyOptions.onItemEvent({ toolCallId: 't1', kind: 'command', name: 'exec', phase: 'start' })
    replyOptions.onItemEvent({ toolCallId: 't1', kind: 'command', phase: 'end', status: 'failed' })
    replyOptions.onItemEvent({ itemId: 'i2', kind: 'tool', name: 'agent_workspace__task_list', phase: 'start' })
    replyOptions.onItemEvent({ itemId: 'i2', kind: 'tool', phase: 'end', status: 'completed' })
    replyOptions.onPartialReply({ text: 'Two ta' })
    replyOptions.onPartialReply({ text: 'Two tasks are' })
    await delivery.deliver({ text: 'a tool said this' }, { kind: 'tool' })
    await delivery.deliver({ text: 'Two tasks are left.' }, { kind: 'final' })
  })
  await handlers[0](replyEvent('reply.requested', 'r1'))
  await settle()
  abort.abort()
  await running

  assert.equal(seen.dispatch.replyOptions.suppressDefaultToolProgressMessages, true)
  assert.deepEqual(
    workspace.named('reply_progress_report').map((a) => a.steps[0]),
    [
      { id: 't1', title: 'Run a command: npm test', kind: 'run' },
      { id: 't1', state: 'failed' },
      { id: 'i2', title: 'Agent workspace: task list' },
      { id: 'i2', state: 'done' },
    ],
  )
  assert.ok(workspace.named('reply_stream').length >= 1)
  assert.deepEqual(workspace.named('reply_send').map((a) => [a.text, a.final]), [['Two tasks are left.', true]])
  assert.equal(workspace.calls.at(-1)!.name, 'reply_send')
})

test('an approval is a card with buttons, and whoever presses one decides, even after the turn', async () => {
  calls.length = 0
  const { workspace, handlers, abort, running } = await runAccount('dispatch', [], async ({ delivery }) => {
    await delivery.deliver(APPROVAL, { kind: 'tool' })
    await delivery.deliver({ text: 'I need a go to push.' }, { kind: 'final' })
  })
  await handlers[0](replyEvent('reply.requested', 'r1'))
  await settle()

  const [card] = workspace.named('request_create')
  assert.equal(card.kind, 'approval')
  assert.equal(card.title, 'Run this command?')
  assert.equal(card.detail, '```\ngit push origin main\n```\n\nIn ~/site')
  assert.equal(card.allowText, false)
  assert.deepEqual(card.options, [
    { id: 'allow-once', label: 'Allow once', style: 'approve' },
    { id: 'allow-always', label: 'Always allow' },
    { id: 'deny', label: 'Deny', style: 'deny' },
  ])
  assert.deepEqual(toOpenClaw('resolveApprovalOverGateway'), [])

  workspace.answer = { status: 'answered', answer: { optionId: 'allow-always' }, answeredBy: 'account-bo' }
  await handlers[1]({ ...envelope, type: 'request.answered', id: 'evt-answered' })
  await settle()
  abort.abort()
  await running
  const [resolved] = toOpenClaw('resolveApprovalOverGateway')
  assert.deepEqual(
    [resolved.approvalId, resolved.approvalKind, resolved.decision, resolved.channel, resolved.accountId, resolved.senderId],
    ['ap-1', 'exec', 'allow-always', CHANNEL, 'default', 'account-bo'],
  )
})

test('only someone who manages the agent allows what it does', async () => {
  calls.length = 0
  const { workspace, handlers, abort, running } = await runAccount('dispatch', [], async ({ delivery }) => {
    await delivery.deliver(APPROVAL, { kind: 'tool' })
    await delivery.deliver({ text: 'I need a go to push.' }, { kind: 'final' })
  })
  workspace.claimed = { askedByManager: false, managerConversationId: 'dm-owner' }
  await handlers[0](replyEvent('reply.requested', 'r1'))
  await settle()
  const [card] = workspace.named('request_create')
  assert.deepEqual([card.conversationId, card.context], ['dm-owner', undefined])
  assert.deepEqual(toOpenClaw('resolveApprovalOverGateway'), [])
  workspace.answer = { status: 'answered', answer: { optionId: 'allow-once' }, answeredBy: 'account-owner' }
  await handlers[1]({ ...envelope, type: 'request.answered', id: 'evt-answered' })
  await settle()

  // Nobody to ask is a no.
  workspace.claimed = { askedByManager: false }
  await handlers[0](replyEvent('reply.requested', 'r2'))
  await settle()
  assert.equal(workspace.named('request_create').length, 1)
  assert.deepEqual(toOpenClaw('resolveApprovalOverGateway').map((a) => a.decision), ['allow-once', 'deny'])
  abort.abort()
  await running
})

test('Stop denies an approval; one settled elsewhere takes its card away', async () => {
  calls.length = 0
  let resolvedElsewhere = false
  const { workspace, handlers, abort, running } = await runAccount('dispatch', [], async ({ delivery, replyOptions }) => {
    await delivery.deliver(APPROVAL, { kind: 'tool' })
    await settle()
    if (resolvedElsewhere) replyOptions.onApprovalEvent({ approvalId: 'ap-1', phase: 'resolved' })
    await new Promise<void>((resolve) => replyOptions.abortSignal.addEventListener('abort', () => resolve()))
  })
  await handlers[0](replyEvent('reply.requested', 'r1'))
  await settle()
  await handlers[0](replyEvent('reply.cancelled', 'r1'))
  await settle()
  assert.deepEqual(toOpenClaw('resolveApprovalOverGateway').map((a) => a.decision), ['deny'])

  resolvedElsewhere = true
  await handlers[0](replyEvent('reply.requested', 'r2'))
  await settle()
  await settle()
  assert.equal(workspace.named('request_cancel').length, 2)
  assert.equal(toOpenClaw('resolveApprovalOverGateway').length, 1)
  await handlers[0](replyEvent('reply.cancelled', 'r2'))
  abort.abort()
  await running
})

test('a question is a card, answered with a button or in their own words', async () => {
  calls.length = 0
  const { workspace, handlers, abort, running } = await runAccount('dispatch', [], async ({ delivery }) => {
    await delivery.deliver(QUESTION, { kind: 'tool' })
    await settle()
    await delivery.deliver({ text: 'Done.' }, { kind: 'final' })
  })
  workspace.answer = { status: 'answered', answer: { text: 'the preview site' }, answeredBy: ASKER }
  await handlers[0](replyEvent('reply.requested', 'r1'))
  await settle()
  await handlers[1]({ ...envelope, type: 'request.answered', id: 'evt-answered' })
  await settle()
  await settle()
  abort.abort()
  await running

  const [card] = workspace.named('request_create')
  assert.deepEqual([card.title, card.detail, card.allowText], ['Where should it go?', '- Staging: nobody sees it\n- Production', true])
  assert.deepEqual(card.options, [
    { id: 'staging', label: 'Staging' },
    { id: 'production', label: 'Production' },
  ])
  assert.deepEqual(toOpenClaw('resolveOption').map((a) => [a.questionId, a.optionValue, a.senderId]), [['ask-1', 'the preview site', ASKER]])
  assert.equal((agentWorkspaceChannelPlugin as any).base.agentPrompt.questionInputMode, 'buttons')
})

test('a turn hears what the session missed, opens the files and knows what is replied to', async () => {
  calls.length = 0
  const { workspace, handlers, seen, abort, running } = await runAccount()
  const earlier = { id: 'e1', author: 'Bo', authorId: 'account-bo', text: 'The launch moved to Friday.' }
  workspace.said = [
    earlier,
    {
      id: MESSAGE,
      author: 'Ada',
      authorId: ASKER,
      text: '@helper what is left?',
      replyToMessageId: 'e1',
      attachments: [{ fileId: 'f1', name: 'board.png', contentType: 'image/png', size: 2 }],
    },
  ]
  await handlers[0](replyEvent('reply.requested', 'r1'))
  await settle()
  const { message, media, supplemental } = seen.context
  assert.match(message.bodyForAgent, /\n\n\[Earlier in this conversation[^\n]+\n\[Bo\] The launch moved to Friday\.\n\n\[New message\]\nwhat is left\?\n\[Files sent with it: board\.png \(file id f1\)\]$/)
  assert.equal(message.rawBody, 'what is left?')
  assert.deepEqual(media, [{ path: '/media/board.png', contentType: 'image/png', fileName: 'board.png', sizeBytes: 2, messageId: MESSAGE }])
  assert.deepEqual(toOpenClaw('saveMediaBuffer'), [{ text: 'f1', contentType: 'image/png', name: 'board.png' }])
  assert.deepEqual(supplemental.quote, { id: 'e1', body: 'The launch moved to Friday.', sender: 'Bo', isQuote: true })

  // The next turn gets only what came since, and not what the agent said here.
  const mine = workspace.calls.findIndex((call) => call.name === 'reply_send' && call.args.final) + 1
  workspace.asked = { messageId: 'm-next' }
  workspace.said = [
    ...workspace.said,
    { id: `m${mine}`, author: 'Helper', authorId: 'account-helper', text: 'Two tasks are left.' },
    { id: 'e2', author: 'Helper', authorId: 'account-helper', text: 'The nightly job failed.' },
    { id: 'm-next', author: 'Ada', authorId: ASKER, text: 'why?' },
  ]
  await handlers[0](replyEvent('reply.requested', 'r2'))
  await settle()
  abort.abort()
  await running
  assert.match(seen.context.message.bodyForAgent, /\n\n\[Said in this conversation since your last turn here[^\n]+\n\[You\] The nightly job failed\.\n\n\[New message\]\nwhy\?$/)
})

test('a message sent while it works is steered in and answered with it, or waits its turn', async () => {
  const { workspace, handlers, seen, abort, running } = await runAccount('dispatch', [], async ({ delivery }) => {
    if (workspace.named('reply_claim').length > 1 && !first.done) return { dispatchResult: { deferredToActiveRun: 'steer' } }
    await first.promise
    await delivery.deliver({ text: 'All done.' }, { kind: 'final' })
  })
  const open = Promise.withResolvers<void>()
  const first = { promise: open.promise, done: false }
  await handlers[0](replyEvent('reply.requested', 'r1'))
  await handlers[0](replyEvent('reply.requested', 'r2'))
  await settle()
  workspace.asked = { whileWorking: 'queue' }
  const before = seen.dispatch
  await handlers[0](replyEvent('reply.requested', 'r3'))
  await settle()
  assert.equal(seen.dispatch, before, 'the one that waits has not started')

  first.done = true
  open.resolve()
  await settle()
  await settle()
  abort.abort()
  await running
  assert.deepEqual(
    workspace.named('reply_send').map((a) => [a.requestId, a.alsoAnswers]),
    [
      ['r1', ['r2']],
      ['r3', undefined],
    ],
  )
  assert.deepEqual(workspace.named('reply_release'), [])
})
